use std::process::Command;

use la::{
    check::check_source_quiet,
    testing::{TestOutcome, run_source},
};

#[test]
fn example_file_runs_without_query_plans_or_a_backend() {
    let source = include_str!("../examples/example-tests.la");
    let checked = check_source_quiet(source).unwrap();
    assert!(checked.plans.is_empty());
    let report = run_source(source, None).unwrap();
    assert!(report.is_success());
    assert_eq!(report.passed(), 2);
    assert!(report.render().contains("2 passed; 0 failed; 0 errors"));
    la::fmt::check_format(source).unwrap();
}

#[test]
fn calls_conditionals_comparisons_and_recursion_are_evaluated() {
    let source = r#"
fn fact(n: Int) -> Int = if n <= 1 then 1 else n * fact(n - 1)
fn choose(n: Int) -> String = if n < 0 then "negative" else "other"
fn twice(n: Int) -> Int = n + n
test "scalar operations" {
    let n = 5
    expect fact(n) == 120
    expect twice(fact(3)) == 12
    expect choose(-1) == "negative"
    expect choose(0) != "negative"
    expect (n >= 5 and n > 4) or false
    expect not (n < 5)
    expect +n - 2 == 3
    expect "a" < "b"
    expect false < true
    expect if true then true else false
}
"#;
    assert!(run_source(source, None).unwrap().is_success());
}

#[test]
fn expectations_are_checked_but_not_run_by_parse_or_sql_lowering() {
    let source = r#"
fn bad(n: Int) -> Int = n * 2
test "fails only when run" { expect bad(3) == 7 }
type Row = { n: Int }
table<Row>("missing_table") |> select { n = .n }
"#;
    let checked = check_source_quiet(source).unwrap();
    assert_eq!(checked.plans.len(), 1);
    let sql = la::sql::emit_sql(&checked.plans[0]).unwrap();
    assert!(!sql.contains("bad"));
    let report = run_source(source, None).unwrap();
    assert!(matches!(report.tests[0].outcome, TestOutcome::Failed(_)));
    assert!(report.render().contains("actual: 6 == 7"));

    // Merely checking a test must not execute overflowing arithmetic.
    check_source_quiet("test \"overflow\" { expect 9223372036854775807 + 1 == 0 }").unwrap();
}

#[test]
fn failures_have_exact_statement_locations_and_continue_with_other_tests() {
    let source = "// header\n\ntest \"failure\" {\n    let n = 3\n    expect n * 2 == 7\n    expect 9223372036854775807 + 1 == 0\n}\ntest \"after\" { expect true }\n";
    let report = run_source(source, None).unwrap();
    assert_eq!(report.tests.len(), 2);
    assert_eq!(report.tests[1].outcome, TestOutcome::Passed);
    let text = report.render();
    assert!(text.contains("at line 5, column 5"), "{text}");
    assert!(text.contains("expect n * 2 == 7"));
    assert!(text.contains("actual: 6 == 7"));
    assert!(!text.contains("overflow"));
}

#[test]
fn overflow_and_resource_limits_are_execution_errors_not_panics() {
    let source = r#"
fn forever(n: Int) -> Int = forever(n)
test "overflow" { expect 9223372036854775807 + 1 == 0 }
test "recursive limit" { expect forever(0) == 0 }
test "still runs" { expect true }
"#;
    let report = run_source(source, None).unwrap();
    assert!(
        matches!(&report.tests[0].outcome, TestOutcome::Error(message) if message.contains("integer overflow"))
    );
    assert!(
        matches!(&report.tests[1].outcome, TestOutcome::Error(message) if message.contains("evaluation limit exceeded"))
    );
    assert_eq!(report.tests[2].outcome, TestOutcome::Passed);
}

#[test]
fn evaluation_budget_is_shared_across_statements_and_finite_recursion_is_bounded() {
    let mut source = String::from("test \"budget\" {\n");
    for n in 0..10_001 {
        source.push_str(&format!("let n{n} = {n}\n"));
    }
    source.push_str("expect true\n}\n");
    let report = run_source(&source, None).unwrap();
    assert!(
        matches!(&report.tests[0].outcome, TestOutcome::Error(message) if message.contains("evaluation limit exceeded"))
    );
}

