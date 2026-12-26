// CLI entry point for the v0 La compiler.
//
// Supported commands:
//   la parse [--show] <file.la>             Validate a La file; print AST with --show
//   la fmt [--check] <file.la>              Format source or check style without writing
//   la compile [duckdb|sqlite] <file.la> <db> Check, catalog-check, and emit SQL
//   la run [duckdb|sqlite] <file.la> [db]     Compile and execute (default: :memory:)
//   la repl [duckdb|sqlite] [db]             Start an interactive query session
//   la test <path>                          Run scalar examples in a file or directory

use std::env;
use std::fs;
use std::path::Path;
use std::process;

use la::backend::{Backend, BackendKind};
use la::check::{CheckEvent, StepStatus};
use log::{Level, LevelFilter, Metadata, Record};

struct CliLogger;

static LOGGER: CliLogger = CliLogger;

impl log::Log for CliLogger {
    fn enabled(&self, metadata: &Metadata<'_>) -> bool {
        metadata.level() <= Level::Debug
    }

    fn log(&self, record: &Record<'_>) {
        if self.enabled(record.metadata()) {
            eprintln!("[{}] {}", record.level(), record.args());
        }
    }

    fn flush(&self) {}
}

fn main() {
    // Collect command-line arguments, skipping argv[0] (the program name).
    let args: Vec<String> = env::args().skip(1).collect();

    // Handle informational flags before requiring a command or source file.
    // These flags intentionally work on their own, like conventional CLI tools.
    let informational_args = args
        .iter()
        .filter(|arg| arg.as_str() != "--verbose")
        .collect::<Vec<_>>();
    if informational_args.len() == 1 {
        match informational_args[0].as_str() {
            "--help" | "-h" => {
                print_usage();
                return;
            }
            "--version" | "-V" => {
                println!("la v{}", env!("CARGO_PKG_VERSION"));
                return;
            }
            _ => {}
        }
    }

    if let Some((_, usage)) = COMMAND_USAGE.iter().find(|(command, _)| {
        informational_args
            .first()
            .is_some_and(|arg| arg.as_str() == *command)
    }) && informational_args
        .iter()
        .skip(1)
        .any(|arg| matches!(arg.as_str(), "--help" | "-h"))
    {
        print_command_help(informational_args[0], usage);
        return;
    }

    let parsed = match parse_args(&args) {
        Ok(p) => p,
        Err(msg) => {
            eprintln!("{msg}");
            eprintln!();
            print_usage_to_stderr();
            process::exit(2);
        }
    };

    init_logging(parsed.verbose);
    log::debug!(
        "command={} backend={} source={} database={:?} native_adts={}",
        parsed.command,
        parsed.backend.name(),
        parsed.path,
        parsed.db,
        parsed.native_adts
    );

    if parsed.command == "repl" {
        if let Err(err) = la::repl::run_backend(
            parsed.backend,
            parsed.db.as_deref().unwrap_or(":memory:"),
            parsed.native_adts,
        ) {
            eprintln!("error: {err}");
            process::exit(1);
        }
        return;
    }

    if parsed.command == "test" {
        println!("Testing {}", parsed.path);
        match la::testing::run_path(Path::new(&parsed.path)) {
            Ok(report) => {
                print!("{}", report.render());
                if !report.is_success() {
                    process::exit(1);
                }
            }
            Err(error) => {
                eprintln!("{}: {error}", parsed.path);
                process::exit(1);
            }
        }
        return;
    }

    // Read the full source file into a UTF-8 string.
    let source = match fs::read_to_string(&parsed.path) {
        Ok(source) => source,
        Err(err) => {
            eprintln!("error reading {}: {err}", parsed.path);
            process::exit(1);
        }
    };

    match parsed.command.as_str() {
        "fmt" => {
            let result = if parsed.check_format {
                la::fmt::check_format(&source)
            } else {
                la::fmt::format_source(&source).and_then(|formatted| {
                    if formatted != source {
                        fs::write(&parsed.path, formatted).map_err(|error| error.to_string())?;
                    }
                    Ok(())
                })
            };
            if let Err(error) = result {
                eprintln!("{}: {error}", parsed.path);
                process::exit(1);
            }
        }
        "parse" => cmd_parse(&parsed.path, &source, parsed.show_ast),
        "compile" => cmd_compile(
            &parsed.path,
            &source,
            parsed.db.as_deref().expect("compile requires db"),
            parsed.native_adts,
            parsed.backend,
        ),
        "run" => cmd_run(
            &parsed.path,
            &source,
            parsed.db.as_deref().unwrap_or(":memory:"),
            parsed.native_adts,
            parsed.backend,
            &parsed.parameters,
        ),
        other => {
            eprintln!("unknown command: {other}");
            process::exit(2);
        }
    }
}

