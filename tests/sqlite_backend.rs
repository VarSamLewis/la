#![cfg(feature = "sqlite-backend")]

use la::{
    backend::{Backend, sqlite::SqliteBackend},
    parameters::{Bindings, CompiledQuery, Value},
};

fn plan(source: &str) -> la::ir::Relation {
    la::check::check_source(source, |_| {})
        .unwrap()
        .plans
        .remove(0)
}

fn no_bindings() -> Bindings {
    Bindings::parse(&[], &[], &[]).unwrap()
}

fn backend() -> SqliteBackend {
    let backend = SqliteBackend::open(":memory:").unwrap();
    backend.run("CREATE TABLE rows (id INTEGER, name TEXT, active BOOLEAN, value REAL); INSERT INTO rows VALUES (1, 'Ada', 1, 1.25), (2, 'Bea', 0, 2.5), (3, NULL, 1, NULL);").unwrap();
    backend
}

fn run(backend: &SqliteBackend, source: &str) -> Result<String, String> {
    let query = backend.compile_query(&plan(source))?;
    backend.run_query(&query, &no_bindings())
}

#[test]
fn scalar_queries_use_the_shared_table_layout_and_sqlite_storage_values() {
    let backend = backend();
    let output = run(&backend, r#"
type Row = { id: Int, name: String?, active: Bool, value: Float? }
table<Row>("rows") |> filter(.active) |> select { id = .id, name = coalesce(.name, "missing"), value = .value } |> order_by(.id)
"#).unwrap();
    assert!(output.contains("│ 1  │ Ada     │ 1.25  │"), "{output}");
    assert!(output.contains("│ 3  │ missing │ NULL  │"), "{output}");
    assert!(!output.contains("Bea"));
    assert!(
        backend
            .run("-- comment\nWITH x AS (SELECT 7 AS n) SELECT n FROM x")
            .unwrap()
            .contains("7")
    );
    assert!(
        backend
            .run("SELECT X'00ff' AS blob, TRUE AS bool")
            .unwrap()
            .contains("X'00ff'")
    );
}

#[test]
fn bindings_use_driver_order_preserve_case_and_never_interpolate() {
    let backend = backend();
    let source = r#"
param z: String
param a: Int
param A: Int
param active: Bool
param value: Float?
type Row = { id: Int }
table<Row>("rows") |> select { text = z, lower = a, upper = A, active = active, value = value } |> limit(1)
"#;
    let checked = la::check::check_source(source, |_| {}).unwrap();
    let query = backend.compile_query(&checked.plans[0]).unwrap();
    let secret = "'; DROP TABLE rows; --\0雪";
    let bindings = Bindings::from_values(
        &checked.parameters,
        std::slice::from_ref(&query),
        [
            ("z".into(), Value::String(secret.into())),
            ("a".into(), Value::Int(i64::MIN)),
            ("A".into(), Value::Int(i64::MAX)),
            ("active".into(), Value::Bool(true)),
            ("value".into(), Value::Null),
        ],
    )
    .unwrap();
    let output = backend.run_query(&query, &bindings).unwrap();
    assert!(output.contains(secret), "{output}");
    assert!(output.contains(&i64::MIN.to_string()));
    assert!(output.contains(&i64::MAX.to_string()));
    assert!(output.contains("NULL"));
    assert!(!query.sql.contains(secret));
    assert!(
        backend
            .run("SELECT count(*) FROM rows")
            .unwrap()
            .contains("3")
    );
    let error = backend.run_query(&query, &no_bindings()).unwrap_err();
    assert!(error.contains("missing parameter"));

    let mut broken = query.clone();
    broken.sql = "SELECT nonexistent($la_z)".into();
    let error = backend.run_query(&broken, &bindings).unwrap_err();
    assert!(error.contains("bound values omitted"), "{error}");
    assert!(!error.contains(secret));
}

#[test]
fn nonfinite_external_values_are_rejected_before_sqlite_can_convert_nan_to_null() {
    let backend = backend();
    let checked = la::check::check_source("param value: Float\ntype Row = { id: Int }\ntable<Row>(\"rows\") |> select { result = value }\n", |_| {}).unwrap();
    let query = backend.compile_query(&checked.plans[0]).unwrap();
    for value in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        let bindings = Bindings::from_values(
            &checked.parameters,
            std::slice::from_ref(&query),
            [("value".into(), Value::Float(value))],
        )
        .unwrap();
        let error = backend.run_query(&query, &bindings).unwrap_err();
        assert!(error.contains("non-finite Float"));
    }
}

