use std::process::Command;
#[cfg(feature = "duckdb-backend")]
use std::{io::Write, process::Stdio};

fn la() -> Command {
    Command::new(env!("CARGO_BIN_EXE_la"))
}

#[test]
fn version_is_available_without_a_source_file() {
    let output = la().arg("--version").output().expect("run la");
    assert!(output.status.success());
    assert_eq!(String::from_utf8_lossy(&output.stdout), "la v0.0.1\n");
}

#[test]
fn help_is_available_without_a_source_file() {
    let output = la().arg("--help").output().expect("run la");
    assert!(output.status.success());
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("la [--verbose] parse [--show] <file.la>"));
    assert!(stdout.contains("-V, --version"));
    assert!(stdout.contains("--verbose"));
    assert!(stdout.contains("fmt [--check]"));
    assert!(
        la().args(["fmt", "--help"])
            .output()
            .unwrap()
            .status
            .success()
    );
}

#[test]
fn command_help_lists_only_applicable_options_and_both_help_spellings_work() {
    for command in ["parse", "fmt", "test", "compile", "run", "repl"] {
        let invoke = |flag| la().args([command, flag]).output().unwrap();
        let long = invoke("--help");
        let short = invoke("-h");
        assert!(long.status.success() && short.status.success(), "{command}");
        assert_eq!(long.stdout, short.stdout, "{command}");
        assert!(long.stderr.is_empty());
        let help = String::from_utf8_lossy(&long.stdout);
        assert!(help.contains("-h, --help"), "{help}");
        assert!(help.contains("--verbose"));
        assert_eq!(help.contains("--show"), command == "parse", "{help}");
        assert_eq!(help.contains("--check"), command == "fmt", "{help}");
        assert_eq!(help.contains("--param"), command == "run", "{help}");
        assert_eq!(
            help.contains("--db"),
            matches!(command, "compile" | "run" | "repl"),
            "{help}"
        );
        assert!(!help.contains("--filter"));
        if command == "test" {
            assert!(
                help.contains("la test .") && help.contains("directory"),
                "{help}"
            );
        }
    }
    let long = la().arg("--help").output().unwrap();
    let short = la().arg("-h").output().unwrap();
    assert!(long.status.success() && short.status.success());
    assert_eq!(long.stdout, short.stdout);
}

#[test]
fn verbose_flag_emits_debug_logs_to_stderr() {
    let quiet = la()
        .args(["parse", "examples/v0.la"])
        .output()
        .expect("run quiet parse");
    assert!(quiet.status.success());
    assert!(!String::from_utf8_lossy(&quiet.stderr).contains("[DEBUG]"));

    let verbose = la()
        .args(["--verbose", "parse", "examples/v0.la"])
        .output()
        .expect("run verbose parse");
    assert!(verbose.status.success());
    assert!(String::from_utf8_lossy(&verbose.stderr).contains("[DEBUG]"));
}

#[test]
fn invalid_arguments_return_usage_error() {
    let output = la().arg("--unknown").output().expect("run la");
    assert_eq!(output.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&output.stderr).contains("usage:"));
}

#[test]
fn parameter_flags_are_run_only_and_require_unique_assignments() {
    for args in [
        vec!["run", "query.la", "--param"],
        vec!["run", "query.la", "--param", "missing-equals"],
        vec!["run", "query.la", "--param", "=value"],
        vec!["run", "query.la", "--param", "x=1", "--param", "x=2"],
        vec!["parse", "query.la", "--param", "x=1"],
        vec!["compile", "query.la", "--db", ":memory:", "--param", "x=1"],
        vec!["repl", "--param", "x=1"],
    ] {
        let output = la().args(&args).output().unwrap();
        assert_eq!(output.status.code(), Some(2), "{args:?}");
    }
}