fn init_logging(verbose: bool) {
    log::set_logger(&LOGGER).expect("CLI logger is initialized once");
    log::set_max_level(if verbose {
        LevelFilter::Debug
    } else {
        LevelFilter::Off
    });
}

/// Print command usage and available informational flags.
const COMMAND_USAGE: &[(&str, &str)] = &[
    ("parse", "la [--verbose] parse [--show] <file.la>"),
    ("fmt", "la [--verbose] fmt [--check] <file.la>"),
    ("test", "la [--verbose] test <path>"),
    (
        "compile",
        "la [--verbose] compile [duckdb|sqlite] [--native-adts] <file.la> (--db <database> | <database>)",
    ),
    (
        "run",
        "la [--verbose] run [duckdb|sqlite] [--native-adts] [--param name=value] <file.la> [--db <database> | <database>]",
    ),
    (
        "repl",
        "la [--verbose] repl [duckdb|sqlite] [--native-adts] [--db <database> | <database>]",
    ),
];

fn print_usage() {
    println!(
        "La v{} — functional query language",
        env!("CARGO_PKG_VERSION")
    );
    println!();
    println!("usage:");
    for (_, usage) in COMMAND_USAGE {
        println!("  {usage}");
    }
    println!();
    println!("options:");
    println!("  -h, --help       Print this help message");
    println!("  -V, --version    Print the La version");
    println!("      --native-adts Use native DuckDB STRUCT columns (requires matching catalog)");
    println!("      --verbose    Enable debug-level diagnostic logs");
    println!("      --show       Print the AST (parse only)");
    println!("      --check      Check formatting without writing (fmt only)");
    println!("      --param name=value  Bind a declared parameter (run only; repeatable)");
    println!("      --db <path>  Database; positional paths are also accepted");
    println!("                  Required by compile; run/repl default to empty :memory:");
    println!("\nbackends: duckdb (default), sqlite; put the backend before positional paths");
    println!("\nUse `la <command> --help` for command-specific options and arguments.");
}

fn print_command_help(command: &str, usage: &str) {
    let description = match command {
        "parse" => {
            "Parse source, resolve names, and check types without a database. Tests are checked but not executed."
        }
        "fmt" => "Format source in place. No database or successful semantic checking is required.",
        "test" => {
            "Run all scalar example tests in a file or recursively discover .la files in a directory. No database is used."
        }
        "compile" => {
            "Check source, database catalog, and backend contracts, then emit SQL without executing queries or assertions."
        }
        "run" => {
            "Compile and execute queries and their assertions against the selected backend. Test blocks are not executed."
        }
        "repl" => {
            "Start an interactive query session with persistent declarations and one shared backend connection."
        }
        _ => unreachable!("help is only requested for known commands"),
    };
    println!("usage: {usage}\n\n{description}\n\noptions:");
    println!("  -h, --help        Print this help message");
    println!("      --verbose     Enable debug-level diagnostic logs");
    match command {
        "parse" => println!("      --show        Print the parsed AST"),
        "fmt" => println!(
            "      --check       Check formatting without writing; exit 1 if changes are needed"
        ),
        "compile" | "run" | "repl" => {
            println!(
                "      --native-adts Use native DuckDB STRUCT storage (requires a matching catalog)"
            );
            if command == "compile" {
                println!(
                    "      --db <path>   Database (required; a positional database path is also accepted)"
                );
            } else {
                println!(
                    "      --db <path>   Database (default: :memory:; a positional path is also accepted)"
                );
            }
            if command == "run" {
                println!("      --param name=value  Bind a declared parameter (repeatable)");
            }
        }
        "test" => {}
        _ => unreachable!("known command"),
    }
    if matches!(command, "compile" | "run" | "repl") {
        println!("\nbackends: duckdb (default), sqlite");
        println!("Put the backend before positional paths; filenames/extensions never select it.");
        println!(
            "--native-adts is DuckDB-only. SQLite currently supports a conservative query subset."
        );
    }
    if command != "repl" {
        println!("\narguments:");
        if command == "test" {
            println!("  <path>           Source file or directory, e.g. `la test .`");
            println!("\nDiscovery skips hidden entries, target, node_modules, and symlinks.");
            println!("No tests found or any failed test or file error exits 1.");
        } else {
            println!("  <file.la>        La source file");
        }
    }
}

