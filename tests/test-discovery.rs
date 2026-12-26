use std::{
    fs,
    path::PathBuf,
    process::Command,
    sync::atomic::{AtomicUsize, Ordering},
};

use la::testing::{TestOutcome, run_path};

static NEXT_DIRECTORY: AtomicUsize = AtomicUsize::new(0);

struct TestDirectory(PathBuf);

impl TestDirectory {
    fn new() -> Self {
        loop {
            let path = PathBuf::from("/tmp/opencode").join(format!(
                "la-test-discovery-{}-{}",
                std::process::id(),
                NEXT_DIRECTORY.fetch_add(1, Ordering::Relaxed)
            ));
            match fs::create_dir(&path) {
                Ok(()) => return Self(path),
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(error) => panic!("could not create test directory: {error}"),
            }
        }
    }

    fn write(&self, name: &str, source: &str) {
        let path = self.0.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, source).unwrap();
    }

    fn cli(&self, args: &[&str]) -> std::process::Output {
        Command::new(env!("CARGO_BIN_EXE_la"))
            .current_dir(&self.0)
            .arg("test")
            .args(args)
            .output()
            .unwrap()
    }
}

impl Drop for TestDirectory {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

#[test]
fn directory_discovery_is_recursive_sorted_and_keeps_file_and_source_order() {
    let directory = TestDirectory::new();
    directory.write(
        "z.la",
        "fn value() -> Int = 2\ntest \"same name\" { expect value() == 2 }",
    );
    directory.write("a.la", "fn value() -> Int = 1\ntest \"second alphabetically\" { expect value() == 1 }\ntest \"first alphabetically\" { expect true }");
    directory.write("nested/deep/b.la", "test \"nested\" { expect true }");
    let report = run_path(&directory.0).unwrap();
    assert!(report.is_success());
    assert_eq!(report.passed(), 4);
    let names = report
        .tests
        .iter()
        .map(|test| test.name.as_str())
        .collect::<Vec<_>>();
    assert!(names[0].ends_with("a.la::second alphabetically"));
    assert!(names[1].ends_with("a.la::first alphabetically"));
    assert!(names[2].ends_with("nested/deep/b.la::nested"));
    assert!(names[3].ends_with("z.la::same name"));
    assert_eq!(report.render(), run_path(&directory.0).unwrap().render());
}

#[test]
fn discovery_uses_parsed_declarations_and_skips_files_without_tests() {
    let directory = TestDirectory::new();
    directory.write(
        "query.la",
        "type Row = { n: Int }\ntable<Row>(\"does_not_exist\") |> assert(false, \"must not run\")",
    );
    directory.write("functions.la", "fn double(n: Int) -> Int = n * 2");
    directory.write("comment.la", "// test \"not real\" { expect false }\n");
    directory.write("string.la", r#""test \"not real\" { expect false }""#);
    directory.write("not-source.txt", "test \"not La\" { expect false }");
    directory.write("actual.la", "test \"real\" { expect true }");
    let report = run_path(&directory.0).unwrap();
    assert!(report.is_success());
    assert_eq!(report.tests.len(), 1);
    assert!(report.tests[0].name.ends_with("actual.la::real"));
    assert!(!directory.0.join("target").exists());
}

#[test]
fn all_discovered_tests_run_regardless_of_their_names() {
    let directory = TestDirectory::new();
    directory.write("a.la", "test \"unrelated\" { expect false }");
    directory.write("b.la", "test \"selected\" { expect true }");
    directory.write(
        "selected-path.la",
        "test \"different name\" { expect false }",
    );
    let report = run_path(&directory.0).unwrap();
    assert!(!report.is_success());
    assert_eq!(report.tests.len(), 3);
    assert_eq!(report.passed(), 1);
    assert!(report.tests[1].name.ends_with("b.la::selected"));
}

#[test]
fn failures_and_file_errors_do_not_stop_other_files() {
    let directory = TestDirectory::new();
    directory.write("a-syntax.la", "test \"broken\" {");
    directory.write("b-types.la", "test \"bad type\" { expect 1 }");
    directory.write(
        "c-failure.la",
        "test \"false expectation\" { expect false }",
    );
    directory.write(
        "d-evaluation.la",
        "test \"overflow\" { expect 9223372036854775807 + 1 == 0 }",
    );
    fs::write(directory.0.join("e-unreadable.la"), [0xff]).unwrap();
    directory.write("z-passes.la", "test \"after errors\" { expect true }");
    let report = run_path(&directory.0).unwrap();
    assert!(!report.is_success());
    assert_eq!(report.tests.len(), 6);
    assert_eq!(report.passed(), 1);
    assert_eq!(
        report
            .tests
            .iter()
            .filter(|test| matches!(test.outcome, TestOutcome::Error(_)))
            .count(),
        4
    );
    let output = report.render();
    assert!(output.contains("1 passed; 1 failed; 4 errors"), "{output}");
    assert!(output.contains("at line 1, column"));
    assert!(output.contains("z-passes.la::after errors"));
}

#[test]
fn hidden_and_generated_entries_are_ignored_during_discovery() {
    let directory = TestDirectory::new();
    for name in [
        ".hidden.la",
        ".git/broken.la",
        ".hidden/broken.la",
        "target/broken.la",
        "nested/target/broken.la",
        "node_modules/broken.la",
    ] {
        directory.write(name, "this is invalid La!");
    }
    directory.write("nested/visible.la", "test \"visible\" { expect true }");
    directory.write(".explicit.la", "test \"explicit\" { expect true }");
    let report = run_path(&directory.0).unwrap();
    assert!(report.is_success());
    assert_eq!(report.tests.len(), 1);
    // An explicitly requested hidden file is still allowed.
    assert!(
        run_path(&directory.0.join(".explicit.la"))
            .unwrap()
            .is_success()
    );
}

#[cfg(unix)]
#[test]
fn symlinks_are_not_followed_and_cannot_create_discovery_cycles() {
    use std::os::unix::fs::symlink;

    let directory = TestDirectory::new();
    let external = TestDirectory::new();
    directory.write("real.la", "test \"real\" { expect true }");
    external.write("external.la", "test \"external\" { expect false }");
    symlink(&directory.0, directory.0.join("cycle")).unwrap();
    symlink(&external.0, directory.0.join("external")).unwrap();
    symlink(
        external.0.join("external.la"),
        directory.0.join("linked.la"),
    )
    .unwrap();
    symlink(directory.0.join("absent"), directory.0.join("dangling.la")).unwrap();
    let report = run_path(&directory.0).unwrap();
    assert!(report.is_success());
    assert_eq!(report.tests.len(), 1);
}

#[test]
fn empty_directories_and_invalid_paths_are_errors() {
    let directory = TestDirectory::new();
    assert!(
        run_path(&directory.0)
            .unwrap_err()
            .contains("no tests found")
    );
    directory.write("query.la", "fn identity(n: Int) -> Int = n");
    assert!(
        run_path(&directory.0)
            .unwrap_err()
            .contains("no tests found")
    );
    assert!(
        run_path(&directory.0.join("query.la"))
            .unwrap_err()
            .contains("no tests found")
    );
    assert!(
        run_path(&directory.0.join("missing"))
            .unwrap_err()
            .contains("could not access test path")
    );
}

#[test]
fn cli_accepts_dot_and_reports_one_combined_summary_and_exit_status() {
    let directory = TestDirectory::new();
    directory.write("a.la", "test \"first\" { expect true }");
    directory.write("nested/b.la", "test \"second\" { expect true }");
    let output = directory.cli(&["."]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("PASS ./a.la::first"), "{stdout}");
    assert!(stdout.contains("PASS ./nested/b.la::second"));
    assert_eq!(stdout.matches("2 passed; 0 failed; 0 errors").count(), 1);
    assert!(!directory.0.join("target").exists());

    directory.write("nested/b.la", "test \"second\" { expect false }");
    let output = directory.cli(&["."]);
    assert_eq!(output.status.code(), Some(1));
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("FAIL ./nested/b.la::second"), "{stdout}");
    assert!(stdout.contains("1 passed; 1 failed; 0 errors"));

    let output = directory.cli(&[".", "--filter", "first"]);
    assert_eq!(output.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&output.stderr).contains("unknown flag: --filter"));
}

#[test]
fn explicit_file_runs_keep_the_existing_output_and_need_no_extension() {
    let directory = TestDirectory::new();
    directory.write("source", "test \"single\" { expect true }");
    let output = directory.cli(&["source"]);
    assert!(output.status.success());
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("PASS single"));
    assert!(!stdout.contains("source::single"));
    let output = directory.cli(&[]);
    assert_eq!(output.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&output.stderr).contains("missing <path> argument"));
}
