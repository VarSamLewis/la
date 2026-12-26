use la::{
    check::check_source_quiet,
    parameters::{Bindings, CompiledQuery},
    sql::compile_query,
};

const SOURCE: &str = r#"
type Row = { id: Int, n: Int? }
let rows = table<Row>("rows")
|> assert(.n >= 0, "n must be non-negative")
rows |> order_by(.id)
"#;

fn compile(source: &str) -> CompiledQuery {
    let checked = check_source_quiet(source).unwrap();
    compile_query(&checked.plans[0]).unwrap()
}

#[test]
fn assertions_compile_to_transactional_preflights_and_preserve_types() {
    let checked = check_source_quiet(SOURCE).unwrap();
    let query = compile_query(&checked.plans[0]).unwrap();
    assert_eq!(query.assertions.len(), 1);
    assert!(query.sql.starts_with("BEGIN TRANSACTION;"));
    assert!(query.sql.ends_with("COMMIT;"));
    assert!(query.assertions[0].sql.contains("WHEN EXISTS"));
    assert!(query.assertions[0].sql.contains("ELSE TRUE"));
    assert!(
        query.assertions[0]
            .sql
            .contains("error('assertion failed: n must be non-negative')")
    );
    assert!(!query.result_sql().contains("error("));
    assert_eq!(query.sql, la::sql::emit_sql(&checked.plans[0]).unwrap());
    assert!(checked.plans[0].schema()[1].ty.is_nullable());
    let normalized = la::numeric::lower_plan(&checked.plans[0]).unwrap();
    assert_eq!(normalized, la::numeric::lower_plan(&normalized).unwrap());
    assert_eq!(query, compile_query(&normalized).unwrap());
    la::fmt::check_format(SOURCE.trim_start()).unwrap();
}

#[test]
fn invalid_assertions_fail_before_sql_execution() {
    for (step, message) in [
        ("assert(.n)", "assert expects 2 arguments"),
        (
            "assert(.n, \"wrong type\")",
            "assert predicate must be Bool",
        ),
        ("assert(.missing > 0, \"missing\")", "unknown"),
        ("assert(.n >= 0, .id)", "literal message string"),
        (
            "assert(.n >= 0, \"one\", \"two\")",
            "assert expects 2 arguments",
        ),
        ("assert(sum(.n) >= 0, \"aggregate\")", "row predicate"),
    ] {
        let source = format!("type Row = {{ id: Int, n: Int? }}\ntable<Row>(\"rows\") |> {step}");
        let error = check_source_quiet(&source).unwrap_err();
        assert!(error.contains(message), "{step}: {error}");
    }
}

#[test]
fn assertion_only_parameters_are_required_and_included_in_the_manifest() {
    let source = r#"
param minimum: Int
type Row = { id: Int, n: Int }
table<Row>("rows") |> assert(.n >= minimum, "minimum") |> select { id = .id }
"#;
    let checked = check_source_quiet(source).unwrap();
    let query = compile_query(&checked.plans[0]).unwrap();
    assert_eq!(query.parameters.len(), 1);
    assert_eq!(query.assertions[0].parameters, query.parameters);
    assert!(!query.result_sql().contains("$minimum"));
    assert!(query.manifest().contains("minimum"));
    assert!(Bindings::parse(&checked.parameters, std::slice::from_ref(&query), &[]).is_err());
    assert!(
        Bindings::parse(
            &checked.parameters,
            &[query],
            &[("minimum".into(), "10".into())]
        )
        .is_ok()
    );
}

#[test]
fn assertions_in_unused_bindings_do_not_add_checks_to_other_queries() {
    let source = r#"
type Row = { id: Int, n: Int }
let unused = table<Row>("rows") |> assert(false, "unused")
table<Row>("rows")
"#;
    let query = compile(source);
    assert!(query.assertions.is_empty());
    assert!(!query.sql.contains("BEGIN"));
}

#[test]
fn messages_are_sql_literals_and_raw_plans_cannot_silently_drop_assertions() {
    let source = "type Row = { n: Int }\ntable<Row>(\"rows\") |> assert(.n > 0, \"O'Brien'); DROP TABLE rows; --\")";
    let checked = check_source_quiet(source).unwrap();
    let query = compile_query(&checked.plans[0]).unwrap();
    assert!(query.sql.contains("O''Brien''); DROP TABLE rows; --"));
    assert!(CompiledQuery::from_plan("SELECT 1".into(), &checked.plans[0]).is_err());
    let mut malformed = checked.plans[0].clone();
    let la::ir::Relation::Assert { schema, .. } = &mut malformed else {
        panic!("assert node")
    };
    schema.clear();
    assert!(
        compile_query(&malformed)
            .unwrap_err()
            .contains("schema mismatch")
    );
}

