//! Language-neutral execution API. No terminal formatting or persistent declarations.

use crate::{ast, backend::Backend, ir, lower, parameters, validate};

/// A buffered result, including metadata even when no rows matched.
pub struct QueryResult {
    pub columns: Vec<ir::Field>,
    pub rows: Vec<Vec<parameters::Value>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErrorKind {
    Programming,
    Operational,
    NotSupported,
}

#[derive(Debug)]
pub struct Error {
    pub kind: ErrorKind,
    pub message: String,
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for Error {}

/// Shared compiler boundary used by embedded execution and the REPL.
pub fn compile(
    backend: &dyn Backend,
    file: &ast::File,
) -> Result<Vec<(ir::Relation, parameters::CompiledQuery)>, String> {
    let plans =
        lower::lower_submission(file).map_err(|err| format!("[name/schema resolution] {err}"))?;
    let plans = plans
        .iter()
        .map(|plan| {
            validate::validate_plan(plan).map_err(|err| format!("[type/shape] {err}"))?;
            backend
                .optimize_plan(plan)
                .map_err(|err| format!("[physical optimization] {err}"))
        })
        .collect::<Result<Vec<_>, _>>()?;
    backend
        .check_catalog(&plans)
        .map_err(|err| format!("[catalog] {err}"))?;
    backend
        .check_contracts(&plans)
        .map_err(|err| format!("[backend contracts] {err}"))?;
    plans
        .into_iter()
        .map(|plan| {
            let query = backend
                .compile_query(&plan)
                .map_err(|err| format!("[sql] {err}"))?;
            Ok((plan, query))
        })
        .collect()
}

/// Execute exactly one result-producing La expression with native typed values.
/// Declarations belong only to this call. Parameters never enter generated SQL.
pub fn execute(
    backend: &dyn Backend,
    source: &str,
    values: impl IntoIterator<Item = (String, parameters::Value)>,
) -> Result<QueryResult, Error> {
    let programming = |message| Error {
        kind: ErrorKind::Programming,
        message,
    };
    let file = crate::parse_file(source).map_err(|err| programming(format!("[syntax] {err}")))?;
    if file
        .items
        .iter()
        .filter(|item| matches!(item, ast::Item::Expr(_)))
        .count()
        != 1
    {
        return Err(programming(
            "execute() requires exactly one result-producing La query".into(),
        ));
    }
    let mut compiled = compile(backend, &file).map_err(programming)?;
    let (plan, query) = compiled.remove(0);
    let columns = plan.schema().to_vec();
    if columns
        .iter()
        .any(|column| matches!(column.ty.base(), ir::Type::Adt(_)))
    {
        return Err(Error {
            kind: ErrorKind::NotSupported,
            message: "ADT result values are not supported by the typed execution API; project scalar fields instead".into(),
        });
    }
    let declarations = parameters::declarations(&file).map_err(programming)?;
    let bindings =
        parameters::Bindings::from_values(&declarations, std::slice::from_ref(&query), values)
            .map_err(programming)?;
    let rows = backend
        .query_rows(&query, &bindings, &columns)
        .map_err(|message| Error {
            kind: ErrorKind::Operational,
            message,
        })?;
    Ok(QueryResult { columns, rows })
}
