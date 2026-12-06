//! DuckDB backend implemented with the Rust DuckDB driver.
//!
//! Keeping the driver here (rather than shelling out to the `duckdb` CLI)
//! makes execution portable and leaves the compiler's backend boundary ready
//! for additional SQL engines.

use duckdb::Connection;
use duckdb::types::ValueRef;

use crate::{backend::Backend, ir};

/// DuckDB backend connected to a database path (`:memory:` is supported).
pub struct DuckDbBackend {
    connection: Connection,
    database: String,
}

impl DuckDbBackend {
    pub fn open(path: &str) -> Result<Self, String> {
        let connection = Connection::open(path)
            .map_err(|err| format!("could not open DuckDB database `{path}`: {err}"))?;
        Ok(Self {
            connection,
            database: path.to_string(),
        })
    }
}

impl Backend for DuckDbBackend {
    fn check_catalog(&self, plans: &[ir::Relation]) -> Result<(), String> {
        for scan in plans.iter().flat_map(collect_scans) {
            let mut statement = self
                .connection
                .prepare(
                    "SELECT column_name, data_type FROM information_schema.columns \
                 WHERE upper(table_name) = upper(?) ORDER BY ordinal_position",
                )
                .map_err(|err| format!("DuckDB catalog query preparation failed: {err}"))?;
            let columns = statement
                .query_map([&scan.table], |row| {
                    Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
                })
                .map_err(|err| format!("DuckDB catalog query failed: {err}"))?
                .collect::<Result<Vec<_>, _>>()
                .map_err(|err| format!("DuckDB catalog result failed: {err}"))?;
            if columns.is_empty() {
                return Err(format!(
                    "catalog check failed: table `{}` not found in database `{}`",
                    scan.table, self.database
                ));
            }
            for field in &scan.schema {
                let actual = columns.iter().find(|(name, _)| name.eq_ignore_ascii_case(&field.name))
                    .ok_or_else(|| format!("catalog check failed: table `{}` is missing column `{}` declared in La schema", scan.table, field.name))?;
                if !types_compatible(&field.ty, &actual.1) {
                    return Err(format!(
                        "catalog check failed: table `{}` column `{}` has type `{}` in DuckDB, but La declares `{}`",
                        scan.table,
                        field.name,
                        actual.1,
                        field.ty.as_str()
                    ));
                }
            }
        }
        Ok(())
    }

    fn run(&self, sql: &str) -> Result<String, String> {
        // `execute_batch` permits schema setup statements, while SELECT output
        // is collected below for the CLI result display.
        if !sql.trim_start().to_ascii_uppercase().starts_with("SELECT") {
            self.connection
                .execute_batch(sql)
                .map_err(|err| format!("DuckDB execution failed: {err}"))?;
            return Ok(String::new());
        }
        let mut statement = self
            .connection
            .prepare(sql)
            .map_err(|err| format!("DuckDB query preparation failed: {err}"))?;
        let count = statement.column_count();
        // Execute once to populate DuckDB's result schema, then execute the
        // read pass. The driver exposes column names only after execution.
        let schema_query = statement
            .query([])
            .map_err(|err| format!("DuckDB query failed: {err}"))?;
        drop(schema_query);
        // DuckDB makes result schema available once the statement is run.
        let headers = statement.column_names().join("\t");
        let mut rows = statement
            .query([])
            .map_err(|err| format!("DuckDB query failed: {err}"))?;
        let headers = headers.split('\t').collect::<Vec<_>>();
        let mut result_rows = Vec::new();
        while let Some(row) = rows
            .next()
            .map_err(|err| format!("DuckDB result iteration failed: {err}"))?
        {
            let values = (0..count)
                .map(|index| row.get_ref(index).map(format_value))
                .collect::<Result<Vec<_>, _>>()
                .map_err(|err| format!("DuckDB result decoding failed: {err}"))?;
            result_rows.push(values);
        }
        Ok(render_table(&headers, &result_rows))
    }
}