#[cfg(feature = "duckdb-backend")]
mod execution {
    use super::*;
    use la::backend::{Backend, duckdb::DuckDbBackend};

    fn backend(rows: &str) -> DuckDbBackend {
        let backend = DuckDbBackend::open(":memory:").unwrap();
        backend
            .run("CREATE TABLE rows(id BIGINT, n BIGINT)")
            .unwrap();
        if !rows.is_empty() {
            backend
                .run(&format!("INSERT INTO rows VALUES {rows}"))
                .unwrap();
        }
        backend
    }

    fn execute(
        backend: &DuckDbBackend,
        source: &str,
        supplied: &[(&str, &str)],
    ) -> Result<String, String> {
        let checked = check_source_quiet(source)?;
        let plan = backend.optimize_plan(&checked.plans[0])?;
        backend.check_catalog(std::slice::from_ref(&plan))?;
        backend.check_contracts(std::slice::from_ref(&plan))?;
        let query = backend.compile_query(&plan)?;
        let supplied = supplied
            .iter()
            .map(|(n, v)| (n.to_string(), v.to_string()))
            .collect::<Vec<_>>();
        let bindings =
            Bindings::parse(&checked.parameters, std::slice::from_ref(&query), &supplied)?;
        backend.run_query(&query, &bindings)
    }

    #[test]
    fn passing_assertions_preserve_rows_duplicates_and_order() {
        let backend = backend("(2, 5), (1, 0), (1, 0)");
        let asserted = execute(&backend, SOURCE, &[]).unwrap();
        let plain = execute(
            &backend,
            "type Row = { id: Int, n: Int? }\ntable<Row>(\"rows\") |> order_by(.id)",
            &[],
        )
        .unwrap();
        assert_eq!(asserted, plain);
    }

    #[test]
    fn false_and_null_fail_but_an_empty_relation_passes() {
        for rows in ["(1, -1)", "(1, NULL)"] {
            let backend = backend(rows);
            let error = execute(&backend, SOURCE, &[]).unwrap_err();
            assert_eq!(error, "assertion failed: n must be non-negative");
            // Failure must roll back the internal transaction, not poison the session.
            execute(
                &backend,
                "type Row = { id: Int, n: Int? }\ntable<Row>(\"rows\")",
                &[],
            )
            .unwrap();
            backend.run("BEGIN TRANSACTION").unwrap();
            backend.run("ROLLBACK").unwrap();
        }
        assert!(execute(&backend(""), SOURCE, &[]).is_ok());
    }

    #[test]
    fn later_filters_limits_and_projection_cannot_hide_invalid_rows() {
        let backend = backend("(1, 5), (2, -1)");
        for suffix in [
            "filter(.n >= 0)",
            "filter(false)",
            "order_by(.id) |> limit(1)",
            "select { id = .id }",
            "aggregate { total = count() }",
        ] {
            let source = format!(
                "type Row = {{ id: Int, n: Int? }}\nlet rows = table<Row>(\"rows\") |> assert(.n >= 0, \"invalid n\")\nrows |> {suffix}"
            );
            assert!(
                execute(&backend, &source, &[])
                    .unwrap_err()
                    .contains("invalid n"),
                "{suffix}"
            );
        }
    }

    #[test]
    fn pipeline_position_defines_which_rows_are_checked() {
        let backend = backend("(1, 5), (2, -1)");
        for prefix in ["filter(.n >= 0)", "order_by(.id) |> limit(1)"] {
            let source = format!(
                "type Row = {{ id: Int, n: Int? }}\ntable<Row>(\"rows\") |> {prefix} |> assert(.n >= 0, \"valid subset\")"
            );
            execute(&backend, &source, &[]).unwrap();
        }
        let aggregated = "type Row = { id: Int, n: Int? }\ntable<Row>(\"rows\") |> aggregate { total = sum(.n) } |> assert(.total >= 0, \"total\")";
        execute(&backend, aggregated, &[]).unwrap();
    }

