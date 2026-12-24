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