/// Print command usage to stderr for argument errors.
fn print_usage_to_stderr() {
    eprintln!("usage:");
    for (_, usage) in COMMAND_USAGE {
        eprintln!("  {usage}");
    }
}

/// Parsed CLI arguments.
struct Args {
    backend: BackendKind,
    parameters: Vec<(String, String)>,
    command: String,
    path: String,
    show_ast: bool,
    check_format: bool,
    db: Option<String>,
    native_adts: bool,
    verbose: bool,
}

/// Parse CLI arguments into a structured form.
fn parse_args(args: &[String]) -> Result<Args, String> {
    let verbose = args.iter().any(|arg| arg == "--verbose");
    let args = args
        .iter()
        .filter(|arg| arg.as_str() != "--verbose")
        .cloned()
        .collect::<Vec<_>>();
    if args.is_empty() {
        return Err("missing command".to_string());
    }

    // Shorthand: `la file.la` behaves like `la parse file.la`.
    if args.len() == 1 && args[0].ends_with(".la") {
        return Ok(Args {
            backend: BackendKind::default(),
            parameters: Vec::new(),
            command: "parse".to_string(),
            path: args[0].clone(),
            show_ast: false,
            check_format: false,
            db: None,
            native_adts: false,
            verbose,
        });
    }

    let command = args[0].clone();
    if !matches!(
        command.as_str(),
        "parse" | "compile" | "run" | "repl" | "fmt" | "test"
    ) {
        return Err(format!("unknown command: {command}"));
    }
    let mut show_ast = false;
    let mut check_format = false;
    let mut db = None;
    let mut native_adts = false;
    let mut path: Option<String> = None;
    let mut parameters = Vec::new();
    let mut backend = BackendKind::default();
    let mut first_positional = true;

    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--param" => {
                i += 1;
                let value = args.get(i).ok_or("--param requires name=value")?;
                let (name, value) = la::parameters::assignment(value)?;
                if parameters.iter().any(|(existing, _)| existing == &name) {
                    return Err(format!("duplicate parameter value `{name}`"));
                }
                parameters.push((name, value));
                i += 1;
            }
            "--check" => {
                check_format = true;
                i += 1;
            }
            "--show" => {
                show_ast = true;
                i += 1;
            }
            "--native-adts" => {
                native_adts = true;
                i += 1;
            }
            "--db" => {
                if db.is_some() {
                    return Err(
                        "database specified more than once; use either --db or a positional path"
                            .into(),
                    );
                }
                i += 1;
                let Some(val) = args.get(i) else {
                    return Err("--db requires a database path".to_string());
                };
                if val.starts_with('-') {
                    return Err("--db requires a database path, not another flag".into());
                }
                db = Some(val.clone());
                i += 1;
            }
            arg if arg.starts_with('-') => {
                return Err(format!("unknown flag: {arg}"));
            }
            arg => {
                if first_positional && matches!(command.as_str(), "compile" | "run" | "repl") {
                    first_positional = false;
                    match arg {
                        "duckdb" | "sqlite" => {
                            backend = arg.parse()?;
                            i += 1;
                            continue;
                        }
                        "postgres" | "postgresql" | "snowflake" | "mysql" | "sqlserver"
                        | "bigquery" => {
                            return Err(format!(
                                "unsupported backend `{arg}`; supported backends: duckdb, sqlite"
                            ));
                        }
                        _ => {}
                    }
                }
                if command == "repl" {
                    if db.is_some() {
                        return Err("database specified more than once; use either --db or a positional path".into());
                    }
                    db = Some(arg.to_string());
                } else if path.is_none() {
                    path = Some(arg.to_string());
                } else if (command == "run" || command == "compile") && db.is_none() {
                    // Back-compat/ergonomics: `la run/compile file.la db.duckdb`
                    db = Some(arg.to_string());
                } else {
                    return Err(format!("unexpected argument: {arg}"));
                }
                i += 1;
            }
        }
    }

    let path = match path {
        Some(path) => path,
        None if command == "repl" => String::new(),
        None if command == "test" => {
            return Err("missing <path> argument (file or directory)".into());
        }
        None => return Err("missing <file.la> argument".to_string()),
    };

    // Validate flag/command combinations.
    if native_adts && backend != BackendKind::DuckDb {
        return Err("--native-adts is only supported by DuckDB".into());
    }
    if !parameters.is_empty() && command != "run" {
        return Err("--param is only supported by `la run`".into());
    }
    if check_format && command != "fmt" {
        return Err("--check is only supported by `la fmt`".into());
    }
    if show_ast && command != "parse" {
        return Err("--show is only supported by `la parse`".to_string());
    }
    if native_adts && command != "compile" && command != "run" && command != "repl" {
        return Err(
            "--native-adts is only supported by `la compile`, `la run`, and `la repl`".to_string(),
        );
    }
    if db.is_some() && matches!(command.as_str(), "parse" | "fmt" | "test") {
        return Err(format!(
            "--db is not supported by `la {command}` (backend-independent)"
        ));
    }
    if command == "compile" && db.is_none() {
        return Err(
            "`la compile` requires a database for catalog checks: use --db <database> or `la compile [duckdb|sqlite] <file.la> <database>`"
                .to_string(),
        );
    }

    Ok(Args {
        backend,
        parameters,
        command,
        path,
        show_ast,
        check_format,
        db,
        native_adts,
        verbose,
    })
}

