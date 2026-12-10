//! Interactive La REPL input loop.

use rustyline::error::ReadlineError;
use rustyline::{DefaultEditor, Result as ReadlineResult};

/// Run the REPL, collecting lines until a semicolon terminates a submission.
pub fn run(database: &str) -> ReadlineResult<()> {
    let mut editor = DefaultEditor::new()?;
    println!("La REPL — enter :help for help, :quit to exit");
    let mut pending = String::new();

    loop {
        let prompt = if pending.is_empty() { "la> " } else { "...> " };
        match editor.readline(prompt) {
            Ok(line) => {
                let line = line.trim();
                if pending.is_empty() && (line == ":quit" || line == ":q") {
                    break;
                }
                if pending.is_empty() && line == ":help" {
                    println!("Enter a La submission ending in ';'. Lines before the terminator continue the input. Use :quit to exit.");
                    continue;
                }
                if line.is_empty() && pending.is_empty() {
                    continue;
                }

                if !pending.is_empty() {
                    pending.push('\n');
                }
                pending.push_str(line);
                if !line.ends_with(';') {
                    continue;
                }

                // The trailing semicolon frames a REPL submission; it is not
                // currently part of the La source grammar.
                let source = pending.trim_end().trim_end_matches(';').trim().to_string();
                pending.clear();
                if source.is_empty() {
                    continue;
                }

                editor.add_history_entry(&source)?;
                match crate::check::check_source(&source, |_| {}) {
                    Ok(_) => match evaluate(&source, database) {
                        Ok(results) => {
                            for result in results {
                                println!("{result}");
                            }
                        }
                        Err(err) => eprintln!("error: {err}"),
                    },
                    Err(err) => eprintln!("error: {err}"),
                }
            }
            Err(ReadlineError::Interrupted) => {
                pending.clear();
                println!("^C");
            }
            Err(ReadlineError::Eof) => {
                if !pending.trim().is_empty() {
                    eprintln!("error: incomplete submission; expected a line ending in `;`");
                }
                break;
            }
            Err(err) => return Err(err),
        }
    }
    Ok(())
}

fn evaluate(source: &str, database: &str) -> Result<Vec<String>, String> {
    let checked = crate::check::check_source(source, |_| {})?;
    let plans = crate::backend::duckdb::optimize_adt_plans(database, &checked.plans)?;
    crate::backend::duckdb::check_catalog(database, &plans)?;
    let sql = plans
        .iter()
        .map(crate::sql::emit_sql)
        .collect::<Result<Vec<_>, _>>()?;
    sql.iter()
        .map(|query| crate::backend::duckdb::run(database, query))
        .collect()
}
