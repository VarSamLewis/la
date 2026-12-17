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
    native_adts: bool,
}

impl DuckDbBackend {
    pub fn open(path: &str) -> Result<Self, String> {
        let connection = Connection::open(path)
            .map_err(|err| format!("could not open DuckDB database `{path}`: {err}"))?;
        Ok(Self {
            connection,
            database: path.to_string(),
            native_adts: false,
        })
    }

    pub fn open_with_native_adts(path: &str) -> Result<Self, String> {
        let mut backend = Self::open(path)?;
        backend.native_adts = true;
        Ok(backend)
    }

    fn table_columns(&self, table: &str) -> Result<Vec<(String, String)>, String> {
        let mut statement = self.connection.prepare(
            "SELECT column_name, data_type FROM information_schema.columns WHERE upper(table_name) = upper(?) ORDER BY ordinal_position"
        ).map_err(|err| format!("DuckDB catalog query preparation failed: {err}"))?;
        statement
            .query_map([table], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })
            .map_err(|err| format!("DuckDB catalog query failed: {err}"))?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|err| format!("DuckDB catalog result failed: {err}"))
    }
}

/// Replace flattened ADT columns in a logical plan with a DuckDB STRUCT column
/// layout. Native mode is opt-in and requires the table catalog to already use
/// the corresponding STRUCT columns; it never changes the database schema.
pub fn optimize_native_adt_plans(
    path: &str,
    plans: &[ir::Relation],
) -> Result<Vec<ir::Relation>, String> {
    let backend = DuckDbBackend::open_with_native_adts(path)?;
    plans
        .iter()
        .map(|plan| backend.optimize_plan(plan))
        .collect()
}

/// Opportunistically use native DuckDB STRUCT columns when they are already
/// present and compatible. Incompatible or absent native schemas retain the
/// portable flattened plan.
pub fn optimize_adt_plans(path: &str, plans: &[ir::Relation]) -> Result<Vec<ir::Relation>, String> {
    let backend = DuckDbBackend::open(path)?;
    plans
        .iter()
        .map(|plan| backend.optimize_plan(plan))
        .collect()
}

fn optimize_native_adt_plans_with_backend(
    backend: &DuckDbBackend,
    plans: &[ir::Relation],
) -> Result<Vec<ir::Relation>, String> {
    let mut rewrites = Vec::<ColumnRewrite>::new();
    let mut selected_groups = Vec::<NativeGroupRewrite>::new();
    for plan in plans {
        for scan in collect_scans(plan) {
            let groups = native_adt_groups(&scan.schema);
            if groups.is_empty() {
                continue;
            }
            let columns = backend.table_columns(&scan.table)?;
            for group in &groups {
                let actual = columns
                    .iter()
                    .find(|(name, _)| name.eq_ignore_ascii_case(&group.prefix));
                let compatible = actual.is_some_and(|(_, data_type)| {
                    struct_type_compatible(&group.prefix, &group.fields, data_type)
                });
                if !compatible {
                    if backend.native_adts {
                        let found = actual.map(|(_, ty)| ty.as_str()).unwrap_or("missing");
                        return Err(format!(
                            "native ADT column `{}.{}` is incompatible with La's flattened ADT `{}`; expected STRUCT fields [{}], found `{}`",
                            scan.table,
                            group.prefix,
                            group.adt_name,
                            expected_struct_fields(&group.prefix, &group.fields),
                            found
                        ));
                    }
                    continue;
                }
                selected_groups.push(NativeGroupRewrite {
                    relation: scan.alias.clone(),
                    group: group.clone(),
                });
                for field in &group.fields {
                    let suffix = if field
                        .name
                        .eq_ignore_ascii_case(&format!("{}_TAG", group.prefix))
                    {
                        "tag".to_string()
                    } else {
                        field.name[group.prefix.len() + 1..].to_ascii_lowercase()
                    };
                    rewrites.push(ColumnRewrite {
                        relation: field.relation.clone(),
                        old_name: field.name.clone(),
                        new_name: format!("{}.{}", group.prefix, suffix),
                    });
                }
            }
        }
    }
    let mut optimized = plans.to_vec();
    for plan in &mut optimized {
        optimize_relation(plan, &rewrites, &selected_groups);
    }
    Ok(optimized)
}

#[derive(Clone)]
struct NativeAdt {
    prefix: String,
    adt_name: String,
    fields: Vec<ir::Field>,
}

struct ColumnRewrite {
    relation: String,
    old_name: String,
    new_name: String,
}

