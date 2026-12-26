//! Target-specific SQL rendering. Query shaping stays in the parent module.
//!
//! These hooks receive rendered SQL expressions, never external bound values.
//! Implementations must reject operations whose La semantics they cannot preserve.

use crate::{backend::capabilities::BackendCapabilities, ir, parameters::Parameter};

mod sqlite;
pub use sqlite::SqliteDialect;

/// Rendering and contract boundary for a SQL target, independent of its driver.
/// Implement every hook explicitly: another engine must not inherit DuckDB syntax.
pub trait SqlDialect {
    fn capabilities(&self) -> BackendCapabilities;
    fn parameter(&self, parameter: &Parameter) -> Result<String, String>;
    fn numeric_cast(&self, sql: &str, target: &ir::NumericType) -> Result<String, String>;
    fn numeric_literal(&self, literal: &ir::Literal) -> Result<String, String>;
    fn checked_int_sum(&self, sql: &str) -> Result<String, String>;
    fn call(&self, function: &str, args: &[String]) -> Result<String, String>;
    fn nul_character(&self) -> Result<String, String>;
    fn runtime_error(&self, message_sql: &str) -> Result<String, String>;
    fn assertion(&self, violations_sql: &str, message_sql: &str) -> Result<String, String>;
    fn construct(
        &self,
        variant: &str,
        fields: &[(String, String)],
        variants: &[ir::AdtVariant],
    ) -> Result<String, String>;
    fn field_access(&self, sql: &str, field: &str) -> Result<String, String>;
}

/// DuckDB SQL rendering, independent of the optional driver.
pub struct DuckDbDialect;

impl SqlDialect for DuckDbDialect {
    fn capabilities(&self) -> BackendCapabilities {
        BackendCapabilities::DUCKDB
    }

    fn parameter(&self, parameter: &Parameter) -> Result<String, String> {
        Ok(format!(
            "CAST({} AS {})",
            parameter.placeholder(),
            parameter.sql_type()?
        ))
    }

    fn numeric_cast(&self, sql: &str, target: &ir::NumericType) -> Result<String, String> {
        let ty = match target {
            ir::NumericType::Int64 => "BIGINT",
            ir::NumericType::Float64 => "DOUBLE",
        };
        Ok(format!("CAST({sql} AS {ty})"))
    }

    fn numeric_literal(&self, literal: &ir::Literal) -> Result<String, String> {
        Ok(match literal {
            ir::Literal::Int(v) => format!("CAST('{v}' AS BIGINT)"),
            ir::Literal::Decimal(v) => {
                let (whole, fraction) = v.split_once('.').ok_or("invalid decimal literal")?;
                let scale = fraction.len();
                let precision = (whole.trim_start_matches('0').len() + scale).max(1);
                format!("CAST('{v}' AS DECIMAL({precision},{scale}))")
            }
            ir::Literal::Float(v) => format!("CAST('{v}' AS DOUBLE)"),
            _ => return Err("expected a numeric literal".into()),
        })
    }

    fn checked_int_sum(&self, sql: &str) -> Result<String, String> {
        Ok(format!("CAST(SUM(CAST({sql} AS HUGEINT)) AS BIGINT)"))
    }

    fn call(&self, function: &str, args: &[String]) -> Result<String, String> {
        if function == "to_float" {
            if args.len() != 1 {
                return Err("to_float expects 1 argument".into());
            }
            return self.numeric_cast(&args[0], &ir::NumericType::Float64);
        }
        Ok(format!("{}({})", function.to_uppercase(), args.join(", ")))
    }

    fn nul_character(&self) -> Result<String, String> {
        Ok("chr(0)".into())
    }

    fn runtime_error(&self, message_sql: &str) -> Result<String, String> {
        Ok(format!("error({message_sql})"))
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
        variant: &str,
        fields: &[(String, String)],
        variants: &[ir::AdtVariant],
    ) -> Result<String, String> {
        let fields = fields
            .iter()
            .map(|(name, sql)| format!("{name} := {sql}"))
            .collect::<Vec<_>>()
            .join(", ");
        let payload = variants
            .iter()
            .map(|item| {
                if item.name == variant {
                    format!("{} := struct_pack({fields})", item.name)
                } else {
                    format!("{} := NULL", item.name)
                }
            })
            .collect::<Vec<_>>()
            .join(", ");
        Ok(format!(
            "struct_pack(tag := '{}', payload := struct_pack({payload}))",
            variant.replace('\'', "''")
        ))
    }

    fn field_access(&self, sql: &str, field: &str) -> Result<String, String> {
        Ok(format!("({sql}).{field}"))
    }
}
