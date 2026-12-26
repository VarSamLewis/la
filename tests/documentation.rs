use std::path::{Path, PathBuf};

use la::{check::check_source_quiet, fmt::check_format};

fn document(path: &str) -> String {
    std::fs::read_to_string(path).unwrap()
}

fn blocks(source: &str, language: &str) -> Vec<String> {
    let mut result = Vec::new();
    let mut current = None;
    for line in source.lines() {
        if line == format!("```{language}") {
            current = Some(String::new());
        } else if line == "```" {
            if let Some(block) = current.take() {
                result.push(block);
            }
        } else if let Some(block) = &mut current {
            block.push_str(line);
            block.push('\n');
        }
    }
    result
}

fn markdown_files(path: &Path, output: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(path).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            markdown_files(&path, output);
        } else if path.extension().is_some_and(|ext| ext == "md") {
            output.push(path);
        }
    }
}

#[test]
fn local_documentation_links_have_existing_targets() {
    let mut files = vec![PathBuf::from("README.md")];
    markdown_files(Path::new("docs"), &mut files);
    for path in files {
        if path.ends_with("design-review.md") {
            continue;
        } // User-owned review notes.
        let text = std::fs::read_to_string(&path).unwrap();
        for tail in text.split("](").skip(1) {
            let Some((target, _)) = tail.split_once(')') else {
                continue;
            };
            let (target, anchor) = target
                .split_once('#')
                .map_or((target, None), |(path, anchor)| (path, Some(anchor)));
            if target.contains("://") || target.starts_with("mailto:") {
                continue;
            }
            let resolved = if target.is_empty() {
                path.clone()
            } else {
                path.parent().unwrap().join(target)
            };
            assert!(
                resolved.exists(),
                "{}: missing link target {target}",
                path.display()
            );
            if let Some(anchor) = anchor.filter(|anchor| !anchor.is_empty())
                && resolved.extension().is_some_and(|ext| ext == "md")
            {
                let headings = std::fs::read_to_string(&resolved).unwrap();
                let exists = headings
                    .lines()
                    .filter(|line| line.starts_with('#'))
                    .any(|line| {
                        let heading = line.trim_start_matches('#').trim().to_lowercase();
                        let slug: String = heading
                            .chars()
                            .filter(|ch| ch.is_alphanumeric() || matches!(ch, ' ' | '-' | '_'))
                            .map(|ch| if ch == ' ' { '-' } else { ch })
                            .collect();
                        slug == anchor
                    });
                assert!(
                    exists,
                    "{}: missing heading {target}#{anchor}",
                    path.display()
                );
            }
        }
    }
}

#[test]
fn complete_tutorial_and_guide_queries_are_checked_and_canonically_formatted() {
    let hello = blocks(&document("docs/tutorial/hello-world.md"), "la").join("\n");
    let revenue = blocks(&document("docs/tutorial/joins-and-revenue.md"), "la")
        .pop()
        .unwrap();
    for source in [hello, revenue] {
        check_source_quiet(&source).unwrap();
        check_format(&source).unwrap();
    }
    for path in [
        "docs/how-to/write-reusable-functions.md",
        "docs/how-to/use-native-adts.md",
    ] {
        for source in blocks(&document(path), "la") {
            check_source_quiet(&source).unwrap_or_else(|error| panic!("{path}: {error}"));
            check_format(&source).unwrap_or_else(|error| panic!("{path}: {error}"));
        }
    }
    let signatures = blocks(&document("docs/reference/types.md"), "la")
        .into_iter()
        .find(|source| source.contains("fn apply("))
        .unwrap();
    check_source_quiet(&signatures).unwrap();
    check_format(&signatures).unwrap();
    for entry in std::fs::read_dir("examples").unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_some_and(|ext| ext == "la") {
            check_format(&std::fs::read_to_string(&path).unwrap())
                .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
        }
    }
}

#[test]
fn documented_native_example_tests_execute_without_a_backend() {
    for path in [
        "docs/tutorial/example-tests.md",
        "docs/how-to/write-example-tests.md",
    ] {
        for source in blocks(&document(path), "la") {
            check_format(&source).unwrap();
            assert!(
                la::testing::run_source(&source, None).unwrap().is_success(),
                "{path}"
            );
        }
    }
}

