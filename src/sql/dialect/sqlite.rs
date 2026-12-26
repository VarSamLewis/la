//! Conservative SQLite rendering. Requires the adapter's `la_error` function.

use super::SqlDialect;
use crate::{backend::capabilities::BackendCapabilities, ir, parameters::Parameter};

/// SQLite target with explicit rejections for unadapted numeric/STRUCT behavior.
/// Emitted error paths require a connection initialized by `SqliteBackend`.
pub struct SqliteDialect;

impl SqlDialect for SqliteDialect {
    fn capabilities(&self) -> BackendCapabilities {
        BackendCapabilities::SQLITE
    }

    fn parameter(&self, parameter: &Parameter) -> Result<String, String> {
        let ty = match parameter.ty.base() {
            ir::Type::Int | ir::Type::Bool => "INTEGER",
            ir::Type::Float => "REAL",
            ir::Type::String => "TEXT",
            _ => return Err("SQLite does not support this parameter type; exact Decimal and composite parameters are unavailable".into()),
        };
        Ok(format!("CAST({} AS {ty})", parameter.placeholder()))
    }

    fn numeric_cast(&self, sql: &str, target: &ir::NumericType) -> Result<String, String> {
        let ty = match target {
            ir::NumericType::Int64 => "INTEGER",
            ir::NumericType::Float64 => "REAL",
        };
        Ok(format!("CAST({sql} AS {ty})"))
    }

    fn numeric_literal(&self, literal: &ir::Literal) -> Result<String, String> {
        match literal {
            ir::Literal::Int(value) => Ok(format!("CAST('{value}' AS INTEGER)")),
            ir::Literal::Float(text) => {
                let value: f64 = text.parse().map_err(|_| "invalid Float literal")?;
                if !value.is_finite() {
                    return Err("SQLite does not preserve non-finite Float literals".into());
                }
                Ok(format!("CAST('{text}' AS REAL)"))
            }
            ir::Literal::Decimal(_) => Err("SQLite has no exact Decimal representation".into()),
            _ => Err("expected a numeric literal".into()),
        }
    }

    fn checked_int_sum(&self, _sql: &str) -> Result<String, String> {
        Err("SQLite does not yet implement checked signed-128 integer SUM".into())
    }

    fn call(&self, function: &str, args: &[String]) -> Result<String, String> {
        match function {
            "to_float" if args.len() == 1 => self.numeric_cast(&args[0], &ir::NumericType::Float64),
            "count" | "min" | "max" | "coalesce" => {
                Ok(format!("{}({})", function.to_uppercase(), args.join(", ")))
            }
            // SQLite aggregates can manufacture NULL from non-finite results.
            // Do not claim parity until accumulation semantics are adapted.
            "sum" | "avg" => Err(format!(
                "SQLite {function} is not yet adapted to La's overflow and non-finite result contracts; use DuckDB"
            )),
            _ => Err(format!("SQLite does not support function `{function}`")),
        }
    }

    fn nul_character(&self) -> Result<String, String> {
        Ok("char(0)".into())
    }

    fn runtime_error(&self, message_sql: &str) -> Result<String, String> {
        Ok(format!("la_error({message_sql})"))
    }

    fn assertion(&self, violations_sql: &str, message_sql: &str) -> Result<String, String> {
        Ok(format!(
            "SELECT CASE WHEN EXISTS (\n{}\n) THEN {} ELSE TRUE END AS la_assertion_passed;",
            violations_sql.trim_end_matches(';'),
            self.runtime_error(message_sql)?
        ))
    }

    fn construct(
        &self,
        _variant: &str,
        _fields: &[(String, String)],
        _variants: &[ir::AdtVariant],
    ) -> Result<String, String> {
        Err("SQLite has no native STRUCT representation; use portable flattened ADT columns instead of composite constructor expressions".into())
    }

    fn field_access(&self, _sql: &str, _field: &str) -> Result<String, String> {
        Err("SQLite has no native STRUCT field access; use portable flattened ADT columns".into())
    }
}