#[test]
fn catalog_checks_are_case_insensitive_metadata_only_and_include_generated_columns() {
    let backend = backend();
    backend.run("CREATE TABLE generated (id INTEGER, doubled INTEGER GENERATED ALWAYS AS (abs(id)) VIRTUAL); INSERT INTO generated(id) VALUES (-1); CREATE VIEW metadata_only AS SELECT id FROM rows WHERE abs(-9223372036854775808) > 0;").unwrap();
    // Evaluating the view predicate would overflow. Compilation must not scan it.
    backend
        .compile_query(&plan(
            "type Row = { id: Int }\ntable<Row>(\"metadata_only\")\n",
        ))
        .unwrap();
    backend
        .compile_query(&plan(
            "type Row = { doubled: Int }\ntable<Row>(\"GENERATED\")\n",
        ))
        .unwrap();
    backend
        .compile_query(&plan(
            "type Row = { ID: Int, NAME: String? }\ntable<Row>(\"ROWS\")\n",
        ))
        .unwrap();
    for (source, expected) in [
        (
            "type Row = { id: Int }\ntable<Row>(\"absent\")\n",
            "not found",
        ),
        (
            "type Row = { absent: Int }\ntable<Row>(\"rows\")\n",
            "missing column",
        ),
        (
            "type Row = { name: Int }\ntable<Row>(\"rows\")\n",
            "declared type",
        ),
    ] {
        assert!(
            backend
                .compile_query(&plan(source))
                .unwrap_err()
                .contains(expected)
        );
    }
    backend
        .run("CREATE TABLE ambiguous (n NUMERIC, raw BLOB, empty);")
        .unwrap();
    for field in ["n: Int", "raw: String", "empty: String"] {
        let source = format!("type Row = {{ {field} }}\ntable<Row>(\"ambiguous\")\n");
        assert!(backend.compile_query(&plan(&source)).is_err());
    }
}

#[test]
fn assertions_cannot_be_pruned_and_failure_rolls_back_only_the_internal_transaction() {
    let backend = backend();
    let prefix = "type Row = { id: Int, name: String? }\ntable<Row>(\"rows\")";
    let output = run(
        &backend,
        &format!("{prefix} |> assert(.id > 0, \"positive\") |> order_by(.id)\n"),
    )
    .unwrap();
    assert!(output.contains("Ada"));
    for suffix in [
        "|> limit(1)",
        "|> filter(.id < 0)",
        "|> select { result = 1 }",
    ] {
        let error = run(
            &backend,
            &format!("{prefix} |> assert(.id < 2, \"small\") {suffix}\n"),
        )
        .unwrap_err();
        assert_eq!(error, "assertion failed: small");
    }
    assert_eq!(
        run(
            &backend,
            &format!("{prefix} |> assert(.name == \"Ada\", \"named\")\n")
        )
        .unwrap_err(),
        "assertion failed: named"
    );
    run(
        &backend,
        &format!("{prefix} |> filter(.id < 0) |> assert(.id < 0, \"empty\")\n"),
    )
    .unwrap();
    // Earlier failures leave the connection usable. A caller transaction isn't ours.
    backend
        .run("BEGIN; INSERT INTO rows VALUES (4, 'caller', 1, NULL);")
        .unwrap();
    let error = run(
        &backend,
        &format!("{prefix} |> assert(.id > 0, \"positive\")\n"),
    )
    .unwrap_err();
    assert!(error.contains("no active transaction"));
    assert!(
        backend
            .run("SELECT name FROM rows WHERE id = 4")
            .unwrap()
            .contains("caller")
    );
    backend.run("ROLLBACK").unwrap();
    assert!(
        !backend
            .run("SELECT name FROM rows WHERE id = 4")
            .unwrap()
            .contains("caller")
    );
}

