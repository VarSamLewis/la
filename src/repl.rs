//! Interactive La REPL input loop.

use crate::backend::Backend;
use rustyline::DefaultEditor;
use rustyline::error::ReadlineError;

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
                    println!(
                        "Enter a La submission ending in ';'. Lines before the terminator continue input."
                    );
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

                let Some(source) = finish_submission_line(&mut pending, line) else {
                    continue;
                };
                if source.is_empty() {
                    continue;
                }

                editor
                    .add_history_entry(&source)
                    .map_err(|err| err.to_string())?;
                match evaluate(&source, &backend) {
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

fn finish_submission_line(pending: &mut String, line: &str) -> Option<String> {
    if !pending.is_empty() {
        pending.push('\n');
    }
    pending.push_str(line.trim());
    if !line.trim_end().ends_with(';') {
        return None;
    }

    // The trailing semicolon frames a REPL submission; it is not currently
    // part of the La source grammar.
    let source = pending.trim_end().trim_end_matches(';').trim().to_string();
    pending.clear();
    Some(source)
}

fn evaluate(
    source: &str,
    backend: &crate::backend::duckdb::DuckDbBackend,
) -> Result<(Vec<String>, Vec<String>), String> {
    let normalized_source = format!("{}\n", source.trim_end());
    let checked = crate::check::check_source(&normalized_source, |_| {})?;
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

#[cfg(test)]
mod tests {
    use super::{evaluate, finish_submission_line};
    use crate::backend::Backend;

    #[test]
    fn semicolon_completes_single_line_submission_and_is_removed() {
        let mut pending = String::new();
        assert_eq!(
            finish_submission_line(&mut pending, "table<Row>(\"ROWS\");"),
            Some("table<Row>(\"ROWS\")".to_string())
        );
        assert!(pending.is_empty());
    }

    #[test]
    fn multiline_input_waits_for_trailing_semicolon() {
        let mut pending = String::new();
        assert_eq!(
            finish_submission_line(&mut pending, "table<Row>(\"ROWS\")"),
            None
        );
        assert_eq!(
            finish_submission_line(&mut pending, "|> limit(2);"),
            Some("table<Row>(\"ROWS\")\n|> limit(2)".to_string())
        );
        assert!(pending.is_empty());
    }

    #[test]
    fn a_semicolon_inside_an_incomplete_line_does_not_submit() {
        let mut pending = String::new();
        assert_eq!(
            finish_submission_line(&mut pending, "let note = \";\""),
            None
        );
        assert_eq!(pending, "let note = \";\"");
    }

    #[test]
    fn evaluation_reuses_database_state_but_accepts_standalone_declarations() {
        let backend = crate::backend::duckdb::DuckDbBackend::open(":memory:").unwrap();
        backend
            .run("CREATE TABLE repl_rows (value INTEGER); INSERT INTO repl_rows VALUES (7);")
            .unwrap();

        let (_, first) = evaluate(
            "type First = { value: Int }\ntable<First>(\"repl_rows\") |> select { value = .value }",
            &backend,
        )
        .unwrap();
        let (_, second) = evaluate(
            "type Second = { value: Int }\ntable<Second>(\"repl_rows\") |> select { value = .value }",
            &backend,
        )
        .unwrap();

        assert!(first[0].contains('7'));
        assert!(second[0].contains('7'));
    }
}
