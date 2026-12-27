//! Optional SQLite driver integration. Catalog checks inspect metadata, not rows.

use rusqlite::{
    Connection, Statement, fallible_iterator::FallibleIterator, functions::FunctionFlags,
    types::ValueRef,
};

use super::{Backend, capabilities::BackendCapabilities, table::render_table};
use crate::{
    ir,
    parameters::{Bindings, CompiledQuery, Parameter, Value},
    sql::dialect::SqliteDialect,
};

/// A persistent SQLite connection, including support for `:memory:` databases.
/// La's scalar schema declarations remain trusted; SQLite affinities alone do
/// not prove the storage classes, nullability, or Boolean domain of stored rows.
pub struct SqliteBackend {
    connection: Connection,
    database: String,
}

impl SqliteBackend {
    pub fn open(path: &str) -> Result<Self, String> {
        let connection = Connection::open(path)
            .map_err(|error| format!("could not open SQLite database `{path}`: {error}"))?;
        // Not deterministic: do not permit constant folding or speculative
        // evaluation to raise errors from unselected CASE branches.
        connection
            .create_scalar_function("la_error", 1, FunctionFlags::SQLITE_UTF8, |context| {
                let message: String = context.get(0)?;
                // SQLite's error-message transport is NUL-terminated. Encode UTF-8
                // bytes so embedded NULs survive without truncation or ambiguity.
                let encoded = message
                    .as_bytes()
                    .iter()
                    .map(|byte| format!("{byte:02x}"))
                    .collect::<String>();
                Err::<i64, _>(rusqlite::Error::UserFunctionError(
                    std::io::Error::other(format!("LA_ERROR:{encoded}")).into(),
                ))
            })
            .map_err(|error| format!("could not initialize SQLite runtime errors: {error}"))?;
        Ok(Self {
            connection,
            database: path.into(),
        })
    }

    fn table_columns(&self, table: &str) -> Result<Vec<(String, String)>, String> {
        let mut statement = self
            .connection
            .prepare("SELECT name, type FROM pragma_table_xinfo(?1) ORDER BY cid")
            .map_err(|error| format!("SQLite catalog query preparation failed: {error}"))?;
        statement
            .query_map([table], |row| Ok((row.get(0)?, row.get(1)?)))
            .map_err(|error| format!("SQLite catalog query failed: {error}"))?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|error| format!("SQLite catalog result failed: {error}"))
    }

    fn select(
        &self,
        sql: &str,
        bindings: Option<(&Bindings, &[Parameter])>,
        assertion: Option<&str>,
    ) -> Result<String, String> {
        self.select_with(sql, bindings, assertion, render_statement)
    }

    fn select_with<T>(
        &self,
        sql: &str,
        bindings: Option<(&Bindings, &[Parameter])>,
        assertion: Option<&str>,
        collect: impl FnOnce(&mut Statement<'_>) -> rusqlite::Result<T>,
    ) -> Result<T, String> {
        let failure = |error: rusqlite::Error| {
            if let Some(message) = assertion {
                let expected = format!("assertion failed: {message}");
                if runtime_failure(&error).as_deref() == Some(expected.as_str()) {
                    return expected;
                }
                let detail = if bindings.is_some() {
                    "query failed (bound values omitted)".into()
                } else {
                    runtime_failure(&error).unwrap_or_else(|| error.to_string())
                };
                return format!("assertion evaluation failed ({message}): {detail}");
            }
            if bindings.is_some() {
                "SQLite parameterized query failed (bound values omitted)".into()
            } else {
                format!(
                    "SQLite query failed: {}",
                    runtime_failure(&error).unwrap_or_else(|| error.to_string())
                )
            }
        };
        let mut statement = self.connection.prepare(sql).map_err(&failure)?;
        // Resolve the driver's actual parameter order, not sorted manifest order.
        for index in 1..=statement.parameter_count() {
            let name = statement
                .parameter_name(index)
                .ok_or("unexpected unnamed SQL parameter")?;
            let (bindings, parameters) =
                bindings.ok_or("SQL parameters require a compiled query and bindings")?;
            let parameter = parameters
                .iter()
                .find(|p| p.placeholder() == name)
                .ok_or("unexpected SQL parameter")?;
            let value = bindings
                .get(&parameter.name)
                .ok_or_else(|| format!("missing parameter `{}`", parameter.name))?;
            use rusqlite::types::Value as S;
            let value = match value {
                Value::Null => S::Null,
                Value::Int(value) => S::Integer(*value),
                Value::Bool(value) => S::Integer(i64::from(*value)),
                Value::Float(value) if value.is_finite() => S::Real(*value),
                Value::Float(_) => {
                    return Err(
                        "SQLite cannot bind non-finite Float values (bound values omitted)".into(),
                    );
                }
                Value::String(value) => S::Text(value.clone()),
                Value::Decimal(_) => {
                    return Err("SQLite has no exact Decimal binding (bound values omitted)".into());
                }
            };
            statement
                .raw_bind_parameter(index, value)
                .map_err(&failure)?;
        }
        collect(&mut statement).map_err(failure)
    }

    fn with_query<T>(
        &self,
        query: &CompiledQuery,
        bindings: &Bindings,
        execute: impl FnOnce() -> Result<T, String>,
    ) -> Result<T, String> {
        bindings.check(query)?;
        let asserted = !query.assertions.is_empty();
        if asserted {
            // Never roll back a transaction that belongs to a caller.
            self.connection.execute_batch("BEGIN TRANSACTION").map_err(|error| {
                format!("could not begin assertion validation transaction (asserted queries require no active transaction): {error}")
            })?;
        }
        let result = (|| {
            for assertion in &query.assertions {
                let bound = (!assertion.parameters.is_empty())
                    .then_some((bindings, assertion.parameters.as_slice()));
                self.select(&assertion.sql, bound, Some(&assertion.message))?;
            }
            execute()
        })();
        if !asserted {
            return result;
        }
        match result {
            Ok(output) => {
                if let Err(error) = self.connection.execute_batch("COMMIT") {
                    let _ = self.connection.execute_batch("ROLLBACK");
                    return Err(format!(
                        "could not commit assertion validation transaction: {error}"
                    ));
                }
                Ok(output)
            }
            Err(error) => match self.connection.execute_batch("ROLLBACK") {
                Ok(()) => Err(error),
                Err(rollback) => Err(format!("{error}; rollback failed: {rollback}")),
            },
        }
    }
}

