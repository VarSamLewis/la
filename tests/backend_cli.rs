use std::process::Command;

fn la() -> Command {
    Command::new(env!("CARGO_BIN_EXE_la"))
}

#[test]
fn backend_command_help_and_invalid_selectors_do_not_open_files() {
    for command in ["run", "compile", "repl"] {
        let help = la().args([command, "sqlite", "--help"]).output().unwrap();
        assert!(help.status.success());
        let help = String::from_utf8_lossy(&help.stdout);
        assert!(help.contains("[duckdb|sqlite]") && help.contains("duckdb (default)"));
        let invalid = la()
            .args([command, "sqlite", "--native-adts", "missing.la"])
            .output()
            .unwrap();
        assert_eq!(invalid.status.code(), Some(2));
        assert!(String::from_utf8_lossy(&invalid.stderr).contains("only supported by DuckDB"));
        for unsupported in ["postgres", "snowflake"] {
            let output = la()
                .args([command, unsupported, "query.la", "data.db"])
                .output()
                .unwrap();
            assert_eq!(output.status.code(), Some(2));
            assert!(String::from_utf8_lossy(&output.stderr).contains("unsupported backend"));
        }
    }
}

#[cfg(feature = "duckdb-backend")]
#[test]
fn explicit_duckdb_matches_legacy_default_even_with_a_sqlite_extension() {
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let directory = std::path::PathBuf::from("/tmp/opencode")
        .join(format!("la-duckdb-selector-{}-{nonce}", std::process::id()));
    std::fs::create_dir_all(&directory).unwrap();
    let connection = duckdb::Connection::open(directory.join("data.sqlite")).unwrap();
    connection
        .execute_batch("CREATE TABLE rows (id INTEGER); INSERT INTO rows VALUES (7);")
        .unwrap();
    drop(connection);
    std::fs::write(
        directory.join("query.la"),
        "type Row = { id: Int }\ntable<Row>(\"rows\")\n",
    )
    .unwrap();
    for command in ["run", "compile"] {
        let legacy = la()
            .current_dir(&directory)
            .args([command, "query.la", "data.sqlite"])
            .output()
            .unwrap();
        let explicit = la()
            .current_dir(&directory)
            .args([command, "duckdb", "query.la", "data.sqlite"])
            .output()
            .unwrap();
        assert!(
            legacy.status.success() && explicit.status.success(),
            "{}",
            String::from_utf8_lossy(&explicit.stderr)
        );
        assert_eq!(legacy.stdout, explicit.stdout);
    }
}

#[cfg(not(feature = "sqlite-backend"))]
#[test]
fn sqlite_missing_driver_is_an_error_not_a_duckdb_fallback() {
    let output = la().args(["repl", "sqlite"]).output().unwrap();
    assert_eq!(output.status.code(), Some(1));
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(error.contains("SQLite support is not enabled"), "{error}");
}

#[cfg(feature = "sqlite-backend")]
mod sqlite {
    use super::*;
    use std::{io::Write, path::PathBuf, process::Stdio};

    struct Fixture(PathBuf);

    impl Fixture {
        fn new(name: &str) -> Self {
            let nonce = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let path = PathBuf::from("/tmp/opencode")
                .join(format!("la-backend-{name}-{}-{nonce}", std::process::id()));
            std::fs::create_dir_all(&path).unwrap();
            Self(path)
        }

        fn command(&self) -> Command {
            let mut command = la();
            command.current_dir(&self.0);
            command
        }
    }