#[test]
fn assertion_parameters_messages_and_predicate_errors_are_handled_independently() {
    let backend = backend();
    let source = "param maximum: Int\ntype Row = { id: Int }\ntable<Row>(\"rows\") |> assert(.id < maximum, \"small\") |> select { result = 1 }\n";
    let checked = la::check::check_source(source, |_| {}).unwrap();
    let mut query = backend.compile_query(&checked.plans[0]).unwrap();
    let bindings = Bindings::from_values(
        &checked.parameters,
        std::slice::from_ref(&query),
        [("maximum".into(), Value::Int(2))],
    )
    .unwrap();
    assert_eq!(
        backend.run_query(&query, &bindings).unwrap_err(),
        "assertion failed: small"
    );
    query.assertions[0].sql =
        "SELECT abs(-9223372036854775808) WHERE $la_maximum IS NOT NULL".into();
    let error = backend.run_query(&query, &bindings).unwrap_err();
    assert!(error.contains("assertion evaluation failed"), "{error}");
    assert!(error.contains("bound values omitted"), "{error}");
    let message = "quote'; DROP TABLE rows; --\0雪";
    let source = "type Row = { id: Int }\ntable<Row>(\"rows\") |> assert(.id < 0, \"quote'; DROP TABLE rows; --\\u{0}雪\")\n";
    assert_eq!(
        run(&backend, source).unwrap_err(),
        format!("assertion failed: {message}")
    );
    assert!(backend.run("SELECT count(*) FROM rows").is_ok());
}

#[test]
fn flattened_adt_matches_validate_stored_payloads_at_runtime() {
    let backend = backend();
    backend.run("CREATE TABLE tasks (status_tag TEXT, status_pending_reason TEXT, status_complete_receipt TEXT); INSERT INTO tasks VALUES ('Pending', 'waiting', NULL), ('Complete', NULL, 'done');").unwrap();
    let source = r#"
type Status = Pending { reason: String } | Complete { receipt: String }
type Row = { status: Status }
table<Row>("tasks") |> select { result = match .status { Pending { reason } -> reason, Complete { receipt } -> receipt } }
"#;
    let query = backend.compile_query(&plan(source)).unwrap();
    assert!(query.sql.contains("la_error("));
    let output = backend.run_query(&query, &no_bindings()).unwrap();
    assert!(output.contains("waiting") && output.contains("done"));
    for values in [
        "('Unknown', NULL, NULL)",
        "('Pending', NULL, NULL)",
        "('Pending', 'x', 'inactive')",
    ] {
        backend
            .run(&format!(
                "DELETE FROM tasks; INSERT INTO tasks VALUES {values};"
            ))
            .unwrap();
        assert!(
            backend
                .run_query(&query, &no_bindings())
                .unwrap_err()
                .contains("invalid ADT value")
        );
    }
}

#[test]
fn unsupported_numeric_contracts_are_rejected_not_replaced_with_sqlite_defaults() {
    let backend = backend();
    for (step, expected) in [
        ("select { result = .id + 1 }", "E_INTEGER_SEMANTICS"),
        ("select { result = -.id }", "E_INTEGER_SEMANTICS"),
        ("select { result = .id / 2 }", "E_DIVISION_SEMANTICS"),
        ("select { result = 0.1 }", "E_BACKEND_DECIMAL"),
        ("select { result = .value + 1.0f }", "E_FLOAT_SEMANTICS"),
        ("filter(.value == 1.0f)", "E_FLOAT_SEMANTICS"),
        ("aggregate { result = sum(.id) }", "E_AGGREGATE_SEMANTICS"),
        ("aggregate { result = avg(.id) }", "not yet adapted"),
        ("aggregate { result = sum(.value) }", "not yet adapted"),
    ] {
        let source =
            format!("type Row = {{ id: Int, value: Float? }}\ntable<Row>(\"rows\") |> {step}\n");
        let error = backend.compile_query(&plan(&source)).unwrap_err();
        assert!(error.contains(expected), "{step}: {error}");
    }
}

#[test]
fn joins_grouping_distinct_ordering_and_limits_execute_on_sqlite() {
    let backend = backend();
    let output = run(
        &backend,
        r#"
type Row = { id: Int, name: String? }
let rows = table<Row>("rows")
rows |> filter(.id < 3) |> left_join(rows |> filter(.id == 1), (l, r) -> l.id == r.id)
|> select { id = l.id, name = r.name } |> order_by(desc(.name)) |> limit(2)
"#,
    )
    .unwrap();
    assert!(
        output.find("Ada").unwrap() < output.find("NULL").unwrap(),
        "{output}"
    );
    let output = run(&backend, "type Row = { active: Bool, id: Int }\ntable<Row>(\"rows\") |> group_by(.active) |> aggregate { count = count(), low = min(.id), high = max(.id) } |> order_by(.count)\n").unwrap();
    assert!(output.contains("count") && output.contains("low") && output.contains("high"));
    let output = run(
        &backend,
        "type Row = { active: Bool }\ntable<Row>(\"rows\") |> distinct() |> order_by(.active)\n",
    )
    .unwrap();
    assert_eq!(output.lines().count(), 6, "{output}");
}

