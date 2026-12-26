//! Backend-independent scalar example test checking, execution, and reporting.

use std::{
    collections::{HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
};

use crate::{
    ast,
    eval::{self, EvalError, Evaluator, Value},
    ir,
};

/// Validate the supported subset before execution, including untaken branches
/// and transitively called functions. This never evaluates user expressions.
pub(crate) fn check_tests(
    file: &ast::File,
    functions: &HashMap<String, ast::FunctionDecl>,
) -> Result<(), String> {
    let mut names = HashSet::new();
    for item in &file.items {
        let ast::Item::Test(test) = item else {
            continue;
        };
        if test.name.trim().is_empty() || !names.insert(&test.name) {
            return Err(format!("empty or duplicate test name `{}`", test.name));
        }
        if !test
            .statements
            .iter()
            .any(|s| matches!(s.kind, ast::TestStatementKind::Expect(_)))
        {
            return Err(format!(
                "test `{}` must contain at least one expectation",
                test.name
            ));
        }
        let mut locals = HashMap::new();
        let mut visited = HashSet::new();
        for statement in &test.statements {
            let result = (|| {
                let expr = match &statement.kind {
                    ast::TestStatementKind::Let(binding) => &binding.value,
                    ast::TestStatementKind::Expect(expr) => expr,
                };
                check_supported(expr, functions, &mut visited)?;
                let ty =
                    crate::lower::infer_function_expr(expr, &locals, functions, &mut Vec::new())?;
                match &statement.kind {
                    ast::TestStatementKind::Let(binding) => {
                        if functions.contains_key(&binding.name)
                            || locals.insert(binding.name.as_str(), ty).is_some()
                        {
                            return Err(format!(
                                "duplicate or shadowed test binding `{}`",
                                binding.name
                            ));
                        }
                    }
                    ast::TestStatementKind::Expect(_) if ty != ir::Type::Bool => {
                        return Err(format!("expect requires Bool, got {ty:?}"));
                    }
                    _ => {}
                }
                Ok(())
            })();
            result.map_err(|error: String| {
                format!("test `{}`: {error}\n  in {}", test.name, statement.source)
            })?;
        }
    }
    Ok(())
}

fn check_supported(
    expr: &ast::Expr,
    functions: &HashMap<String, ast::FunctionDecl>,
    visited: &mut HashSet<String>,
) -> Result<(), String> {
    use ast::{BinaryOp as B, Expr as E};
    match expr {
        E::Int(_) | E::Bool(_) | E::String(_) | E::Ident(_) => Ok(()),
        E::Unary { expr, .. } => check_supported(expr, functions, visited),
        E::Binary { left, op, right } => {
            if *op == B::Div {
                return Err("division produces Float and is not supported in example tests yet".into());
            }
            check_supported(left, functions, visited)?;
            check_supported(right, functions, visited)?;
            Ok(())
        }
        E::If { condition, then_branch, else_branch } => {
            for expr in [condition, then_branch, else_branch] {
                check_supported(expr, functions, visited)?;
            }
            Ok(())
        }
        E::Call { name, args } => {
            let function = functions.get(name).ok_or_else(|| format!("function `{name}` is not supported in example tests; only user-defined scalar functions are supported"))?;
            for ty in function.params.iter().map(|p| &p.ty).chain(function.return_type.iter()) {
                if !matches!(ty.name.as_str(), "Int" | "Bool" | "String") {
                    return Err(format!("type `{}` in `{name}` is not supported in example tests; supported types are Int, Bool, String", ty.name));
                }
            }
            for arg in args {
                check_supported(arg, functions, visited)?;
            }
            if visited.insert(name.clone()) {
                check_supported(&function.body, functions, visited)?;
            }
            Ok(())
        }
        E::Table { .. } | E::Parameter(_) | E::ColumnRef(_) | E::QualifiedColumn { .. } | E::Pipeline { .. } => Err("database access, external parameters, and relations are not supported in example tests".into()),
        _ => Err("expression is not supported in example tests; supported types are Int, Bool, String (no NULLs, ADTs, or relation fixtures yet)".into()),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TestOutcome {
    Passed,
    Failed(String),
    Error(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TestResult {
    pub name: String,
    pub outcome: TestOutcome,
}

#[derive(Debug)]
pub struct TestReport {
    pub tests: Vec<TestResult>,
}

impl TestReport {
    pub fn passed(&self) -> usize {
        self.tests
            .iter()
            .filter(|test| test.outcome == TestOutcome::Passed)
            .count()
    }

    pub fn is_success(&self) -> bool {
        !self.tests.is_empty() && self.passed() == self.tests.len()
    }

    pub fn render(&self) -> String {
        let mut output = String::new();
        for test in &self.tests {
            match &test.outcome {
                TestOutcome::Passed => output.push_str(&format!("PASS {}\n", test.name)),
                TestOutcome::Failed(message) => {
                    output.push_str(&format!("FAIL {}\n{message}\n", test.name))
                }
                TestOutcome::Error(message) => {
                    output.push_str(&format!("ERROR {}\n{message}\n", test.name))
                }
            }
        }
        output.push_str(&format!(
            "\n{} passed; {} failed; {} errors\n",
            self.passed(),
            self.tests
                .iter()
                .filter(|t| matches!(t.outcome, TestOutcome::Failed(_)))
                .count(),
            self.tests
                .iter()
                .filter(|t| matches!(t.outcome, TestOutcome::Error(_)))
                .count()
        ));
        output
    }
}

/// Check the entire source, then run all tests. Top-level query plans are never
/// emitted or executed.
pub fn run_source(source: &str) -> Result<TestReport, String> {
    let report = run_discovered_source(source)?;
    if report.tests.is_empty() {
        return Err("no tests found in source".into());
    }
    Ok(report)
}

/// Run an explicit source file or recursively discover .la files in a directory.
/// Directory results qualify test names by source path; declarations never cross
/// file boundaries. Files without tests are skipped, but discovery/read/parse/type
/// errors are reported and do not prevent other files from running.
pub fn run_path(path: &Path) -> Result<TestReport, String> {
    let metadata =
        fs::metadata(path).map_err(|error| format!("could not access test path: {error}"))?;
    if metadata.is_file() {
        let source =
            fs::read_to_string(path).map_err(|error| format!("could not read source: {error}"))?;
        return run_source(&source);
    }
    if !metadata.is_dir() {
        return Err("test path must be a file or directory".into());
    }
    let mut sources = Vec::new();
    let mut report = TestReport { tests: Vec::new() };
    discover_sources(path, &mut sources, &mut report);
    sources.sort();
    for source_path in sources {
        let result = fs::read_to_string(&source_path)
            .map_err(|error| format!("could not read source: {error}"))
            .and_then(|source| run_discovered_source(&source));
        match result {
            Ok(file_report) => {
                report
                    .tests
                    .extend(file_report.tests.into_iter().map(|mut test| {
                        test.name = format!("{}::{}", source_path.display(), test.name);
                        test
                    }));
            }
            Err(error) => record_file_error(&mut report, &source_path, error),
        }
    }
    if report.tests.is_empty() {
        return Err("no tests found in directory".into());
    }
    Ok(report)
}

fn discover_sources(directory: &Path, sources: &mut Vec<PathBuf>, report: &mut TestReport) {
    let entries =
        fs::read_dir(directory).and_then(|entries| entries.collect::<Result<Vec<_>, _>>());
    let mut entries = match entries {
        Ok(entries) => entries,
        Err(error) => {
            record_file_error(
                report,
                directory,
                format!("could not discover sources: {error}"),
            );
            return;
        }
    };
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        if entry.file_name().as_encoded_bytes().starts_with(b".") {
            continue;
        }
        let path = entry.path();
        let file_type = match entry.file_type() {
            Ok(file_type) => file_type,
            Err(error) => {
                record_file_error(
                    report,
                    &path,
                    format!("could not inspect source entry: {error}"),
                );
                continue;
            }
        };
        if file_type.is_dir() {
            if entry.file_name() != "target" && entry.file_name() != "node_modules" {
                discover_sources(&path, sources, report);
            }
        } else if file_type.is_file() && path.extension().is_some_and(|extension| extension == "la")
        {
            // file_type does not follow symlinks, preventing cycles, duplicate
            // execution, and traversal outside the requested directory tree.
            sources.push(path);
        }
    }
}

fn record_file_error(report: &mut TestReport, path: &Path, error: String) {
    report.tests.push(TestResult {
        name: path.display().to_string(),
        outcome: TestOutcome::Error(error),
    });
}

fn run_discovered_source(source: &str) -> Result<TestReport, String> {
    // Discovery parses source to find actual test declarations, not text that
    // merely looks like a test inside a comment or string.
    if !crate::parse_file(source)?
        .items
        .iter()
        .any(|item| matches!(item, ast::Item::Test(_)))
    {
        return Ok(TestReport { tests: Vec::new() });
    }
    let checked = crate::check::check_source_quiet(source)?;
    let functions = checked
        .ast
        .items
        .iter()
        .filter_map(|item| match item {
            ast::Item::Function(function) => Some((function.name.clone(), function.clone())),
            _ => None,
        })
        .collect::<HashMap<_, _>>();
    let mut tests = Vec::new();
    for item in &checked.ast.items {
        let ast::Item::Test(test) = item else {
            continue;
        };
        tests.push(TestResult {
            name: test.name.clone(),
            outcome: run_test(source, test, &functions),
        });
    }
    Ok(TestReport { tests })
}

fn run_test(
    source: &str,
    test: &ast::TestDecl,
    functions: &HashMap<String, ast::FunctionDecl>,
) -> TestOutcome {
    let mut evaluator = Evaluator::new(functions);
    let mut env = HashMap::new();
    for statement in &test.statements {
        let result = match &statement.kind {
            ast::TestStatementKind::Let(binding) => {
                evaluator.evaluate(&binding.value, &env).map(|value| {
                    env.insert(binding.name.clone(), value);
                    None
                })
            }
            ast::TestStatementKind::Expect(expr) => {
                evaluate_expectation(&mut evaluator, expr, &env).map(Some)
            }
        };
        match result {
            Ok(Some((Value::Bool(true), _))) | Ok(None) => {}
            Ok(Some((Value::Bool(false), observed))) => {
                return TestOutcome::Failed(format!(
                    "{}\n  actual: {observed}",
                    statement_context(source, statement)
                ));
            }
            Ok(Some((value, _))) => {
                return TestOutcome::Error(format!(
                    "{}\n  expect requires Bool, got {value}",
                    statement_context(source, statement)
                ));
            }
            Err(error) => {
                return TestOutcome::Error(format!(
                    "{}\n  {error}",
                    statement_context(source, statement)
                ));
            }
        }
    }
    TestOutcome::Passed
}

fn statement_context(source: &str, statement: &ast::TestStatement) -> String {
    let prefix = &source[..statement.offset];
    let line = prefix.bytes().filter(|b| *b == b'\n').count() + 1;
    let column = prefix.rsplit('\n').next().unwrap_or("").chars().count() + 1;
    format!("  at line {line}, column {column}\n  {}", statement.source)
}

fn evaluate_expectation(
    evaluator: &mut Evaluator<'_>,
    expr: &ast::Expr,
    env: &HashMap<String, Value>,
) -> Result<(Value, String), EvalError> {
    if let ast::Expr::Binary { left, op, right } = expr {
        evaluator.step()?;
        // Evaluate operands once, retaining their concrete values for diagnostics.
        let left = evaluator.evaluate(left, env)?;
        let right = evaluator.evaluate(right, env)?;
        use ast::BinaryOp as B;
        let symbol = match op {
            B::Eq => "==",
            B::NotEq => "!=",
            B::Lt => "<",
            B::Lte => "<=",
            B::Gt => ">",
            B::Gte => ">=",
            B::And => "and",
            B::Or => "or",
            B::Add => "+",
            B::Sub => "-",
            B::Mul => "*",
            B::Div => "/",
        };
        let observed = format!("{left} {symbol} {right}");
        Ok((eval::binary(op, left, right)?, observed))
    } else {
        let value = evaluator.evaluate(expr, env)?;
        let observed = value.to_string();
        Ok((value, observed))
    }
}