    #[test]
    fn sqlite_compile_and_run_ignore_extensions_and_bind_query_values() {
        let fixture = Fixture::new("compile-run");
        // Deliberately use a DuckDB extension on a SQLite database.
        let connection = rusqlite::Connection::open(fixture.0.join("data.duckdb")).unwrap();
        connection.execute_batch("CREATE TABLE rows (id INTEGER, name TEXT); INSERT INTO rows VALUES (1, 'Ada'), (2, 'Bea');").unwrap();
        std::fs::write(fixture.0.join("query.la"), "param minimum: Int\ntype Row = { id: Int, name: String }\ntable<Row>(\"rows\") |> assert(.id > 0, \"positive\") |> filter(.id >= minimum) |> select { name = .name } |> order_by(.name)\n").unwrap();
        let compiled = fixture
            .command()
            .args(["compile", "sqlite", "query.la", "data.duckdb"])
            .output()
            .unwrap();
        assert!(
            compiled.status.success(),
            "{}",
            String::from_utf8_lossy(&compiled.stderr)
        );
        let sql = std::fs::read_to_string(fixture.0.join("target/query.sql")).unwrap();
        assert!(sql.contains("la_error(") && sql.contains("AS INTEGER"));
        let manifest = std::fs::read_to_string(fixture.0.join("target/query.params.tsv")).unwrap();
        assert!(manifest.contains("$la_minimum"));
        for args in [
            vec![
                "run",
                "sqlite",
                "query.la",
                "data.duckdb",
                "--param",
                "minimum=2",
            ],
            vec![
                "run",
                "--param",
                "minimum=2",
                "sqlite",
                "query.la",
                "--db",
                "data.duckdb",
            ],
        ] {
            let output = fixture.command().args(args).output().unwrap();
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
            let stdout = String::from_utf8_lossy(&output.stdout);
            assert!(
                stdout.contains("Bea") && !stdout.contains("Ada"),
                "{stdout}"
            );
        }
        let missing = fixture
            .command()
            .args(["run", "sqlite", "query.la", "data.duckdb"])
            .output()
            .unwrap();
        assert_eq!(missing.status.code(), Some(1));
        assert!(String::from_utf8_lossy(&missing.stderr).contains("missing parameter"));
        // An invalid assertion cannot be hidden by a later limit.
        connection
            .execute_batch("INSERT INTO rows VALUES (-1, 'invalid')")
            .unwrap();
        let compiled = fixture
            .command()
            .args(["compile", "sqlite", "query.la", "data.duckdb"])
            .output()
            .unwrap();
        assert!(
            compiled.status.success(),
            "compilation must not validate data"
        );
        let output = fixture
            .command()
            .args([
                "run",
                "sqlite",
                "query.la",
                "data.duckdb",
                "--param",
                "minimum=2",
            ])
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(1));
        assert!(String::from_utf8_lossy(&output.stderr).contains("assertion failed: positive"));
    }

    #[test]
    fn sqlite_repl_reuses_the_selected_connection_and_recovers_after_failure() {
        let fixture = Fixture::new("repl");
        let connection = rusqlite::Connection::open(fixture.0.join("data.db")).unwrap();
        connection
            .execute_batch("CREATE TABLE rows (id INTEGER); INSERT INTO rows VALUES (7);")
            .unwrap();
        for args in [
            vec!["repl", "sqlite", "data.db"],
            vec!["repl", "sqlite", "--db", "data.db"],
        ] {
            let mut child = fixture
                .command()
                .args(args)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .unwrap();
            child.stdin.take().unwrap().write_all(b"type Row = { id: Int };\nlet rows = table<Row>(\"rows\");\nrows |> assert(.id < 0, \"small\");\nrows;\n").unwrap();
            let output = child.wait_with_output().unwrap();
            assert!(output.status.success());
            assert!(String::from_utf8_lossy(&output.stderr).contains("assertion failed: small"));
            assert!(String::from_utf8_lossy(&output.stdout).contains("7"));
        }
        let output = fixture
            .command()
            .args(["repl", "sqlite"])
            .stdin(Stdio::null())
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "empty in-memory SQLite REPL should open"
        );
    }

    #[test]
    fn sqlite_cli_rejects_unadapted_arithmetic_before_execution() {
        let fixture = Fixture::new("contracts");
        let connection = rusqlite::Connection::open(fixture.0.join("data.db")).unwrap();
        connection
            .execute_batch("CREATE TABLE rows (id INTEGER)")
            .unwrap();
        std::fs::write(
            fixture.0.join("query.la"),
            "type Row = { id: Int }\ntable<Row>(\"rows\") |> select { result = .id + 1 }\n",
        )
        .unwrap();
        let output = fixture
            .command()
            .args(["run", "sqlite", "query.la", "data.db"])
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(1));
        assert!(String::from_utf8_lossy(&output.stderr).contains("E_INTEGER_SEMANTICS"));
        assert!(!fixture.0.join("target/query.sql").exists());
    }
}