struct NativeGroupRewrite {
    relation: String,
    group: NativeAdt,
}

fn native_adt_groups(schema: &[ir::Field]) -> Vec<NativeAdt> {
    let tags = schema
        .iter()
        .filter_map(|field| {
            let ir::Type::Enum(adt_name) = field.ty.base() else {
                return None;
            };
            let prefix = field.name.strip_suffix("_TAG")?;
            Some((prefix.to_string(), adt_name.clone()))
        })
        .collect::<Vec<_>>();
    tags.iter()
        .filter(|(prefix, _)| {
            !tags
                .iter()
                .any(|(other, _)| other != prefix && prefix.starts_with(&format!("{other}_")))
        })
        .map(|(prefix, adt_name)| {
            let fields = schema
                .iter()
                .filter(|field| {
                    field.name.eq_ignore_ascii_case(&format!("{prefix}_TAG"))
                        || field
                            .name
                            .to_ascii_uppercase()
                            .starts_with(&format!("{}_", prefix.to_ascii_uppercase()))
                })
                .cloned()
                .collect();
            NativeAdt {
                prefix: prefix.clone(),
                adt_name: adt_name.clone(),
                fields,
            }
        })
        .collect()
}

fn relative_field_name(prefix: &str, field: &ir::Field) -> String {
    if field.name.eq_ignore_ascii_case(&format!("{prefix}_TAG")) {
        "tag".to_string()
    } else {
        field.name[prefix.len() + 1..].to_ascii_lowercase()
    }
}

fn expected_struct_fields(prefix: &str, fields: &[ir::Field]) -> String {
    fields
        .iter()
        .map(|field| {
            format!(
                "{} {}",
                relative_field_name(prefix, field),
                duckdb_scalar_type(&field.ty)
            )
        })
        .collect::<Vec<_>>()
        .join(", ")
}

fn duckdb_scalar_type(ty: &ir::Type) -> &'static str {
    match ty {
        ir::Type::Int => "integer",
        ir::Type::Decimal => "decimal",
        ir::Type::Float => "float",
        ir::Type::Nullable(inner) => duckdb_scalar_type(inner),
        ir::Type::Bool => "boolean",
        ir::Type::String | ir::Type::Enum(_) => "varchar",
        ir::Type::Adt(_) => "struct",
    }
}

fn struct_type_compatible(prefix: &str, fields: &[ir::Field], data_type: &str) -> bool {
    let actual = data_type.to_ascii_lowercase().replace(' ', "");
    actual.starts_with("struct(")
        && fields.iter().all(|field| {
            let name = relative_field_name(prefix, field);
            let ty = if field.name.ends_with("_TAG") {
                "varchar"
            } else {
                duckdb_scalar_type(&field.ty)
            };
            actual.contains(&format!("{name}{ty}")) || actual.contains(&format!("{name}enum("))
        })
}

fn optimize_relation(
    plan: &mut ir::Relation,
    rewrites: &[ColumnRewrite],
    selected_groups: &[NativeGroupRewrite],
) {
    match plan {
        ir::Relation::Scan { alias, schema, .. } => {
            for selected in selected_groups
                .iter()
                .filter(|selected| selected.relation == *alias)
            {
                let group = &selected.group;
                schema.retain(|field| !group.fields.iter().any(|item| item.name == field.name));
                if let Some(tag) = group.fields.iter().find(|field| {
                    field
                        .name
                        .eq_ignore_ascii_case(&format!("{}_TAG", group.prefix))
                }) {
                    schema.push(ir::Field {
                        relation: tag.relation.clone(),
                        name: group.prefix.clone(),
                        ty: if tag.ty.is_nullable() {
                            ir::Type::Adt(group.adt_name.clone()).nullable()
                        } else {
                            ir::Type::Adt(group.adt_name.clone())
                        },
                    });
                }
            }
        }
        ir::Relation::Filter {
            input, predicate, ..
        } => {
            optimize_relation(input, rewrites, selected_groups);
            rewrite_expr(predicate, rewrites);
        }
        ir::Relation::Project { input, columns, .. } => {
            optimize_relation(input, rewrites, selected_groups);
            for column in columns {
                rewrite_expr(&mut column.expr, rewrites);
            }
        }
        ir::Relation::Join {
            left,
            right,
            condition,
            ..
        } => {
            optimize_relation(left, rewrites, selected_groups);
            optimize_relation(right, rewrites, selected_groups);
            rewrite_expr(condition, rewrites);
        }
        ir::Relation::Aggregate {
            input,
            keys,
            aggregates,
            ..
        } => {
            optimize_relation(input, rewrites, selected_groups);
            for item in keys.iter_mut().chain(aggregates) {
                rewrite_expr(&mut item.expr, rewrites);
            }
        }
        ir::Relation::Sort { input, keys, .. } => {
            optimize_relation(input, rewrites, selected_groups);
            for key in keys {
                rewrite_expr(&mut key.expr, rewrites);
            }
        }
        ir::Relation::Limit { input, .. } | ir::Relation::Distinct { input, .. } => {
            optimize_relation(input, rewrites, selected_groups)
        }
    }
}

