//! Backend integrations.
//!
//! Backends handle execution and backend-specific checks.  The compiler talks
//! to this small interface, keeping SQL backends interchangeable as support for
//! PostgreSQL and SQLite is added.

use crate::ir;

pub mod capabilities;
pub mod contracts;

pub trait Backend {
    /// Capabilities of this adapter's emitted operations, not just its engine.
    fn capabilities(&self) -> capabilities::BackendCapabilities;
    fn check_catalog(&self, plans: &[ir::Relation]) -> Result<(), String>;
    fn run(&self, sql: &str) -> Result<String, String>;
    fn emit_sql(&self, plan: &ir::Relation) -> Result<String, String>;

    fn compile_query(
        &self,
        plan: &ir::Relation,
    ) -> Result<crate::parameters::CompiledQuery, String> {
        crate::parameters::CompiledQuery::from_plan(self.emit_sql(plan)?, plan)
    }

    /// Backends must opt into parameter binding; never fall back to interpolation.
    fn run_query(
        &self,
        query: &crate::parameters::CompiledQuery,
        bindings: &crate::parameters::Bindings,
    ) -> Result<String, String> {
        bindings.check(query)?;
        if !query.assertions.is_empty() {
            return Err("this backend does not support assertion preflights".into());
        }
        if !query.parameters.is_empty() {
            return Err("this backend does not support parameter binding".into());
        }
        self.run(&query.sql)
    }

    /// Catalog type metadata only; implementations must not scan stored values.
    fn numeric_catalog(
        &self,
        _plans: &[ir::Relation],
    ) -> Result<contracts::NumericCatalog, String> {
        Ok(contracts::NumericCatalog::default())
    }

    fn check_contracts(&self, plans: &[ir::Relation]) -> Result<(), String> {
        let catalog = self.numeric_catalog(plans)?;
        contracts::check_contracts(plans, self.capabilities(), &catalog)
            .map_err(|diagnostic| diagnostic.to_string())
    }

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

    pub fn check_catalog(_path: &str, _plans: &[ir::Relation]) -> Result<(), String> {
        Err(UNAVAILABLE.to_string())
    }

    pub fn check_contracts(_path: &str, _plans: &[ir::Relation]) -> Result<(), String> {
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

    pub fn run_query(
        _path: &str,
        _query: &crate::parameters::CompiledQuery,
        _bindings: &crate::parameters::Bindings,
    ) -> Result<String, String> {
        Err(UNAVAILABLE.to_string())
    }
}