/// Handle `la parse`.
fn cmd_parse(path: &str, source: &str, show_ast: bool) {
    println!("Parsing {path}");
    let result = la::check::check_source(source, print_check_event);

    match result {
        Ok(result) => {
            if show_ast {
                println!();
                println!("== AST ==");
                println!("{:#?}", result.ast);
            }
            println!();
            println!("{path}: valid La");
        }
        Err(err) => {
            eprintln!();
            eprintln!("{path}: invalid La");
            eprintln!("error: {err}");
            process::exit(1);
        }
    }
}

/// Shared checking and SQL emission for `compile` and `run`.
fn compile_source(
    path: &str,
    source: &str,
    backend: &dyn Backend,
    command: &str,
) -> (
    Vec<la::parameters::CompiledQuery>,
    Vec<la::parameters::Parameter>,
) {
    // Run backend-independent parse checks (1-4).
    let result = match la::check::check_source(source, print_check_event) {
        Ok(result) => result,
        Err(err) => {
            eprintln!();
            eprintln!("{path}: {command} failed");
            eprintln!("error: {err}");
            process::exit(1);
        }
    };
    let plans = result
        .plans
        .iter()
        .map(|plan| backend.optimize_plan(plan))
        .collect::<Result<Vec<_>, _>>()
        .unwrap_or_else(|err| {
            eprintln!("\n{path}: {command} failed\nerror: [physical optimization] {err}");
            process::exit(1);
        });
    log::debug!("physical optimization produced {} plan(s)", plans.len());

    // Stage 5: catalog check against the target database.
    print_check_event(CheckEvent {
        step: "catalog",
        label: "Catalog checks",
        status: StepStatus::Running,
    });
    match backend.check_catalog(&plans) {
        Ok(()) => {
            print_check_event(CheckEvent {
                step: "catalog",
                label: "Catalog checks",
                status: StepStatus::Ok,
            });
        }
        Err(err) => {
            print_check_event(CheckEvent {
                step: "catalog",
                label: "Catalog checks",
                status: StepStatus::Failed(err.clone()),
            });
            eprintln!();
            eprintln!("{path}: {command} failed");
            eprintln!("error: [catalog] {err}");
            process::exit(1);
        }
    }

    check_backend_contracts(path, backend, &plans, command);

    // SQL emission follows catalog and backend-contract checks.
    print_check_event(CheckEvent {
        step: "sql",
        label: "SQL emission",
        status: StepStatus::Running,
    });
    let mut sqls = Vec::new();
    for (idx, plan) in plans.iter().enumerate() {
        match backend.compile_query(plan) {
            Ok(query) => {
                log::debug!("emitted SQL for query {}:\n{}", idx + 1, query.sql);
                sqls.push(query);
            }
            Err(err) => {
                let msg = if plans.len() > 1 {
                    format!("query {}: {err}", idx + 1)
                } else {
                    err.clone()
                };
                print_check_event(CheckEvent {
                    step: "sql",
                    label: "SQL emission",
                    status: StepStatus::Failed(msg.clone()),
                });
                eprintln!();
                eprintln!("{path}: {command} failed");
                eprintln!("error: [sql] {msg}");
                process::exit(1);
            }
        }
    }
    print_check_event(CheckEvent {
        step: "sql",
        label: "SQL emission",
        status: StepStatus::Ok,
    });

    (sqls, result.parameters)
}