/// Format scalar DuckDB values for the CLI without exposing Rust enum names.
fn format_value(value: ValueRef<'_>) -> String {
    match value {
        ValueRef::Null => "NULL".to_string(),
        ValueRef::Boolean(value) => value.to_string(),
        ValueRef::TinyInt(value) => value.to_string(),
        ValueRef::SmallInt(value) => value.to_string(),
        ValueRef::Int(value) => value.to_string(),
        ValueRef::BigInt(value) => value.to_string(),
        ValueRef::HugeInt(value) => value.to_string(),
        ValueRef::UHugeInt(value) => value.to_string(),
        ValueRef::UTinyInt(value) => value.to_string(),
        ValueRef::USmallInt(value) => value.to_string(),
        ValueRef::UInt(value) => value.to_string(),
        ValueRef::UBigInt(value) => value.to_string(),
        ValueRef::Float(value) => value.to_string(),
        ValueRef::Double(value) => value.to_string(),
        ValueRef::Decimal(value) => value.to_string(),
        ValueRef::Text(value) => String::from_utf8_lossy(value).into_owned(),
        ValueRef::Struct(_, _) => "<struct>".to_string(),
        ValueRef::List(_, _) => "<list>".to_string(),
        ValueRef::Array(_, _) => "<array>".to_string(),
        // Complex and temporal value rendering is deliberately conservative
        // until La exposes dedicated values for these DuckDB types.
        other => format!("{other:?}"),
    }
}

/// Render query results in a compact, terminal-friendly Unicode table.
fn render_table(headers: &[&str], rows: &[Vec<String>]) -> String {
    let mut widths = headers
        .iter()
        .map(|header| header.chars().count())
        .collect::<Vec<_>>();
    for row in rows {
        for (index, value) in row.iter().enumerate() {
            widths[index] = widths[index].max(value.chars().count());
        }
    }
    let border = |left, join, right| {
        format!(
            "{left}{}{right}\n",
            widths
                .iter()
                .map(|width| "─".repeat(width + 2))
                .collect::<Vec<_>>()
                .join(join)
        )
    };
    let line = |values: Vec<String>| format!("│ {} │\n", values.join(" │ "));
    let pad = |value: &str, width: usize| format!("{value:width$}", width = width);

    let mut output = border("┌", "┬", "┐");
    output.push_str(&line(
        headers
            .iter()
            .enumerate()
            .map(|(i, value)| pad(value, widths[i]))
            .collect(),
    ));
    output.push_str(&border("├", "┼", "┤"));
    for row in rows {
        output.push_str(&line(
            row.iter()
                .enumerate()
                .map(|(i, value)| pad(value, widths[i]))
                .collect(),
        ));
    }
    output.push_str(&border("└", "┴", "┘"));
    output
}

/// Compatibility helpers retained for the CLI while it selects DuckDB
/// directly. Future command selection can construct any `Backend` instead.
pub fn check_catalog(path: &str, plans: &[ir::Relation]) -> Result<(), String> {
    DuckDbBackend::open(path)?.check_catalog(plans)
}

pub fn run(path: &str, sql: &str) -> Result<String, String> {
    DuckDbBackend::open(path)?.run(sql)
}

struct ScanInfo {
    table: String,
    schema: Vec<ir::Field>,
}

fn collect_scans(plan: &ir::Relation) -> Vec<ScanInfo> {
    let mut scans = Vec::new();
    fn visit(plan: &ir::Relation, scans: &mut Vec<ScanInfo>) {
        if let ir::Relation::Scan { table, schema, .. } = plan {
            scans.push(ScanInfo {
                table: table.clone(),
                schema: schema.clone(),
            });
        }
        for input in plan.inputs() {
            visit(input, scans);
        }
    }
    visit(plan, &mut scans);
    scans
}

fn types_compatible(la_ty: &ir::Type, duckdb_ty: &str) -> bool {
    let db = duckdb_ty.trim().to_ascii_uppercase();
    match la_ty {
        ir::Type::Int => db.contains("INT"),
        ir::Type::Decimal => ["DECIMAL", "NUMERIC", "DOUBLE", "REAL", "FLOAT"]
            .iter()
            .any(|kind| db.contains(kind)),
        ir::Type::Bool => db.contains("BOOL"),
        ir::Type::String => db.contains("CHAR") || db.contains("TEXT") || db.contains("STRING"),
        ir::Type::Enum(_) => db.contains("CHAR") || db.contains("TEXT") || db.contains("STRING"),
        ir::Type::Adt(_) => false,
    }
}