    #[test]
    fn chained_assertions_run_in_dependency_order() {
        let backend = backend("(1, -1)");
        let source = "type Row = { id: Int, n: Int? }\ntable<Row>(\"rows\") |> assert(.n >= 0, \"first\") |> assert(.id > 1, \"second\")";
        let error = execute(&backend, source, &[]).unwrap_err();
        assert!(
            error.contains("first") && !error.contains("second"),
            "{error}"
        );
        backend.run("UPDATE rows SET n = 1").unwrap();
        let error = execute(&backend, source, &[]).unwrap_err();
        assert!(error.contains("second"), "{error}");
    }

    #[test]
    fn assertions_survive_relational_functions_and_join_alias_rebinding() {
        let backend = backend("(1, 5), (2, -1)");
        let source = r#"
type Row = { id: Int, n: Int? }
fn validated(rows: Table<Row>) -> Table<Row> = rows |> assert(.n >= 0, "function assertion")
let checked = table<Row>("rows") |> validated()
table<Row>("rows") |> inner_join(checked, (l, r) -> l.id == r.id and l.id < 0)
|> select { id = l.id }
"#;
        assert!(
            execute(&backend, source, &[])
                .unwrap_err()
                .contains("function assertion")
        );
    }

    #[test]
    fn assertion_predicates_survive_native_adt_rewriting() {
        let backend = DuckDbBackend::open_with_native_adts(":memory:").unwrap();
        backend.run("CREATE TABLE rows(outcome STRUCT(tag VARCHAR, success_value BIGINT, failure_reason VARCHAR)); INSERT INTO rows VALUES ({'tag': 'Success', 'success_value': -1, 'failure_reason': NULL})").unwrap();
        let source = r#"
type Outcome = Success { value: Int } | Failure { reason: String }
type Row = { outcome: Outcome? }
table<Row>("rows")
|> assert(match .outcome { Success { value } -> value >= 0, Failure { reason } -> false, null -> false }, "successful non-negative outcome")
|> filter(false)
"#;
        let error = execute(&backend, source, &[]).unwrap_err();
        assert!(error.contains("successful non-negative outcome"), "{error}");
    }

    #[test]
    fn parameterized_assertions_bind_independently_and_redact_values() {
        let backend = backend("(1, 5)");
        let source = "param minimum: Int\ntype Row = { id: Int, n: Int? }\ntable<Row>(\"rows\") |> assert(.n >= minimum, \"minimum not met\") |> select { id = .id }";
        execute(&backend, source, &[("minimum", "0")]).unwrap();
        let error = execute(&backend, source, &[("minimum", "987654321")]).unwrap_err();
        assert_eq!(error, "assertion failed: minimum not met");
        assert!(!error.contains("987654321"), "{error}");
        assert!(
            execute(&backend, source, &[])
                .unwrap_err()
                .contains("missing parameter")
        );
    }

    #[test]
    fn predicate_execution_errors_keep_the_cause_without_repeating_the_message() {
        let backend = backend("(1, 9223372036854775807)");
        let source = "type Row = { id: Int, n: Int }\ntable<Row>(\"rows\") |> assert(.n * .n == .id, \"valid square\")";
        let error = execute(&backend, source, &[]).unwrap_err();
        assert!(
            error.starts_with("assertion evaluation failed (valid square):"),
            "{error}"
        );
        assert!(error.to_lowercase().contains("overflow"), "{error}");
        assert_eq!(error.matches("valid square").count(), 1);
    }

    #[test]
    fn escaped_messages_cannot_execute_sql_and_failures_leave_tables_intact() {
        let backend = backend("(1, -1)");
        let source = "type Row = { n: Int }\ntable<Row>(\"rows\") |> assert(.n >= 0, \"O'Brien'); DROP TABLE rows; --\")";
        let error = execute(&backend, source, &[]).unwrap_err();
        assert!(error.contains("O'Brien"), "{error}");
        backend.run("SELECT * FROM rows").unwrap();
    }