#[test]
fn public_language_snippets_follow_the_actual_formatter() {
    let mut files = Vec::new();
    markdown_files(Path::new("docs"), &mut files);
    for path in files {
        if path
            .components()
            .any(|component| component.as_os_str() == "internal")
        {
            continue;
        }
        for source in blocks(&std::fs::read_to_string(&path).unwrap(), "la") {
            if source.contains("...") {
                continue;
            } // Grammar templates use placeholders.
            let source = format!("{}\n", source.trim_end().trim_end_matches(';'));
            let source = if source.starts_with("|>") {
                format!("table<Row>(\"rows\")\n{source}")
            } else {
                source
            };
            check_format(&source)
                .unwrap_or_else(|error| panic!("{}: {error}\n{source}", path.display()));
        }
    }
}

#[cfg(feature = "duckdb-backend")]
mod execution {
    use super::*;
    use duckdb::Connection;
    use la::{
        backend::{Backend, duckdb::DuckDbBackend},
        sql::emit_sql,
    };

    #[test]
    fn tutorial_setup_and_documented_results_agree() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            &blocks(&document("docs/tutorial/prepare-sample-database.md"), "sql").join("\n"),
        )
        .unwrap();
        let doc = document("docs/tutorial/hello-world.md");
        let source = blocks(&doc, "la").join("\n");
        let sql = emit_sql(&check_source_quiet(&source).unwrap().plans.remove(0)).unwrap();
        assert_eq!(sql.trim(), blocks(&doc, "sql")[0].trim());
        assert_eq!(
            conn.query_row(&sql, [], |row| row.get::<_, i64>(0))
                .unwrap(),
            1
        );

        let source = blocks(&document("docs/tutorial/joins-and-revenue.md"), "la")
            .pop()
            .unwrap();
        let sql = emit_sql(&check_source_quiet(&source).unwrap().plans.remove(0)).unwrap();
        let query = format!(
            "SELECT CUSTOMER_ID, NAME, SALE_COUNT, CAST(TOTAL_REVENUE AS VARCHAR) FROM ({}) q ORDER BY CUSTOMER_ID",
            sql.trim_end_matches(';')
        );
        let results = conn
            .prepare(&query)
            .unwrap()
            .query_map([], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, i64>(2)?,
                    row.get::<_, Option<String>>(3)?,
                ))
            })
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        assert_eq!(
            results,
            vec![
                (1, "Ada".into(), 2, Some("60.50".into())),
                (2, "Linus".into(), 1, Some("23.00".into())),
                (3, "Mina".into(), 0, None)
            ]
        );
        for source in blocks(&document("docs/how-to/write-reusable-functions.md"), "la") {
            let sql = emit_sql(&check_source_quiet(&source).unwrap().plans.remove(0)).unwrap();
            let count = conn
                .query_row(
                    &format!("SELECT count(*) FROM ({}) q", sql.trim_end_matches(';')),
                    [],
                    |row| row.get::<_, i64>(0),
                )
                .unwrap();
            assert_eq!(count, 3);
            if source.contains("fn classify(") {
                let count = conn
                    .query_row(
                        &format!(
                            "SELECT count(*) FROM ({}) q WHERE CATEGORY = 'low'",
                            sql.trim_end_matches(';')
                        ),
                        [],
                        |row| row.get::<_, i64>(0),
                    )
                    .unwrap();
                assert_eq!(count, 3);
            }
        }
    }

    #[test]
    fn published_native_setup_matches_the_flattened_layout() {
        let doc = document("docs/how-to/use-native-adts.md");
        let setup = blocks(&doc, "sql").join("\n");
        let source = blocks(&doc, "la").pop().unwrap();
        let mut outputs = Vec::new();
        for native in [true, false] {
            let backend = if native {
                DuckDbBackend::open_with_native_adts(":memory:")
            } else {
                DuckDbBackend::open(":memory:")
            }
            .unwrap();
            backend.run(&setup).unwrap();
            let source = if native {
                source.clone()
            } else {
                source.replace("INVOICES_NATIVE", "INVOICES_FLAT")
            };
            let p = check_source_quiet(&source).unwrap().plans.remove(0);
            let p = backend.optimize_plan(&p).unwrap();
            outputs.push(backend.run(&backend.emit_sql(&p).unwrap()).unwrap());
        }
        assert_eq!(outputs[0], outputs[1]);
        assert!(outputs[0].contains("1234") && outputs[0].contains("wire-789"));
    }
}
