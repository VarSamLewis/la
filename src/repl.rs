//! Interactive La REPL input loop.

use rustyline::error::ReadlineError;
use rustyline::{DefaultEditor, Result as ReadlineResult};

/// Run the initial one-line REPL. Multiline framing and evaluation are added in
/// later stages; for now each entered line is checked as an independent source.
pub fn run() -> ReadlineResult<()> {
    let mut editor = DefaultEditor::new()?;
    println!("La REPL — enter :help for help, :quit to exit");

    loop {
        match editor.readline("la> ") {
            Ok(line) => {
                let line = line.trim();
                if line.is_empty() {
                    continue;
                }
                if line == ":quit" || line == ":q" {
                    break;
                }
                if line == ":help" {
                    println!("Enter a La expression. Use :quit to exit.");
                    continue;
                }

                editor.add_history_entry(line)?;
                match crate::check::check_source(line, |_| {}) {
                    Ok(_) => println!("valid La (query execution will be enabled in a later REPL stage)"),
                    Err(err) => eprintln!("error: {err}"),
                }
            }
            Err(ReadlineError::Interrupted) => println!("^C"),
            Err(ReadlineError::Eof) => break,
            Err(err) => return Err(err),
        }
    }
    Ok(())
}
