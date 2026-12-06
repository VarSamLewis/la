//! Backend integrations.
//!
//! Backends handle execution and backend-specific checks.  The compiler talks
//! to this small interface, keeping SQL backends interchangeable as support for
//! PostgreSQL and SQLite is added.

use crate::ir;

pub trait Backend {
    fn check_catalog(&self, plans: &[ir::Relation]) -> Result<(), String>;
    fn run(&self, sql: &str) -> Result<String, String>;

    /// Let a backend replace the portable ADT layout with a native one when
    /// explicitly configured and catalog-compatible. Backends default to the
    /// canonical flattened representation.
    fn optimize_adt_schema(
        &self,
        portable: &ir::PhysicalFieldMapping,
    ) -> Result<ir::PhysicalFieldMapping, String> {
        Ok(portable.clone())
    }
}

#[cfg(feature = "duckdb-backend")]
pub mod duckdb;

/// Placeholder used when the optional DuckDB driver is not compiled in. This
/// leaves `la parse` and compiler-front-end development free of native backend
/// build work, while providing an actionable error for backend commands.
#[cfg(not(feature = "duckdb-backend"))]
pub mod duckdb {
    use crate::ir;

    const UNAVAILABLE: &str = "DuckDB support is not enabled in this build; rerun with `cargo run --features duckdb-backend -- ...` (or use `duckdb-bundled` for a self-contained source build)";

    pub fn check_catalog(_path: &str, _plans: &[ir::Relation]) -> Result<(), String> {
        Err(UNAVAILABLE.to_string())
    }

    pub fn run(_path: &str, _sql: &str) -> Result<String, String> {
        Err(UNAVAILABLE.to_string())
    }
}