/// Handle `la compile`.
fn cmd_compile(path: &str, source: &str, db_path: &str, native_adts: bool, kind: BackendKind) {
    println!("Compiling {path}");
    let backend = open_backend(kind, db_path, native_adts);
    let (queries, _) = compile_source(path, source, backend.as_ref(), "compile");
    let sqls = queries.iter().map(|q| q.sql.clone()).collect::<Vec<_>>();

    let sql_artifact = match write_sql_artifact(path, &sqls) {
        Ok(path) => path,
        Err(err) => artifact_failure(path, "compile", err),
    };
    write_parameter_artifact(path, &queries)
        .unwrap_or_else(|err| artifact_failure(path, "compile", err));

    println!();
    println!("== SQL ==");
    for (idx, sql) in sqls.iter().enumerate() {
        if sqls.len() > 1 {
            println!("-- query {}", idx + 1);
        }
        println!("{sql}");
        if idx + 1 < sqls.len() {
            println!();
        }
    }
    println!();
    println!("SQL written to {}", sql_artifact.display());
}

fn check_backend_contracts(
    path: &str,
    backend: &dyn Backend,
    plans: &[la::ir::Relation],
    command: &str,
) {
    print_check_event(CheckEvent {
        step: "contracts",
        label: "Backend contracts",
        status: StepStatus::Running,
    });
    if let Err(err) = backend.check_contracts(plans) {
        print_check_event(CheckEvent {
            step: "contracts",
            label: "Backend contracts",
            status: StepStatus::Failed(err.clone()),
        });
        eprintln!("\n{path}: {command} failed\n[backend contracts] {err}");
        process::exit(1);
    }
    print_check_event(CheckEvent {
        step: "contracts",
        label: "Backend contracts",
        status: StepStatus::Ok,
    });
}

