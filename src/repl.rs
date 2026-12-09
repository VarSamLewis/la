//! Interactive La REPL input loop.

use rustyline::error::ReadlineError;
use rustyline::DefaultEditor;
use crate::backend::Backend;

/// Run the REPL, collecting lines until a semicolon terminates a submission.
pub fn run(database: &str) -> Result<(), String> {
    let mut editor = DefaultEditor::new().map_err(|err| err.to_string())?;
    let backend = crate::backend::duckdb::DuckDbBackend::open(database)?;
    println!("La REPL — enter :help for help, :quit to exit");
    println!("Connected to DuckDB database: {database}");
    let mut pending = String::new();
    let mut last_sql = Vec::new();

    loop {
        let prompt = if pending.is_empty() { "la> " } else { "...> " };
        match editor.readline(prompt) {
            Ok(line) => {
                let line = line.trim();
                if pending.is_empty() && (line == ":quit" || line == ":q") {
                    break;
                }
                if pending.is_empty() && line == ":help" {
                    println!("Enter a La submission ending in ';'. Lines before the terminator continue input.");
                    println!("Commands: :sql shows the most recent SQL; :quit exits.");
                    continue;
                }
                if pending.is_empty() && line == ":sql" {
                    if last_sql.is_empty() {
                        println!("No query has been compiled yet.");
                    } else {
                        for (index, sql) in last_sql.iter().enumerate() {
                            if last_sql.len() > 1 {
                                println!("-- query {}", index + 1);
                            }
                            println!("{sql}");
                        }
                    }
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

                editor
                    .add_history_entry(&source)
                    .map_err(|err| err.to_string())?;
                match crate::check::check_source(&source, |_| {}) {
                    Ok(_) => match evaluate(&source, &backend) {
                        Ok((queries, results)) => {
                            last_sql = queries;
                            for (index, result) in results.iter().enumerate() {
                                if results.len() > 1 {
                                    println!("== Result {} ==", index + 1);
                                } else {
                                    println!("== Result ==");
                                }
                                if result.is_empty() {
                                    println!("Statement executed successfully.");
                                } else {
                                    println!("{result}");
                                }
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
            Err(err) => return Err(err.to_string()),
        }
    }
    Ok(())
}

fn evaluate(
    source: &str,
    backend: &crate::backend::duckdb::DuckDbBackend,
) -> Result<(Vec<String>, Vec<String>), String> {
    let checked = crate::check::check_source(source, |_| {})?;
    let plans = backend.optimize_plans(&checked.plans)?;
    backend.check_catalog(&plans)?;
    let sql = plans
        .iter()
        .map(crate::sql::emit_sql)
        .collect::<Result<Vec<_>, _>>()?;
    let results = sql
        .iter()
        .map(|query| backend.run(query))
        .collect::<Result<Vec<_>, _>>()?;
    Ok((sql, results))
}