#[test]
fn literal_nul_strings_and_finite_float_bindings_round_trip() {
    let backend = backend();
    let output = run(&backend, "type Row = { id: Int }\ntable<Row>(\"rows\") |> select { text = \"a\\u{0}雪\", value = 1.25f } |> limit(1)\n").unwrap();
    assert!(output.contains("a\0雪") && output.contains("1.25"));
    let checked = la::check::check_source("param v: Float\ntype Row = { id: Int }\ntable<Row>(\"rows\") |> select { result = v } |> limit(1)\n", |_| {}).unwrap();
    let query = backend.compile_query(&checked.plans[0]).unwrap();
    let bindings = Bindings::from_values(
        &checked.parameters,
        std::slice::from_ref(&query),
        [("v".into(), Value::Float(1.25))],
    )
    .unwrap();
    assert!(
        backend
            .run_query(&query, &bindings)
            .unwrap()
            .contains("1.25")
    );
}

#[test]
fn file_databases_persist_across_connections_and_session_keeps_memory_state() {
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let path =
        std::env::temp_dir().join(format!("la-sqlite-{}-{nonce}.sqlite", std::process::id()));
    let path_text = path.to_str().unwrap();
    {
        let backend = SqliteBackend::open(path_text).unwrap();
        backend
            .run("CREATE TABLE persisted (id INTEGER); INSERT INTO persisted VALUES (7);")
            .unwrap();
    }
    let persisted = SqliteBackend::open(path_text).unwrap();
    assert!(
        run(
            &persisted,
            "type Row = { id: Int }\ntable<Row>(\"persisted\")\n"
        )
        .unwrap()
        .contains("7")
    );
    drop(persisted);
    std::fs::remove_file(path).unwrap();

    let mut session = la::repl::Session::new(backend());
    session
        .submit("type Row = { id: Int }\nlet rows = table<Row>(\"rows\")\n")
        .unwrap();
    let output = session.submit("rows |> filter(.id == 1)\n").unwrap();
    assert!(output[0].contains("1"));
}

#[test]
fn raw_sql_parameters_require_a_manifest_instead_of_silent_null_binding() {
    let backend = backend();
    assert!(
        backend
            .run("SELECT $la_secret")
            .unwrap_err()
            .contains("compiled query and bindings")
    );
    let query = CompiledQuery::new("SELECT ?1".into(), []).unwrap();
    assert!(
        backend
            .run_query(&query, &no_bindings())
            .unwrap_err()
            .contains("SQL parameter")
    );
}

#[cfg(feature = "duckdb-backend")]
#[test]
fn portable_queries_and_assertion_failures_agree_with_duckdb() {
    use la::backend::duckdb::DuckDbBackend;

    let sqlite = backend();
    let duckdb = DuckDbBackend::open(":memory:").unwrap();
    duckdb.run("CREATE TABLE rows (id INTEGER, name VARCHAR); INSERT INTO rows VALUES (1, 'Ada'), (2, 'Bea'), (3, NULL);").unwrap();
    for source in [
        "type Row = { id: Int, name: String? }\ntable<Row>(\"rows\") |> select { name = coalesce(.name, \"missing\"), id = .id } |> order_by(.id)\n",
        "type Row = { id: Int }\ntable<Row>(\"rows\") |> aggregate { count = count(), low = min(.id), high = max(.id) }\n",
        "type Row = { id: Int, name: String? }\nlet rows = table<Row>(\"rows\")\nrows |> left_join(rows |> filter(.id == 1), (l, r) -> l.id == r.id) |> select { id = l.id, name = r.name } |> order_by(.id)\n",
        "type Row = { id: Int }\ntable<Row>(\"rows\") |> assert(.id > 0, \"positive\") |> order_by(desc(.id)) |> limit(2)\n",
        "type Row = { id: Int }\ntable<Row>(\"rows\") |> assert(.id < 2, \"small\") |> limit(1)\n",
    ] {
        let plan = plan(source);
        let sqlite_query = sqlite.compile_query(&plan).unwrap();
        let duckdb_query = duckdb.compile_query(&plan).unwrap();
        assert_eq!(
            sqlite.run_query(&sqlite_query, &no_bindings()),
            duckdb.run_query(&duckdb_query, &no_bindings()),
            "{source}"
        );
    }
}
