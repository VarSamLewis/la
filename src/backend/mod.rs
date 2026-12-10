//! Backend integrations.
//!
//! Backends handle execution and backend-specific checks.  The compiler talks
//! to this small interface, keeping SQL backends interchangeable as support for
//! PostgreSQL and SQLite is added.

use crate::ir;

pub trait Backend {
    fn check_catalog(&self, plans: &[ir::Relation]) -> Result<(), String>;
    fn run(&self, sql: &str) -> Result<String, String>;

    /// Optimize a portable physical plan for this backend. The default is the
    /// portable plan unchanged; implementations must preserve its semantics.
    fn optimize_plan(&self, portable: &ir::Relation) -> Result<ir::Relation, String> {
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

    pub struct DuckDbBackend;

    impl DuckDbBackend {
        pub fn open(_path: &str) -> Result<Self, String> {
            Err(UNAVAILABLE.to_string())
        }

        pub fn optimize_plans(&self, _plans: &[ir::Relation]) -> Result<Vec<ir::Relation>, String> {
            Err(UNAVAILABLE.to_string())
        }
    }

    impl super::Backend for DuckDbBackend {
        fn check_catalog(&self, _plans: &[ir::Relation]) -> Result<(), String> {
            Err(UNAVAILABLE.to_string())
        }

        fn run(&self, _sql: &str) -> Result<String, String> {
            Err(UNAVAILABLE.to_string())
        }
    }

    pub fn check_catalog(_path: &str, _plans: &[ir::Relation]) -> Result<(), String> {
        Err(UNAVAILABLE.to_string())
    }

    pub fn optimize_native_adt_plans(
        _path: &str,
        _plans: &[ir::Relation],
    ) -> Result<Vec<ir::Relation>, String> {
        Err(UNAVAILABLE.to_string())
    }

    pub fn optimize_adt_plans(
        _path: &str,
        _plans: &[ir::Relation],
    ) -> Result<Vec<ir::Relation>, String> {
        Err(UNAVAILABLE.to_string())
    }

    pub fn run(_path: &str, _sql: &str) -> Result<String, String> {
        Err(UNAVAILABLE.to_string())
    }
}
