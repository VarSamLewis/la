use std::process::Command;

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
    assert!(stdout.contains("la repl [database.duckdb]"));
}

#[test]
fn repl_help_does_not_open_a_database_or_terminal() {
    let output = la()
        .args(["repl", "--help"])
        .output()
        .expect("run repl help");
    assert!(output.status.success());
    assert!(String::from_utf8_lossy(&output.stdout).contains("usage: la repl [database.duckdb]"));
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
