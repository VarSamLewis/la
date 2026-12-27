use la::{backend::Backend, execution, parameters::Value};

fn exercise(backend: &dyn Backend) {
    backend.run("CREATE TABLE entries (id BIGINT, active BOOLEAN, note VARCHAR); INSERT INTO entries VALUES (1, TRUE, 'NULL'), (2, FALSE, NULL);").unwrap();
    let source = r#"
param minimum: Int
type Entry = { id: Int, active: Bool, note: String? }
table<Entry>("entries") |> filter(.id >= minimum) |> order_by(.id)
"#;
    let result = execution::execute(backend, source, [("minimum".into(), Value::Int(1))]).unwrap();
    assert_eq!(result.columns.len(), 3);
    assert_eq!(result.columns[1].name, "active");
    assert!(matches!(result.rows[0][0], Value::Int(1)));
    assert!(matches!(result.rows[0][1], Value::Bool(true)));
    assert!(matches!(&result.rows[0][2], Value::String(s) if s == "NULL"));
    assert!(matches!(result.rows[1][2], Value::Null));
    let empty = execution::execute(backend, source, [("minimum".into(), Value::Int(3))]).unwrap();
    assert!(empty.rows.is_empty());
    assert_eq!(empty.columns, result.columns);
    let error = execution::execute(backend, source, []).err().unwrap();
    assert_eq!(error.kind, execution::ErrorKind::Programming);
    let asserted = r#"
param minimum: Int
type Entry = { id: Int }
table<Entry>("entries") |> assert(.id >= minimum, "minimum") |> filter(false)
"#;
    let error = execution::execute(backend, asserted, [("minimum".into(), Value::Int(2))])
        .err()
        .unwrap();
    assert_eq!(error.kind, execution::ErrorKind::Operational);
    assert!(error.message.contains("assertion failed: minimum"));
    // Failure rolls back the assertion snapshot and leaves the connection usable.
    assert!(execution::execute(backend, source, [("minimum".into(), Value::Int(1))]).is_ok());
    for invalid in ["type Entry = { id: Int }", "1\n2"] {
        assert_eq!(
            execution::execute(backend, invalid, []).err().unwrap().kind,
            execution::ErrorKind::Programming
        );
    }
    assert!(execution::execute(backend, "table<Entry>(\"entries\")", []).is_err());
}

#[cfg(feature = "sqlite-backend")]
#[test]
fn sqlite_typed_execution() {
    exercise(&la::backend::sqlite::SqliteBackend::open(":memory:").unwrap());
}

#[cfg(feature = "duckdb-backend")]
#[test]
fn duckdb_typed_execution() {
    exercise(&la::backend::duckdb::DuckDbBackend::open(":memory:").unwrap());
}