impl Backend for SqliteBackend {
    fn capabilities(&self) -> BackendCapabilities {
        BackendCapabilities::SQLITE
    }

    fn check_catalog(&self, plans: &[ir::Relation]) -> Result<(), String> {
        for plan in plans {
            for scan in scans(plan) {
                let ir::Relation::Scan { table, schema, .. } = scan else {
                    unreachable!()
                };
                let columns = self.table_columns(table)?;
                if columns.is_empty() {
                    return Err(format!(
                        "catalog check failed: table `{table}` not found in SQLite database `{}`",
                        self.database
                    ));
                }
                for field in schema {
                    let (_, actual) = columns.iter().find(|(name, _)| name.eq_ignore_ascii_case(&field.name))
                        .ok_or_else(|| format!("catalog check failed: table `{table}` is missing column `{}` declared in La schema", field.name))?;
                    if !types_compatible(&field.ty, actual) {
                        return Err(format!(
                            "catalog check failed: table `{table}` column `{}` has declared type `{actual}` in SQLite, but La declares `{}`; use a compatible declared type (exact Decimal and native ADT STRUCT storage are unsupported)",
                            field.name,
                            field.ty.as_str()
                        ));
                    }
                }
            }
        }
        Ok(())
    }

    fn compile_query(&self, plan: &ir::Relation) -> Result<CompiledQuery, String> {
        self.check_catalog(std::slice::from_ref(plan))?;
        self.check_contracts(std::slice::from_ref(plan))?;
        crate::sql::compile_query_with_dialect(plan, &SqliteDialect)
    }

    fn emit_sql(&self, plan: &ir::Relation) -> Result<String, String> {
        self.compile_query(plan).map(|query| query.sql)
    }

    fn run(&self, sql: &str) -> Result<String, String> {
        // Prepare one statement at a time so later statements can use schemas
        // created earlier in the batch. Inspect metadata, not a SELECT prefix.
        let mut batch = rusqlite::Batch::new(&self.connection, sql);
        let mut output = String::new();
        while let Some(mut statement) = batch
            .next()
            .map_err(|error| format!("SQLite query preparation failed: {error}"))?
        {
            if statement.parameter_count() != 0 {
                return Err("SQL parameters require a compiled query and bindings".into());
            }
            if statement.column_count() == 0 {
                statement
                    .execute([])
                    .map_err(|error| format!("SQLite execution failed: {error}"))?;
            } else {
                output.push_str(&render_statement(&mut statement).map_err(|error| {
                    format!(
                        "SQLite query failed: {}",
                        runtime_failure(&error).unwrap_or_else(|| error.to_string())
                    )
                })?);
            }
        }
        Ok(output)
    }

    fn run_query(&self, query: &CompiledQuery, bindings: &Bindings) -> Result<String, String> {
        self.with_query(query, bindings, || {
            let bound =
                (!query.parameters.is_empty()).then_some((bindings, query.parameters.as_slice()));
            self.select(query.result_sql(), bound, None)
        })
    }