#[cfg(feature = "duckdb-backend")]
#[test]
fn parameterized_cli_compiles_without_values_and_runs_with_separate_bindings() {
    let directory = std::path::PathBuf::from("/tmp/opencode")
        .join(format!("la-parameters-cli-{}", std::process::id()));
    std::fs::create_dir_all(&directory).unwrap();
    let database = directory.join("data.duckdb");
    let source = directory.join("query.la");
    {
        let connection = duckdb::Connection::open(&database).unwrap();
        connection
            .execute_batch(
                "CREATE OR REPLACE TABLE rows(n BIGINT); INSERT INTO rows VALUES (1), (2)",
            )
            .unwrap();
    }
    std::fs::write(&source, "param minimum: Int\ntype Row = { n: Int }\ntable<Row>(\"rows\") |> filter(.n >= minimum)\n").unwrap();
    let invoke = |command: &str, values: &[&str]| {
        la().current_dir(&directory)
            .arg(command)
            .arg(&source)
            .arg("--db")
            .arg(&database)
            .args(values)
            .output()
            .unwrap()
    };
    let parsed = la().args(["parse"]).arg(&source).output().unwrap();
    assert!(
        parsed.status.success(),
        "{}",
        String::from_utf8_lossy(&parsed.stderr)
    );
    let compiled = invoke("compile", &[]);
    assert!(
        compiled.status.success(),
        "{}",
        String::from_utf8_lossy(&compiled.stderr)
    );
    let sql = std::fs::read_to_string(directory.join("target/query.sql")).unwrap();
    let manifest = std::fs::read_to_string(directory.join("target/query.params.tsv")).unwrap();
    assert!(sql.contains("$la_minimum"));
    assert!(manifest.contains("1\t$la_minimum\tminimum\tInt"));
    for minimum in ["minimum=1", "minimum=2"] {
        let output = invoke("run", &["--param", minimum]);
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(stdout.contains("│ 2"), "{stdout}");
        if minimum == "minimum=2" {
            assert!(!stdout.contains("│ 1"), "{stdout}");
        }
        assert_eq!(
            std::fs::read_to_string(directory.join("target/query.sql")).unwrap(),
            sql
        );
        assert_eq!(
            std::fs::read_to_string(directory.join("target/query.params.tsv")).unwrap(),
            manifest
        );
    }
    let missing = invoke("run", &[]);
    assert_eq!(missing.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&missing.stderr).contains("missing parameter `minimum`"));
    let invalid = invoke("run", &["--param", "minimum=private-value"]);
    assert_eq!(invalid.status.code(), Some(1));
    assert!(!String::from_utf8_lossy(&invalid.stderr).contains("private-value"));
    assert!(!String::from_utf8_lossy(&invalid.stdout).contains("private-value"));

    std::fs::write(&source, "param a: Int\nparam b: Int\ntype Row = { n: Int }\ntable<Row>(\"rows\") |> select { n = .n + a }\ntable<Row>(\"rows\") |> select { n = b }\n").unwrap();
    let missing_later = invoke("run", &["--param", "a=9223372036854775807"]);
    let stderr = String::from_utf8_lossy(&missing_later.stderr);
    assert!(stderr.contains("missing parameter `b`"), "{stderr}");
    assert!(!stderr.contains("overflow"), "{stderr}");
}