#[test]
fn static_errors_are_rejected_even_in_filtered_tests_or_untaken_branches() {
    for source in [
        "test \"wrong type\" { expect 3 }",
        "test \"unknown\" { expect missing == 1 }",
        "fn double(n: Int) -> Int = n * 2\ntest \"argument\" { expect double(true) == 2 }",
        "fn double(n: Int) -> Int = n * 2\ntest \"arity\" { expect double() == 2 }",
        "test \"branch\" { expect if true then true else missing }",
        "test \"one\" { let n = 1 expect n == 1 }\ntest \"two\" { expect n == 1 }",
        "test \"duplicate\" { expect true }\ntest \"duplicate\" { expect true }",
        "test \"\" { expect true }",
        "test \"empty\" { let n = 1 }",
        "test \"duplicate local\" { let n = 1 let n = 2 expect true }",
        "fn f(n: Int) -> Int = n\ntest \"shadow\" { let f = 1 expect true }",
    ] {
        assert!(check_source_quiet(source).is_err(), "{source}");
        assert!(
            run_source(source, Some("does not match")).is_err(),
            "{source}"
        );
    }
}

#[test]
fn unsupported_features_are_rejected_transitively_before_execution() {
    for source in [
        "test \"decimal\" { expect 1.0 == 1.0 }",
        "test \"float\" { expect 1.0f == 1.0f }",
        "test \"division\" { let n = 4 / 2 expect true }",
        "test \"null\" { expect null == 1 }",
        "type Row = { n: Int }\ntest \"table\" { let rows = table<Row>(\"rows\") expect true }",
        "param external: Int\nfn read() -> Int = external\ntest \"external\" { expect read() == 1 }",
        "test \"builtin\" { expect count() == 1 }",
        "fn decimal(n: Decimal) -> Decimal = n\ntest \"signature\" { expect decimal(1) == 1 }",
        "fn decimal() -> Bool = 1.0 == 1.0\nfn indirect() -> Bool = decimal()\ntest \"indirect\" { expect indirect() }",
        "fn unused_branch() -> Bool = if true then true else 1.0 == 1.0\ntest \"branch\" { expect unused_branch() }",
    ] {
        let error = check_source_quiet(source).unwrap_err();
        assert!(error.contains("not supported"), "{source}: {error}");
    }
}

#[test]
fn filters_are_case_sensitive_and_no_matches_are_an_error() {
    let source = "test \"First\" { expect true }\ntest \"second\" { expect false }";
    let report = run_source(source, Some("irs")).unwrap();
    assert_eq!(report.tests.len(), 1);
    assert_eq!(report.tests[0].name, "First");
    assert!(report.is_success());
    assert!(
        run_source(source, Some("first"))
            .unwrap_err()
            .contains("no tests matched")
    );
    assert!(
        run_source("type Row = { n: Int }\ntable<Row>(\"rows\")", None)
            .unwrap_err()
            .contains("no tests matched")
    );
    for source in ["", "fn identity(n: Int) -> Int = n"] {
        assert!(
            run_source(source, None)
                .unwrap_err()
                .contains("no tests matched")
        );
    }
}

#[test]
fn formatter_preserves_tests_comments_and_string_values() {
    let source = "fn same(s: String) -> String = s\n\ntest \"unicode ✓\" {\nlet x = \"expect -- not a comment\" // keep\nexpect same(x) == x\n}\n";
    let formatted = la::fmt::format_source(source).unwrap();
    assert!(formatted.contains("    let x ="));
    assert!(formatted.contains("// keep"));
    assert_eq!(la::fmt::format_source(&formatted).unwrap(), formatted);
    assert!(run_source(&formatted, None).unwrap().is_success());
    for invalid in [
        "test \"nested\" { test \"inner\" { expect true } }",
        "test \"bare\" { true }",
        "expect true",
        "test \"unclosed\" { expect true",
    ] {
        assert!(la::parse_file(invalid).is_err(), "{invalid}");
    }
}