    fn query_rows(
        &self,
        query: &CompiledQuery,
        bindings: &Bindings,
        columns: &[ir::Field],
    ) -> Result<Vec<Vec<Value>>, String> {
        self.with_query(query, bindings, || {
            let bound =
                (!query.parameters.is_empty()).then_some((bindings, query.parameters.as_slice()));
            self.select_with(query.result_sql(), bound, None, |statement| {
                if statement.column_count() != columns.len() {
                    return Err(rusqlite::Error::InvalidColumnIndex(columns.len()));
                }
                let mut rows = statement.raw_query();
                let mut result = Vec::new();
                while let Some(row) = rows.next()? {
                    result.push(
                        columns
                            .iter()
                            .enumerate()
                            .map(|(index, column)| {
                                let value = row.get_ref(index)?;
                                let invalid = || {
                                    rusqlite::Error::InvalidColumnType(
                                        index,
                                        column.name.clone(),
                                        value.data_type(),
                                    )
                                };
                                Ok(match (value, column.ty.base()) {
                                    (ValueRef::Null, _) if column.ty.is_nullable() => Value::Null,
                                    (ValueRef::Integer(v), ir::Type::Int) => Value::Int(v),
                                    (ValueRef::Integer(v @ (0 | 1)), ir::Type::Bool) => {
                                        Value::Bool(v == 1)
                                    }
                                    (ValueRef::Real(v), ir::Type::Float) => Value::Float(v),
                                    (ValueRef::Text(v), ir::Type::String | ir::Type::Enum(_)) => {
                                        Value::String(
                                            std::str::from_utf8(v).map_err(|_| invalid())?.into(),
                                        )
                                    }
                                    _ => return Err(invalid()),
                                })
                            })
                            .collect::<rusqlite::Result<Vec<_>>>()?,
                    );
                }
                Ok(result)
            })
        })
    }
}

fn scans(plan: &ir::Relation) -> Vec<&ir::Relation> {
    let mut result = Vec::new();
    if matches!(plan, ir::Relation::Scan { .. }) {
        result.push(plan);
    }
    for input in plan.inputs() {
        result.extend(scans(input));
    }
    result
}

fn types_compatible(ty: &ir::Type, declared: &str) -> bool {
    let declared = declared.trim().to_ascii_uppercase();
    // SQLite's documented affinity precedence; an empty or BLOB declaration
    // cannot establish compatibility with any La scalar type.
    let affinity = if declared.contains("INT") {
        "INTEGER"
    } else if ["CHAR", "CLOB", "TEXT"]
        .iter()
        .any(|part| declared.contains(part))
    {
        "TEXT"
    } else if declared.is_empty() || declared.contains("BLOB") {
        "BLOB"
    } else if ["REAL", "FLOA", "DOUB"]
        .iter()
        .any(|part| declared.contains(part))
    {
        "REAL"
    } else {
        "NUMERIC"
    };
    match ty.base() {
        ir::Type::Int => affinity == "INTEGER",
        ir::Type::Bool => affinity == "INTEGER" || matches!(declared.as_str(), "BOOL" | "BOOLEAN"),
        ir::Type::Float => affinity == "REAL",
        ir::Type::String | ir::Type::Enum(_) => affinity == "TEXT",
        _ => false,
    }
}

fn format_value(value: ValueRef<'_>) -> String {
    match value {
        ValueRef::Null => "NULL".into(),
        ValueRef::Integer(value) => value.to_string(),
        ValueRef::Real(value) => value.to_string(),
        ValueRef::Text(value) => String::from_utf8_lossy(value).into_owned(),
        ValueRef::Blob(value) => format!(
            "X'{}'",
            value
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect::<String>()
        ),
    }
}

fn runtime_failure(error: &rusqlite::Error) -> Option<String> {
    let rusqlite::Error::SqliteFailure(_, Some(detail)) = error else {
        return None;
    };
    let encoded = detail.strip_prefix("LA_ERROR:")?;
    if encoded.len() % 2 != 0 || !encoded.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    let bytes = (0..encoded.len())
        .step_by(2)
        .map(|index| u8::from_str_radix(&encoded[index..index + 2], 16).ok())
        .collect::<Option<Vec<_>>>()?;
    String::from_utf8(bytes).ok()
}

fn render_statement(statement: &mut Statement<'_>) -> rusqlite::Result<String> {
    let headers = statement
        .column_names()
        .map(str::to_string)
        .collect::<Vec<_>>();
    let count = headers.len();
    let mut rows = statement.raw_query();
    let mut result_rows = Vec::new();
    while let Some(row) = rows.next()? {
        let values = (0..count)
            .map(|index| row.get_ref(index).map(format_value))
            .collect::<rusqlite::Result<Vec<_>>>()?;
        result_rows.push(values);
    }
    Ok(render_table(
        &headers.iter().map(String::as_str).collect::<Vec<_>>(),
        &result_rows,
    ))
}
