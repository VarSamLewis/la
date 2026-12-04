// CLI entry point for the v0 La compiler.
//
// Supported commands:
//   la parse <file.la>              Parse a file and print its AST
//   la compile <file.la>            Compile a file to DuckDB SQL and print it
//   la run <file.la> [db.duckdb]    Compile and execute against DuckDB (default: :memory:)

use std::env;
use std::fs;
use std::process;

fn main() {
    // Collect command-line arguments, skipping argv[0] (the program name).
    let args: Vec<String> = env::args().skip(1).collect();

    // Parse CLI arguments into command, file path, and optional DB path.
    let (command, path, db_path) = match args.as_slice() {
        [cmd, path] if cmd.as_str() == "run" => (cmd.as_str(), path.as_str(), ":memory:"),
        [cmd, path, db] if cmd.as_str() == "run" => (cmd.as_str(), path.as_str(), db.as_str()),
        [cmd, path] => (cmd.as_str(), path.as_str(), ":memory:"),
        [path] if path.ends_with(".la") => ("parse", path.as_str(), ":memory:"),
        _ => {
            eprintln!("usage:");
            eprintln!("  la parse <file.la>");
            eprintln!("  la compile <file.la>");
            eprintln!("  la run <file.la> [db.duckdb]");
            process::exit(2);
        }
    };

    // Read the full source file into a UTF-8 string.
    let source = match fs::read_to_string(path) {
        Ok(source) => source,
        Err(err) => {
            eprintln!("error reading {path}: {err}");
            process::exit(1);
        }
    };

    // Parse source into AST.
    let ast = match la::parse_file(&source) {
        Ok(ast) => ast,
        Err(err) => {
            eprintln!("parse error: {err}");
            process::exit(1);
        }
    };

    match command {
        "parse" => {
            // Pretty-print the AST for debugging/inspection.
            println!("{ast:#?}");
        }
        "compile" => {
            // Lower AST to typed IR, then emit DuckDB SQL.
            let plan = match la::lower::lower_file(&ast) {
                Ok(plan) => plan,
                Err(err) => {
                    eprintln!("lowering error: {err}");
                    process::exit(1);
                }
            };
            let sql = match la::sql::emit_sql(&plan) {
                Ok(sql) => sql,
                Err(err) => {
                    eprintln!("sql generation error: {err}");
                    process::exit(1);
                }
            };
            println!("{sql}");
        }
        "run" => {
            // Compile and execute the generated SQL against DuckDB.
            let plan = match la::lower::lower_file(&ast) {
                Ok(plan) => plan,
                Err(err) => {
                    eprintln!("lowering error: {err}");
                    process::exit(1);
                }
            };
            let sql = match la::sql::emit_sql(&plan) {
                Ok(sql) => sql,
                Err(err) => {
                    eprintln!("sql generation error: {err}");
                    process::exit(1);
                }
            };
            match la::exec::run_duckdb(db_path, &sql) {
                Ok(output) => print!("{output}"),
                Err(err) => {
                    eprintln!("{err}");
                    process::exit(1);
                }
            }
        }
        other => {
            eprintln!("unknown command: {other}");
            eprintln!("usage: la parse <file.la> | la compile <file.la> | la run <file.la> [db]");
            process::exit(2);
        }
    }
}