fn rewrite_expr(expr: &mut ir::Expr, rewrites: &[ColumnRewrite]) {
    match expr {
        ir::Expr::Column { relation, name } => {
            if let Some(rewrite) = rewrites
                .iter()
                .find(|rewrite| rewrite.relation == *relation && rewrite.old_name == *name)
            {
                *name = rewrite.new_name.clone();
            }
        }
        ir::Expr::Call { args, .. } => {
            for arg in args {
                rewrite_expr(arg, rewrites);
            }
        }
        ir::Expr::Unary { expr, .. } => rewrite_expr(expr, rewrites),
        ir::Expr::Binary { left, right, .. } => {
            rewrite_expr(left, rewrites);
            rewrite_expr(right, rewrites);
        }
        ir::Expr::Case {
            subject,
            arms,
            invalid,
        } => {
            rewrite_expr(subject, rewrites);
            for arm in arms {
                if let Some(guard) = &mut arm.guard {
                    rewrite_expr(guard, rewrites);
                }
                rewrite_expr(&mut arm.value, rewrites);
            }
            if let Some(invalid) = invalid {
                rewrite_expr(invalid, rewrites);
            }
        }
        ir::Expr::IfCase { arms, else_expr } => {
            for (condition, value) in arms {
                rewrite_expr(condition, rewrites);
                rewrite_expr(value, rewrites);
            }
            rewrite_expr(else_expr, rewrites);
        }
        ir::Expr::Construct { fields, .. } => {
            for (_, value) in fields {
                rewrite_expr(value, rewrites);
            }
        }
        ir::Expr::IsNull { expr, .. } => rewrite_expr(expr, rewrites),
        ir::Expr::FieldAccess { expr, .. } => rewrite_expr(expr, rewrites),
        ir::Expr::PatternBinding { expr, .. } => rewrite_expr(expr, rewrites),
        ir::Expr::Literal(_) => {}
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

    fn optimize_plan(&self, portable: &ir::Relation) -> Result<ir::Relation, String> {
        optimize_native_adt_plans_with_backend(self, std::slice::from_ref(portable))
            .map(|mut plans| plans.remove(0))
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
    alias: String,
    schema: Vec<ir::Field>,
}

fn collect_scans(plan: &ir::Relation) -> Vec<ScanInfo> {
    let mut scans = Vec::new();
    fn visit(plan: &ir::Relation, scans: &mut Vec<ScanInfo>) {
        if let ir::Relation::Scan {
            table,
            alias,
            schema,
        } = plan
        {
            scans.push(ScanInfo {
                table: table.clone(),
                alias: alias.clone(),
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
        ir::Type::Decimal => ["DECIMAL", "NUMERIC"].iter().any(|kind| db.contains(kind)),
        ir::Type::Float => ["FLOAT", "REAL", "DOUBLE"]
            .iter()
            .any(|kind| db.contains(kind)),
        ir::Type::Nullable(inner) => types_compatible(inner, duckdb_ty),
        ir::Type::Bool => db.contains("BOOL"),
        ir::Type::String => db.contains("CHAR") || db.contains("TEXT") || db.contains("STRING"),
        ir::Type::Enum(_) => db.contains("CHAR") || db.contains("TEXT") || db.contains("STRING"),
        ir::Type::Adt(_) => db.contains("STRUCT"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_struct_optimization_rewrites_nested_column_paths() {
        let source = r#"
type Payment = Card { last4: String } | BankTransfer { reference: String }
type Invoice = { PAYMENT: Payment }
let invoices = table<Invoice>("INVOICES")
invoices |> select {
    REFERENCE = match .PAYMENT {
        Card { last4 } -> last4,
        BankTransfer { reference } -> reference
    }
}
"#;
        let ast = crate::parse_file(source).unwrap();
        let plan = crate::lower::lower_file(&ast).unwrap().remove(0);
        let backend = DuckDbBackend::open(":memory:").unwrap();
        backend.connection.execute_batch(
            "CREATE TABLE INVOICES (PAYMENT STRUCT(tag VARCHAR, card_last4 VARCHAR, bank_transfer_reference VARCHAR));"
        ).unwrap();

        let optimized = backend.optimize_plan(&plan).unwrap();
        backend
            .check_catalog(std::slice::from_ref(&optimized))
            .unwrap();
        let sql = crate::sql::emit_sql(&optimized).unwrap();
        assert!(sql.contains("t0.PAYMENT.tag"));
        assert!(sql.contains("t0.PAYMENT.card_last4"));
        assert!(sql.contains("t0.PAYMENT.bank_transfer_reference"));
    }

    #[test]
    fn native_struct_optimization_rejects_incompatible_catalog_layout() {
        let source = r#"
type Payment = Card { last4: String } | BankTransfer { reference: String }
type Invoice = { PAYMENT: Payment }
let invoices = table<Invoice>("INVOICES")
invoices |> select { PAYMENT_TAG = match .PAYMENT { Card { last4 } -> last4, BankTransfer { reference } -> reference } }
"#;
        let ast = crate::parse_file(source).unwrap();
        let plan = crate::lower::lower_file(&ast).unwrap().remove(0);
        let mut backend = DuckDbBackend::open(":memory:").unwrap();
        backend.native_adts = true;
        backend.connection.execute_batch(
            "CREATE TABLE INVOICES (PAYMENT STRUCT(tag VARCHAR, card_last4 INTEGER, bank_transfer_reference VARCHAR));"
        ).unwrap();
        let error = backend.optimize_plan(&plan).unwrap_err();
        assert!(error.contains("incompatible"));
    }

    #[test]
    fn automatic_optimizer_keeps_flattened_plan_when_native_layout_is_unavailable() {
        let source = r#"
type Payment = Card { last4: String } | BankTransfer { reference: String }
type Invoice = { PAYMENT: Payment }
let invoices = table<Invoice>("INVOICES")
invoices |> select {
    REFERENCE = match .PAYMENT {
        Card { last4 } -> last4,
        BankTransfer { reference } -> reference
    }
}
"#;
        let ast = crate::parse_file(source).unwrap();
        let plan = crate::lower::lower_file(&ast).unwrap().remove(0);
        let backend = DuckDbBackend::open(":memory:").unwrap();
        backend.connection.execute_batch(
            "CREATE TABLE INVOICES (PAYMENT_TAG VARCHAR, PAYMENT_CARD_LAST4 VARCHAR, PAYMENT_BANK_TRANSFER_REFERENCE VARCHAR);"
        ).unwrap();

        let optimized = backend.optimize_plan(&plan).unwrap();
        assert_eq!(optimized, plan);
    }

    #[test]
    fn matching_invalid_stored_adt_values_raises_runtime_error() {
        let source = r#"
type Contact = Email { address: String } | Phone { number: String }
type Payment = Card { last4: String, billing: Contact } | BankTransfer { reference: String }
type Invoice = { PAYMENT: Payment }
let invoices = table<Invoice>("INVOICES")
invoices |> select {
    RESULT = match .PAYMENT {
        Card { last4 } -> last4,
        BankTransfer { reference } -> reference
    }
}
"#;
        let plan = crate::lower::lower_file(&crate::parse_file(source).unwrap())
            .unwrap()
            .remove(0);
        let sql = crate::sql::emit_sql(&plan).unwrap();
        let backend = DuckDbBackend::open(":memory:").unwrap();
        backend
            .connection
            .execute_batch(
                "CREATE TABLE INVOICES (PAYMENT_TAG VARCHAR, PAYMENT_CARD_LAST4 VARCHAR, PAYMENT_CARD_BILLING_TAG VARCHAR, PAYMENT_CARD_BILLING_EMAIL_ADDRESS VARCHAR, PAYMENT_CARD_BILLING_PHONE_NUMBER VARCHAR, PAYMENT_BANK_TRANSFER_REFERENCE VARCHAR);\
                 INSERT INTO INVOICES VALUES ('Unknown', NULL, NULL, NULL, NULL, NULL);",
            )
            .unwrap();
        let error = backend.run(&sql).unwrap_err();
        assert!(error.contains("invalid ADT value"), "{error}");
    }

    #[test]
    fn matching_row_with_missing_active_payload_raises_runtime_error() {
        let source = r#"
type Status = Pending { reason: String } | Complete { receipt: String }
type Task = { STATUS: Status }
let tasks = table<Task>("TASKS")
tasks |> select {
    VALUE = match .STATUS {
        Pending { reason } -> reason,
        Complete { receipt } -> receipt
    }
}
"#;
        let plan = crate::lower::lower_file(&crate::parse_file(source).unwrap())
            .unwrap()
            .remove(0);
        let sql = crate::sql::emit_sql(&plan).unwrap();
        let backend = DuckDbBackend::open(":memory:").unwrap();
        backend
            .connection
            .execute_batch(
                "CREATE TABLE TASKS (STATUS_TAG VARCHAR, STATUS_PENDING_REASON VARCHAR, STATUS_COMPLETE_RECEIPT VARCHAR);\
                 INSERT INTO TASKS VALUES ('Pending', NULL, NULL);",
            )
            .unwrap();
        let error = backend.run(&sql).unwrap_err();
        assert!(error.contains("invalid ADT value"), "{error}");
    }

    #[test]
    fn matching_row_with_inactive_payload_populated_raises_runtime_error() {
        let source = r#"
type Outcome = Success { value: String } | Failure { reason: String }
type Row = { RESULT: Outcome }
let rows = table<Row>("ROWS")
rows |> select {
    VALUE = match .RESULT {
        Success { value } -> value,
        Failure { reason } -> reason
    }
}
"#;
        let plan = crate::lower::lower_file(&crate::parse_file(source).unwrap())
            .unwrap()
            .remove(0);
        let sql = crate::sql::emit_sql(&plan).unwrap();
        let backend = DuckDbBackend::open(":memory:").unwrap();
        backend
            .connection
            .execute_batch(
                "CREATE TABLE ROWS (RESULT_TAG VARCHAR, RESULT_SUCCESS_VALUE VARCHAR, RESULT_FAILURE_REASON VARCHAR);\
                 INSERT INTO ROWS VALUES ('Success', 'good', 'should-be-null');",
            )
            .unwrap();
        let error = backend.run(&sql).unwrap_err();
        assert!(error.contains("invalid ADT value"), "{error}");
    }

    #[test]
    fn constructor_subject_can_be_matched_at_runtime() {
        let source = r#"
type Contact = Email { address: String } | Phone { number: String }
type Payment = Card { billing: Contact } | BankTransfer { reference: String }
type Row = { ID: Int }
let rows = table<Row>("ROWS")
rows |> select {
    VALUE = match Card { billing = Email { address = "x@example.com" } } {
        Card { billing } -> match billing {
            Email { address } -> address,
            Phone { number } -> number
        },
        BankTransfer { reference } -> reference
    }
}
"#;
        let plan = crate::lower::lower_file(&crate::parse_file(source).unwrap())
            .unwrap()
            .remove(0);
        let sql = crate::sql::emit_sql(&plan).unwrap();
        let backend = DuckDbBackend::open(":memory:").unwrap();
        backend
            .connection
            .execute_batch("CREATE TABLE ROWS (ID INTEGER); INSERT INTO ROWS VALUES (1);")
            .unwrap();
        let result = backend.run(&sql).unwrap();
        assert!(result.contains("x@example.com"), "{result}\n{sql}");
    }

    #[test]
    fn matches_expression_returning_an_adt() {
        let source = r#"
type Contact = Email { address: String } | Phone { number: String }
type Payment = Card { billing: Contact } | BankTransfer { reference: String }
type Status = Pending | Complete
type Row = { STATUS: Status }
let rows = table<Row>("ROWS")
rows |> select {
    VALUE = match (match .STATUS {
        Pending -> Card { billing = Email { address = "x@example.com" } },
        Complete -> BankTransfer { reference = "wire-1" }
    }) {
        Card { billing } -> match billing {
            Email { address } -> address,
            Phone { number } -> number
        },
        BankTransfer { reference } -> reference
    }
}
"#;
        let plan = crate::lower::lower_file(&crate::parse_file(source).unwrap())
            .unwrap()
            .remove(0);
        let sql = crate::sql::emit_sql(&plan).unwrap();
        let backend = DuckDbBackend::open(":memory:").unwrap();
        backend
            .connection
            .execute_batch("CREATE TABLE ROWS (STATUS_TAG VARCHAR); INSERT INTO ROWS VALUES ('Pending'), ('Complete');")
            .unwrap();
        let result = backend.run(&sql).unwrap();
        assert!(result.contains("x@example.com"), "{result}\n{sql}");
        assert!(result.contains("wire-1"), "{result}\n{sql}");
    }
}