#[test]
fn every_command_has_consistent_help_and_rejects_duplicate_databases() {
    for command in ["parse", "fmt", "compile", "run", "repl"] {
        let output = la()
            .args(["--verbose", command, "--help"])
            .output()
            .unwrap();
        assert!(output.status.success());
        let help = String::from_utf8_lossy(&output.stdout);
        assert!(help.contains(command), "{help}");
        if matches!(command, "compile" | "run" | "repl") {
            assert!(
                help.contains("--native-adts") && help.contains("--db"),
                "{help}"
            );
        }
    }
    for args in [
        vec!["repl", "--db", "a", "b"],
        vec!["repl", "a", "--db", "b"],
        vec!["run", "query.la", "--db", "a", "--db", "b"],
        vec!["compile", "query.la", "a", "--db", "b"],
        vec!["repl", "--db", "--native-adts"],
        vec!["compile", "query.la"],
    ] {
        let output = la().args(&args).output().unwrap();
        assert_eq!(
            output.status.code(),
            Some(2),
            "{args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
}

#[cfg(feature = "duckdb-backend")]
#[test]
fn repl_database_forms_and_flags_reach_the_shared_parser() {
    let path = std::env::temp_dir().join(format!("la-repl-args-{}.duckdb", std::process::id()));
    {
        let conn = duckdb::Connection::open(&path).unwrap();
        conn.execute_batch("CREATE TABLE rows(id INT); INSERT INTO rows VALUES (7)")
            .unwrap();
    }
    for named in [true, false] {
        let mut command = la();
        command.args(["repl", "--native-adts", "--verbose"]);
        if named {
            command.arg("--db");
        }
        let mut child = command
            .arg(&path)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(b"type Row = { id: Int };\ntable<Row>(\"rows\");\n")
            .unwrap();
        let output = child.wait_with_output().unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(String::from_utf8_lossy(&output.stdout).contains('7'));
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            stderr.contains("[DEBUG]") && !stderr.contains("REPL error"),
            "{stderr}"
        );
    }
    std::fs::remove_file(path).unwrap();
}

#[test]
fn formatter_checks_without_writing_and_parse_accepts_noncanonical_style() {
    let path = std::env::temp_dir().join(format!("la-format-{}.la", std::process::id()));
    let source = "type Row = {\n\tid: Int\n}\ntable<Row>(\"rows\") |> project { value = .id }  ";
    std::fs::write(&path, source).unwrap();
    let parsed = la().arg("parse").arg(&path).output().unwrap();
    assert!(
        parsed.status.success(),
        "{}",
        String::from_utf8_lossy(&parsed.stderr)
    );
    let check = la().args(["fmt", "--check"]).arg(&path).output().unwrap();
    assert_eq!(check.status.code(), Some(1));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), source);
    let formatted = la().arg("fmt").arg(&path).output().unwrap();
    assert!(
        formatted.status.success(),
        "{}",
        String::from_utf8_lossy(&formatted.stderr)
    );
    let expected = la::fmt::format_source(source).unwrap();
    assert_eq!(std::fs::read_to_string(&path).unwrap(), expected);
    assert!(
        la().args(["fmt", "--check"])
            .arg(&path)
            .status()
            .unwrap()
            .success()
    );

    let invalid = "type Row = { id: Int }\ntable<Row>(\"bad\\q\")";
    std::fs::write(&path, invalid).unwrap();
    assert_eq!(
        la().arg("fmt").arg(&path).output().unwrap().status.code(),
        Some(1)
    );
    assert_eq!(std::fs::read_to_string(&path).unwrap(), invalid);
    std::fs::remove_file(path).unwrap();
    for args in [
        ["parse", "--check", "examples/v0.la"],
        ["fmt", "--db", "db"],
        ["fmt", "--native-adts", "examples/v0.la"],
    ] {
        assert_eq!(la().args(args).output().unwrap().status.code(), Some(2));
    }
}

#[cfg(feature = "duckdb-backend")]
#[test]
fn repl_accumulates_input_recovers_from_errors_and_exits_on_eof() {
    let mut child = la()
        .args(["repl", ":memory:"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("start repl");
    child.stdin.take().unwrap().write_all(
        b"type Row = {\n    id: Int\n};\ntype Row = { id: String };\nfn increment(n: Int) -> Int = n + 1;\nmissing;\n/* incomplete input at EOF\n"
    ).unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("duplicate declaration `Row`"), "{stderr}");
    assert!(stderr.contains("missing"), "{stderr}");
    assert!(!stderr.contains("[format]"), "{stderr}");
    assert!(!stderr.contains("increment"), "{stderr}");
}

#[cfg(not(feature = "duckdb-backend"))]
#[test]
fn repl_without_duckdb_reports_an_actionable_error() {
    let output = la().arg("repl").output().unwrap();
    assert_eq!(output.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&output.stderr).contains("DuckDB support is not enabled"));
}