/// Handle `la run`.
fn cmd_run(
    path: &str,
    source: &str,
    db_path: &str,
    native_adts: bool,
    kind: BackendKind,
    supplied: &[(String, String)],
) {
    println!("Running {path}");
    let backend = open_backend(kind, db_path, native_adts);
    let (queries, parameters) = compile_source(path, source, backend.as_ref(), "run");
    let bindings =
        la::parameters::Bindings::parse(&parameters, &queries, supplied).unwrap_or_else(|err| {
            eprintln!("{path}: run failed\nerror: [parameters] {err}");
            process::exit(1);
        });
    let sqls = queries.iter().map(|q| q.sql.clone()).collect::<Vec<_>>();
    write_parameter_artifact(path, &queries)
        .unwrap_or_else(|err| artifact_failure(path, "run", err));

    match write_sql_artifact(path, &sqls) {
        Ok(_) => {}
        Err(err) => artifact_failure(path, "run", err),
    }

    // Execution.
    print_check_event(CheckEvent {
        step: "exec",
        label: "Execution",
        status: StepStatus::Running,
    });
    let mut outputs = Vec::new();
    for (idx, query) in queries.iter().enumerate() {
        match backend.run_query(query, &bindings) {
            Ok(output) => {
                log::debug!("executed query {} successfully", idx + 1);
                outputs.push(output);
            }
            Err(err) => {
                let msg = if sqls.len() > 1 {
                    format!("query {}: {err}", idx + 1)
                } else {
                    err.clone()
                };
                eprintln!("[FAIL] Execution");
                eprintln!("{path}: error: [exec] {msg}");
                process::exit(1);
            }
        }
    }
    print_check_event(CheckEvent {
        step: "exec",
        label: "Execution",
        status: StepStatus::Ok,
    });

    println!();
    println!("== Result ==");
    for (idx, output) in outputs.iter().enumerate() {
        if outputs.len() > 1 {
            println!("-- query {}", idx + 1);
        }
        print!("{output}");
        if idx + 1 < outputs.len() && !output.ends_with('\n') {
            println!();
        }
        if idx + 1 < outputs.len() {
            println!();
        }
    }
}

fn open_backend(kind: BackendKind, path: &str, native_adts: bool) -> Box<dyn Backend> {
    kind.open(path, native_adts).unwrap_or_else(|error| {
        eprintln!("error: [backend] {error}");
        process::exit(1);
    })
}

/// Write generated SQL to the standard build artifact directory.
fn write_sql_artifact(source_path: &str, sqls: &[String]) -> Result<std::path::PathBuf, String> {
    write_artifact(source_path, "sql", &sqls.join("\n\n"))
}

fn write_parameter_artifact(
    source_path: &str,
    queries: &[la::parameters::CompiledQuery],
) -> Result<(), String> {
    let mut manifest = String::from("query\tplaceholder\tname\ttype\n");
    for (index, query) in queries.iter().enumerate() {
        for line in query.manifest().lines() {
            manifest.push_str(&format!("{}\t{line}\n", index + 1));
        }
    }
    write_artifact(source_path, "params.tsv", &manifest).map(|_| ())
}

/// Create `target/` when necessary and write a file named from the La source.
fn write_artifact(
    source_path: &str,
    extension: &str,
    contents: &str,
) -> Result<std::path::PathBuf, String> {
    let stem = Path::new(source_path)
        .file_stem()
        .and_then(|stem| stem.to_str())
        .filter(|stem| !stem.is_empty())
        .ok_or_else(|| format!("cannot derive artifact name from `{source_path}`"))?;
    let directory = Path::new("target");
    fs::create_dir_all(directory)
        .map_err(|err| format!("could not create `{}`: {err}", directory.display()))?;
    let artifact = directory.join(format!("{stem}.{extension}"));
    fs::write(&artifact, contents)
        .map_err(|err| format!("could not write `{}`: {err}", artifact.display()))?;
    Ok(artifact)
}

/// Report an artifact error consistently with the command error format.
fn artifact_failure(path: &str, command: &str, err: String) -> ! {
    eprintln!();
    eprintln!("{path}: {command} failed");
    eprintln!("error: [artifact] {err}");
    process::exit(1);
}