    #[test]
    fn exported_sql_scripts_enforce_preflights_when_executed_outside_the_runner() {
        let connection = duckdb::Connection::open_in_memory().unwrap();
        connection
            .execute_batch("CREATE TABLE rows(id BIGINT, n BIGINT); INSERT INTO rows VALUES (1, 5)")
            .unwrap();
        let query = compile(SOURCE);
        connection.execute_batch(&query.sql).unwrap();
        connection.execute_batch("UPDATE rows SET n = -1").unwrap();
        let error = connection
            .execute_batch(&query.sql)
            .unwrap_err()
            .to_string();
        assert!(error.contains("n must be non-negative"), "{error}");
        connection.execute_batch("ROLLBACK").unwrap();
    }

    #[test]
    fn documented_assertion_example_runs_and_checks_actual_values() {
        let backend = DuckDbBackend::open(":memory:").unwrap();
        backend.run("CREATE TABLE SALES(SALE_ID BIGINT, AMOUNT DECIMAL(10,2)); INSERT INTO SALES VALUES (1, 5.00)").unwrap();
        let documentation = std::fs::read_to_string("docs/how-to/validate-query-data.md").unwrap();
        let source = documentation
            .split("```la\n")
            .nth(1)
            .unwrap()
            .split("```")
            .next()
            .unwrap();
        execute(&backend, source, &[]).unwrap();
        backend.run("UPDATE SALES SET AMOUNT = -1").unwrap();
        assert!(
            execute(&backend, source, &[])
                .unwrap_err()
                .contains("Sale amount must be non-negative")
        );
    }

    #[test]
    fn repl_bindings_are_deferred_and_a_failed_assertion_does_not_poison_the_session() {
        let backend = backend("(1, -1)");
        let mut session = la::repl::Session::new(backend);
        session.submit("type Row = { id: Int, n: Int? }").unwrap();
        assert!(
            session
                .submit("let checked = table<Row>(\"rows\") |> assert(.n >= 0, \"invalid n\")")
                .unwrap()
                .is_empty()
        );
        assert!(
            session
                .submit("checked |> filter(false)")
                .unwrap_err()
                .contains("invalid n")
        );
        assert_eq!(session.submit("table<Row>(\"rows\")").unwrap().len(), 1);
    }

    #[test]
    fn caller_transactions_are_not_rolled_back_by_the_internal_transaction_guard() {
        let backend = backend("(1, 5)");
        backend.run("BEGIN TRANSACTION").unwrap();
        let error = execute(&backend, SOURCE, &[]).unwrap_err();
        assert!(error.contains("no active transaction"), "{error}");
        backend.run("ROLLBACK").unwrap();
        execute(&backend, SOURCE, &[]).unwrap();
    }

    #[test]
    fn cli_compiles_checks_without_scanning_data_and_run_executes_them() {
        use std::process::Command;

        let directory = std::path::PathBuf::from("/tmp/opencode")
            .join(format!("la-assertions-{}", std::process::id()));
        std::fs::create_dir_all(&directory).unwrap();
        let database = directory.join("data.duckdb");
        let source = directory.join("assertions.la");
        {
            let connection = duckdb::Connection::open(&database).unwrap();
            connection.execute_batch("CREATE OR REPLACE TABLE rows(id BIGINT, n BIGINT); INSERT INTO rows VALUES (1, -1)").unwrap();
        }
        std::fs::write(&source, "type Row = { id: Int, n: Int? }\nlet rows = table<Row>(\"rows\")\nrows |> order_by(.id)\nrows |> assert(.n >= 0, \"n must be non-negative\")\n").unwrap();
        let invoke = |command| {
            Command::new(env!("CARGO_BIN_EXE_la"))
                .arg(command)
                .arg(&source)
                .arg("--db")
                .arg(&database)
                .current_dir(&directory)
                .output()
                .unwrap()
        };
        let output = invoke("compile");
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let artifact = std::fs::read_to_string(directory.join("target/assertions.sql")).unwrap();
        assert!(artifact.contains("BEGIN TRANSACTION") && artifact.contains("assertion failed"));
        let output = invoke("run");
        assert_eq!(output.status.code(), Some(1));
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            stderr.contains("query 2: assertion failed: n must be non-negative"),
            "{stderr}"
        );
        let combined = format!("{}{stderr}", String::from_utf8_lossy(&output.stdout));
        assert_eq!(
            combined.matches("n must be non-negative").count(),
            1,
            "{combined}"
        );
        assert!(
            Command::new(env!("CARGO_BIN_EXE_la"))
                .arg("parse")
                .arg(&source)
                .output()
                .unwrap()
                .status
                .success()
        );
    }
}
