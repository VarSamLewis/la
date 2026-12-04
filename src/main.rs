// Simple CLI entry point for the v0 La parser.
//
// Usage:
//   cargo run -- examples/v0.la
//
// For now it only parses the input file and prints the AST. Later this will
// grow into commands like `la check`, `la compile`, and `la run`.

use std::env;
use std::fs;
use std::process;

fn main() {
    // Collect command-line arguments, skipping argv[0] (the program name).
    let mut args = env::args().skip(1);

    // Expect exactly one argument: the path to a .la source file.
    let Some(path) = args.next() else {
        eprintln!("usage: la <file.la>");
        // Exit code 2 indicates incorrect CLI usage.
        process::exit(2);
    };

    // Read the full source file into a UTF-8 string.
    let source = match fs::read_to_string(&path) {
        Ok(source) => source,
        Err(err) => {
            // Report file I/O errors and exit with failure.
            eprintln!("error reading {path}: {err}");
            process::exit(1);
        }
    };

    // Parse the source into an AST and print it for debugging/inspection.
    match la::parse_file(&source) {
        Ok(file) => {
            // Pretty-print the AST using Rust's Debug formatting.
            println!("{file:#?}");
        }
        Err(err) => {
            // Report parse errors. Error reporting is intentionally simple for v0.
            eprintln!("parse error: {err}");
            process::exit(1);
        }
    }
}