#[test]
fn cli_runs_filters_and_rejects_backend_options() {
    let invoke = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_la"))
            .args(args)
            .output()
            .unwrap()
    };
    let output = invoke(&["test", "examples/example-tests.la"]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(String::from_utf8_lossy(&output.stdout).contains("2 passed; 0 failed; 0 errors"));
    let output = invoke(&["test", "--filter", "double", "examples/example-tests.la"]);
    assert!(output.status.success());
    assert!(String::from_utf8_lossy(&output.stdout).contains("1 passed"));
    let output = invoke(&["test", "--filter", "absent", "examples/example-tests.la"]);
    assert_eq!(output.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&output.stderr).contains("no tests matched"));
    assert!(invoke(&["test", "--help"]).status.success());
    for args in [
        vec!["test", "examples/example-tests.la", "--db", ":memory:"],
        vec!["test", "examples/example-tests.la", "--param", "x=1"],
        vec!["test", "examples/example-tests.la", "--native-adts"],
        vec!["test", "examples/example-tests.la", "--filter"],
        vec!["test", "examples/example-tests.la", "--filter", "--db"],
        vec![
            "test",
            "examples/example-tests.la",
            "--filter",
            "a",
            "--filter",
            "b",
        ],
        vec!["parse", "examples/example-tests.la", "--filter", "a"],
    ] {
        assert_eq!(invoke(&args).status.code(), Some(2), "{args:?}");
    }
}

#[test]
fn cli_failures_exit_one_and_parse_does_not_execute_tests() {
    let directory = std::path::PathBuf::from("/tmp/opencode")
        .join(format!("la-example-tests-{}", std::process::id()));
    std::fs::create_dir_all(&directory).unwrap();
    let path = directory.join("failure.la");
    std::fs::write(&path, "fn double(n: Int) -> Int = n * 2\ntest \"wrong\" { expect double(3) == 7 }\ntest \"after\" { expect true }").unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_la"))
        .arg("test")
        .arg(&path)
        .current_dir(&directory)
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("FAIL wrong"));
    assert!(stdout.contains("actual: 6 == 7"));
    assert!(stdout.contains("PASS after"));
    assert!(!directory.join("target/failure.sql").exists());
    assert!(
        Command::new(env!("CARGO_BIN_EXE_la"))
            .arg("parse")
            .arg(&path)
            .output()
            .unwrap()
            .status
            .success()
    );
}

#[cfg(feature = "duckdb-backend")]
#[test]
fn evaluator_and_sql_agree_on_supported_scalar_functions() {
    use std::collections::HashMap;

    use la::{
        ast,
        eval::{Evaluator, Value},
    };

    let source = r#"
fn calculate(n: Int) -> Int = n * n + 2
fn eligible(n: Int) -> Bool = not (n < 0) and n != 2
fn label(n: Int) -> String = if n < 0 then "negative" else "non-negative"
type Row = { n: Int }
table<Row>("inputs")
|> select { n = .n, calculated = calculate(.n), eligible = eligible(.n), label = label(.n) }
|> order_by(.n)
"#;
    let checked = check_source_quiet(source).unwrap();
    let sql = la::sql::emit_sql(&checked.plans[0]).unwrap();
    let connection = duckdb::Connection::open_in_memory().unwrap();
    connection
        .execute_batch(
            "CREATE TABLE inputs(n BIGINT); INSERT INTO inputs VALUES (-2), (0), (2), (3)",
        )
        .unwrap();
    let functions = checked
        .ast
        .items
        .iter()
        .filter_map(|item| match item {
            ast::Item::Function(function) => Some((function.name.clone(), function.clone())),
            _ => None,
        })
        .collect::<HashMap<_, _>>();
    let rows = connection
        .prepare(&sql)
        .unwrap()
        .query_map([], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, i64>(1)?,
                row.get::<_, bool>(2)?,
                row.get::<_, String>(3)?,
            ))
        })
        .unwrap()
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    assert_eq!(rows.len(), 4);
    for (input, calculated, eligible, label) in rows {
        let mut evaluator = Evaluator::new(&functions);
        for (name, expected) in [
            ("calculate", Value::Int(calculated)),
            ("eligible", Value::Bool(eligible)),
            ("label", Value::String(label)),
        ] {
            let call = ast::Expr::Call {
                name: name.into(),
                args: vec![ast::Expr::Int(input)],
            };
            assert_eq!(
                evaluator.evaluate(&call, &HashMap::new()).unwrap(),
                expected
            );
        }
    }
}