/// Print a check step event as a human-readable progress line.
///
/// Running steps are printed to show progress; final statuses make failures
/// obvious in CI logs.
fn print_check_event(event: CheckEvent) {
    match event.status {
        StepStatus::Running => {
            println!("[..] {}", event.label);
        }
        StepStatus::Ok => {
            println!("[ok] {}", event.label);
        }
        StepStatus::Failed(err) => {
            eprintln!("[FAIL] {}", event.label);
            // Indent error details for readability.
            for line in err.lines() {
                eprintln!("      {line}");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn positional_backend_precedes_paths_and_defaults_to_duckdb() {
        for command in ["run", "compile"] {
            for kind in ["duckdb", "sqlite"] {
                let args = parse_args(&[
                    command.into(),
                    kind.into(),
                    "query.la".into(),
                    "data.db".into(),
                ])
                .unwrap();
                assert_eq!(args.backend.name(), kind);
                assert_eq!(args.path, "query.la");
                assert_eq!(args.db.as_deref(), Some("data.db"));
                let named = parse_args(&[
                    command.into(),
                    "--db".into(),
                    "data.db".into(),
                    kind.into(),
                    "query.la".into(),
                ])
                .unwrap();
                assert_eq!(named.backend, args.backend);
            }
        }
        let legacy = parse_args(&["run".into(), "query.la".into(), "data.sqlite".into()]).unwrap();
        assert_eq!(legacy.backend, BackendKind::DuckDb);
        let repl = parse_args(&["repl".into(), "sqlite".into(), "data.duckdb".into()]).unwrap();
        assert_eq!(repl.backend, BackendKind::Sqlite);
        assert!(repl.path.is_empty());
        assert_eq!(repl.db.as_deref(), Some("data.duckdb"));
        for args in [
            vec!["run", "sqlite"],
            vec!["compile", "sqlite", "query.la"],
            vec!["run", "sqlite", "--native-adts", "query.la"],
            vec!["repl", "postgres"],
            vec!["repl", "sqlite", "data", "--db", "other"],
        ] {
            let args = args.iter().map(|arg| arg.to_string()).collect::<Vec<_>>();
            assert!(parse_args(&args).is_err(), "{args:?}");
        }
        // The selector is not consumed by backend-independent commands.
        let parsed = parse_args(&["parse".into(), "sqlite".into()]).unwrap();
        assert_eq!(parsed.path, "sqlite");
    }

    #[test]
    fn informational_flags_do_not_require_a_file() {
        assert!(parse_args(&["--version".into()]).is_err());
        // main handles these first; keeping parser command-only avoids mixing
        // informational flags with compilation arguments.
        assert_eq!(env!("CARGO_PKG_VERSION"), "0.0.1");
    }

    #[test]
    fn parses_documented_commands() {
        let args = parse_args(&["parse".into(), "--show".into(), "test.la".into()]).unwrap();
        assert_eq!(args.command, "parse");
        assert!(args.show_ast);

        let native = parse_args(&[
            "run".into(),
            "--native-adts".into(),
            "test.la".into(),
            "test.duckdb".into(),
        ])
        .unwrap();
        assert!(native.native_adts);
        assert!(parse_args(&["parse".into(), "--native-adts".into(), "test.la".into()]).is_err());

        let verbose = parse_args(&[
            "--verbose".into(),
            "run".into(),
            "test.la".into(),
            "test.duckdb".into(),
        ])
        .unwrap();
        assert!(verbose.verbose);

        let verbose_after_command =
            parse_args(&["parse".into(), "--verbose".into(), "test.la".into()]).unwrap();
        assert!(verbose_after_command.verbose);
    }

    #[test]
    fn repl_does_not_require_a_source_file() {
        let args = parse_args(&["repl".into()]).unwrap();
        assert_eq!(args.command, "repl");
        assert!(args.path.is_empty());
        assert!(args.db.is_none());
        let args = parse_args(&[
            "repl".into(),
            "--db".into(),
            "test.duckdb".into(),
            "--native-adts".into(),
            "--verbose".into(),
        ])
        .unwrap();
        assert_eq!(args.db.as_deref(), Some("test.duckdb"));
        assert!(args.native_adts);
        assert!(args.verbose);
        assert!(parse_args(&["repl".into(), "--show".into()]).is_err());
        assert_eq!(
            parse_args(&["repl".into(), "test.duckdb".into()])
                .unwrap()
                .db
                .as_deref(),
            Some("test.duckdb")
        );
        assert!(parse_args(&["repl".into(), "--db".into()]).is_err());
    }
}
