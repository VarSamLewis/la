//! Backend integrations.
//!
//! Backends handle execution and backend-specific checks.  The compiler talks
//! to this small interface, keeping SQL backends interchangeable as support for
//! PostgreSQL and SQLite is added.

use crate::ir;

pub mod capabilities;
pub mod contracts;

/// Explicit engine selection. Database filenames never determine the backend.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum BackendKind {
    #[default]
    DuckDb,
    Sqlite,
}

impl BackendKind {
    pub fn name(self) -> &'static str {
        match self {
            Self::DuckDb => "duckdb",
            Self::Sqlite => "sqlite",
        }
    }

    pub fn open(self, path: &str, native_adts: bool) -> Result<Box<dyn Backend>, String> {
        if native_adts && self != Self::DuckDb {
            return Err("--native-adts is only supported by DuckDB".into());
        }
        match self {
            Self::DuckDb => {
                #[cfg(feature = "duckdb-backend")]
                {
                    let backend = if native_adts {
                        duckdb::DuckDbBackend::open_with_native_adts(path)?
                    } else {
                        duckdb::DuckDbBackend::open(path)?
                    };
                    Ok(Box::new(backend))
                }
                #[cfg(not(feature = "duckdb-backend"))]
                {
                    let _ = path;
                    Err("DuckDB support is not enabled in this build; install the default build or rebuild with `--features duckdb-system` or `--features duckdb-bundled`".into())
                }
            }
            Self::Sqlite => {
                #[cfg(feature = "sqlite-backend")]
                {
                    Ok(Box::new(sqlite::SqliteBackend::open(path)?))
                }
                #[cfg(not(feature = "sqlite-backend"))]
                {
                    let _ = path;
                    Err("SQLite support is not enabled in this build; install the default build or rebuild with `--features sqlite-backend`".into())
                }
            }
        }
    }
}

impl std::str::FromStr for BackendKind {
    type Err = String;

    fn from_str(name: &str) -> Result<Self, Self::Err> {
        match name {
            "duckdb" => Ok(Self::DuckDb),
            "sqlite" => Ok(Self::Sqlite),
            _ => Err(format!(
                "unsupported backend `{name}`; supported backends: duckdb, sqlite"
            )),
        }
    }
}

#[cfg(any(feature = "duckdb-backend", feature = "sqlite-backend"))]
mod table;

#[cfg(feature = "sqlite-backend")]
pub mod sqlite;

pub trait Backend {
    /// Capabilities of this adapter's emitted operations, not just its engine.
    fn capabilities(&self) -> capabilities::BackendCapabilities;
    fn check_catalog(&self, plans: &[ir::Relation]) -> Result<(), String>;
    fn run(&self, sql: &str) -> Result<String, String>;
    fn emit_sql(&self, plan: &ir::Relation) -> Result<String, String>;

    /// Buffered, typed results for embedding. Never recover values from CLI text.
    fn query_rows(
        &self,
        _query: &crate::parameters::CompiledQuery,
        _bindings: &crate::parameters::Bindings,
        _columns: &[ir::Field],
    ) -> Result<Vec<Vec<crate::parameters::Value>>, String> {
        Err("this backend does not support typed results".into())
    }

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

// Dynamic backend selection without losing optimized compilation, metadata,
// parameter binding, or assertion handling to the trait's default methods.
impl<B: Backend + ?Sized> Backend for Box<B> {
    fn query_rows(
        &self,
        query: &crate::parameters::CompiledQuery,
        bindings: &crate::parameters::Bindings,
        columns: &[ir::Field],
    ) -> Result<Vec<Vec<crate::parameters::Value>>, String> {
        (**self).query_rows(query, bindings, columns)
    }
    fn capabilities(&self) -> capabilities::BackendCapabilities {
        (**self).capabilities()
    }
    fn check_catalog(&self, plans: &[ir::Relation]) -> Result<(), String> {
        (**self).check_catalog(plans)
    }
    fn run(&self, sql: &str) -> Result<String, String> {
        (**self).run(sql)
    }
    fn emit_sql(&self, plan: &ir::Relation) -> Result<String, String> {
        (**self).emit_sql(plan)
    }
    fn compile_query(
        &self,
        plan: &ir::Relation,
    ) -> Result<crate::parameters::CompiledQuery, String> {
        (**self).compile_query(plan)
    }
    fn run_query(
        &self,
        query: &crate::parameters::CompiledQuery,
        bindings: &crate::parameters::Bindings,
    ) -> Result<String, String> {
        (**self).run_query(query, bindings)
    }
    fn numeric_catalog(&self, plans: &[ir::Relation]) -> Result<contracts::NumericCatalog, String> {
        (**self).numeric_catalog(plans)
    }
    fn check_contracts(&self, plans: &[ir::Relation]) -> Result<(), String> {
        (**self).check_contracts(plans)
    }
    fn optimize_plan(&self, portable: &ir::Relation) -> Result<ir::Relation, String> {
        (**self).optimize_plan(portable)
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
