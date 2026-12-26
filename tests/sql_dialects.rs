use std::cell::RefCell;

use la::{
    backend::capabilities::BackendCapabilities,
    ir,
    parameters::Parameter,
    sql::{
        compile_query, compile_query_with_dialect,
        dialect::{DuckDbDialect, SqlDialect},
    },
};

struct RecordingDialect {
    calls: RefCell<Vec<&'static str>>,
    capabilities: BackendCapabilities,
    reject_errors: bool,
}

impl Default for RecordingDialect {
    fn default() -> Self {
        Self {
            calls: RefCell::new(Vec::new()),
            capabilities: BackendCapabilities::DUCKDB,
            reject_errors: false,
        }
    }
}

macro_rules! forward {
    ($name:ident($($arg:ident: $ty:ty),*)) => {
        fn $name(&self, $($arg: $ty),*) -> Result<String, String> {
            self.calls.borrow_mut().push(stringify!($name));
            DuckDbDialect.$name($($arg),*)
        }
    };
}

impl SqlDialect for RecordingDialect {
    fn capabilities(&self) -> BackendCapabilities {
        self.capabilities
    }

    forward!(parameter(parameter: &Parameter));
    forward!(numeric_cast(sql: &str, target: &ir::NumericType));
    forward!(numeric_literal(literal: &ir::Literal));
    forward!(checked_int_sum(sql: &str));
    forward!(call(function: &str, args: &[String]));
    forward!(nul_character());
    forward!(construct(variant: &str, fields: &[(String, String)], variants: &[ir::AdtVariant]));
    forward!(field_access(sql: &str, field: &str));

    fn runtime_error(&self, message_sql: &str) -> Result<String, String> {
        self.calls.borrow_mut().push("runtime_error");
        if self.reject_errors {
            return Err("test dialect cannot raise runtime errors".into());
        }
        DuckDbDialect.runtime_error(message_sql)
    }

    fn assertion(&self, violations_sql: &str, message_sql: &str) -> Result<String, String> {
        self.calls.borrow_mut().push("assertion");
        if self.reject_errors {
            return Err("test dialect cannot execute assertions".into());
        }
        DuckDbDialect.assertion(violations_sql, message_sql)
    }
}

fn plans(source: &str) -> Vec<ir::Relation> {
    la::check::check_source(source, |_| {}).unwrap().plans
}

#[test]
fn explicit_duckdb_matches_legacy_templates_and_manifests_for_all_examples() {
    for entry in std::fs::read_dir("examples").unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_none_or(|extension| extension != "la") {
            continue;
        }
        let source = std::fs::read_to_string(&path).unwrap();
        // Example-test-only files have no relational plans.
        let ast = la::parse_file(&source).unwrap();
        for plan in la::lower::lower_file(&ast).unwrap() {
            let legacy = compile_query(&plan).unwrap();
            let explicit = compile_query_with_dialect(&plan, &DuckDbDialect).unwrap();
            assert_eq!(legacy.sql, explicit.sql, "{}", path.display());
            assert_eq!(legacy.parameters, explicit.parameters);
            assert_eq!(legacy.assertions, explicit.assertions);
        }
    }
}

#[test]
fn dialect_hooks_reach_nested_queries_and_assertion_preflights() {
    let source = r#"
param minimum: Int
type Row = { n: Int }
table<Row>("rows")
|> assert(.n > minimum, "positive")
|> select { n = .n }
|> aggregate { total = sum(.n), average = avg(.n) }
"#;
    let dialect = RecordingDialect::default();
    let plan = plans(source).remove(0);
    let query = compile_query_with_dialect(&plan, &dialect).unwrap();
    assert_eq!(query.assertions.len(), 1);
    assert_eq!(query.parameters.len(), 1);
    assert!(query.assertions[0].sql.contains("$la_minimum"));
    for hook in [
        "parameter",
        "assertion",
        "checked_int_sum",
        "numeric_cast",
        "call",
    ] {
        assert!(
            dialect.calls.borrow().contains(&hook),
            "missing hook {hook}"
        );
    }
}

#[test]
fn target_contracts_are_checked_before_rendering() {
    let dialect = RecordingDialect {
        capabilities: BackendCapabilities::SQLITE,
        ..Default::default()
    };
    for expression in [".n + 1", "0.1", ".n / 2"] {
        let source = format!(
            "type Row = {{ n: Int }}\ntable<Row>(\"rows\") |> select {{ result = {expression} }}\n"
        );
        let error = compile_query_with_dialect(&plans(&source)[0], &dialect).unwrap_err();
        assert!(error.contains("SQLite"), "{error}");
        assert!(dialect.calls.borrow().is_empty());
    }
}

#[test]
fn unsupported_assertions_and_adt_errors_are_not_silently_emitted_as_duckdb() {
    let dialect = RecordingDialect {
        reject_errors: true,
        ..Default::default()
    };
    let assertion =
        plans("type Row = { n: Int }\ntable<Row>(\"rows\") |> assert(.n > 0, \"positive\")\n")
            .remove(0);
    assert_eq!(
        compile_query_with_dialect(&assertion, &dialect).unwrap_err(),
        "test dialect cannot execute assertions"
    );

    let adt = plans(
        r#"
type Status = Pending { reason: String } | Complete { receipt: String }
type Row = { status: Status }
table<Row>("rows") |> select {
    result = match .status {
        Pending { reason } -> reason,
        Complete { receipt } -> receipt
    }
}
"#,
    )
    .remove(0);
    assert_eq!(
        compile_query_with_dialect(&adt, &dialect).unwrap_err(),
        "test dialect cannot raise runtime errors"
    );
}
