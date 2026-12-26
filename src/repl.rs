//! Interactive submission framing and transactional declaration state.

use std::collections::HashSet;

use crate::{ast, backend::Backend, lower, parse_file, validate};

/// Pending input. Only a final semicolon outside strings/comments submits it.
#[derive(Default)]
pub struct InputBuffer {
    source: String,
}

impl InputBuffer {
    pub fn is_empty(&self) -> bool {
        self.source.is_empty()
    }

    pub fn clear(&mut self) {
        self.source.clear();
    }

    /// Append a line, returning normalized parser source when complete.
    pub fn push_line(&mut self, line: &str) -> Option<String> {
        if self.is_empty() && line.trim().is_empty() {
            return None;
        }
        self.source.push_str(line);
        self.source.push('\n');
        let terminator = final_semicolon(&self.source)?;
        let mut source = std::mem::take(&mut self.source);
        source.remove(terminator);
        Some(format!("{}\n", source.trim_end()))
    }
}

// Match the parser's lexical rules, including escaped quotes in strings.
fn final_semicolon(source: &str) -> Option<usize> {
    let bytes = source.as_bytes();
    let mut index = 0;
    let mut last = None;
    while index < bytes.len() {
        match bytes[index] {
            b'"' => {
                index += 1;
                while index < bytes.len() && bytes[index] != b'"' {
                    if bytes[index] == b'\\' {
                        index += 1;
                    }
                    index += 1;
                }
                if index >= bytes.len() {
                    return None;
                }
                last = Some(index);
                index += 1;
            }
            b'-' if bytes.get(index + 1) == Some(&b'-') => {
                while index < bytes.len() && bytes[index] != b'\n' {
                    index += 1;
                }
            }
            b'/' if bytes.get(index + 1) == Some(&b'*') => {
                index += 2;
                while index + 1 < bytes.len() && &bytes[index..index + 2] != b"*/" {
                    index += 1;
                }
                if index + 1 >= bytes.len() {
                    return None;
                }
                index += 2;
            }
            b'/' if bytes.get(index + 1) == Some(&b'/') => {
                while index < bytes.len() && bytes[index] != b'\n' {
                    index += 1;
                }
            }
            _ => {
                let character = source[index..]
                    .chars()
                    .next()
                    .expect("valid character boundary");
                if !character.is_whitespace() {
                    last = Some(index);
                }
                index += character.len_utf8();
            }
        }
    }
    last.filter(|&offset| bytes[offset] == b';')
}

/// A persistent backend and successfully accepted declarations. Query
/// expressions are never retained, and bindings remain deferred relations.
pub struct Session<B> {
    backend: B,
    declarations: Vec<ast::Item>,
    parameter_values: Vec<(String, String)>,
}

impl<B: Backend> Session<B> {
    pub fn new(backend: B) -> Self {
        Self {
            backend,
            declarations: Vec::new(),
            parameter_values: Vec::new(),
        }
    }

    /// Set or replace a binding without embedding it into a declaration.
    pub fn set_parameter(&mut self, assignment: &str) -> Result<(), String> {
        let (name, value) = crate::parameters::assignment(assignment)?;
        let declarations = crate::parameters::declarations(&ast::File {
            items: self.declarations.clone(),
        })?;
        crate::parameters::Bindings::parse(&declarations, &[], &[(name.clone(), value.clone())])?;
        self.parameter_values
            .retain(|(existing, _)| existing != &name);
        self.parameter_values.push((name, value));
        Ok(())
    }

    pub fn unset_parameter(&mut self, name: &str) {
        self.parameter_values
            .retain(|(existing, _)| existing != name);
    }

    /// Check all declarations, compile and execute only this submission's
    /// queries, and commit declaration state only after all stages succeed.
    /// Database effects are not rolled back if a later query fails.
    pub fn submit(&mut self, source: &str) -> Result<Vec<String>, String> {
        let submitted = parse_file(source).map_err(|err| format!("[syntax] {err}"))?;
        let mut file = ast::File {
            items: self.declarations.clone(),
        };
        file.items.extend(submitted.items);
        reject_duplicates(&file)?;
        let query_count = file
            .items
            .iter()
            .filter(|item| matches!(item, ast::Item::Expr(_)))
            .count();
        let declarations = file
            .items
            .iter()
            .filter(|item| !matches!(item, ast::Item::Expr(_)))
            .cloned()
            .collect::<Vec<_>>();

        // Bindings don't emit queries, but must still pass type and catalog
        // checks before being accepted. Probe them without executing them.
        for item in &declarations {
            if let ast::Item::Let(binding) = item {
                file.items
                    .push(ast::Item::Expr(ast::Expr::Ident(binding.name.clone())));
            }
        }
        let plans = lower::lower_submission(&file)
            .map_err(|err| format!("[name/schema resolution] {err}"))?;
        let plans = plans
            .iter()
            .map(|plan| {
                validate::validate_plan(plan).map_err(|err| format!("[type/shape] {err}"))?;
                self.backend
                    .optimize_plan(plan)
                    .map_err(|err| format!("[physical optimization] {err}"))
            })
            .collect::<Result<Vec<_>, _>>()?;
        self.backend
            .check_catalog(&plans)
            .map_err(|err| format!("[catalog] {err}"))?;
        self.backend
            .check_contracts(&plans)
            .map_err(|err| format!("[backend contracts] {err}"))?;
        let queries = plans
            .iter()
            .map(|plan| self.backend.compile_query(plan))
            .collect::<Result<Vec<_>, _>>()
            .map_err(|err| format!("[sql] {err}"))?;
        let queries = &queries[..query_count];
        let parameters = crate::parameters::declarations(&file)?;
        let bindings =
            crate::parameters::Bindings::parse(&parameters, queries, &self.parameter_values)
                .map_err(|err| format!("[parameters] {err}"))?;
        let mut outputs = Vec::new();
        for query in queries {
            log::debug!("REPL SQL:\n{}", query.sql);
            outputs.push(
                self.backend
                    .run_query(query, &bindings)
                    .map_err(|err| format!("[exec] {err}"))?,
            );
        }
        self.declarations = declarations;
        Ok(outputs)
    }
}

fn reject_duplicates(file: &ast::File) -> Result<(), String> {
    let mut types = HashSet::new();
    let mut values = HashSet::new();
    for item in &file.items {
        let (names, name) = match item {
            ast::Item::Parameter(decl) => (&mut values, &decl.name),
            ast::Item::TypeDecl(decl) => (&mut types, &decl.name),
            ast::Item::Let(binding) => (&mut values, &binding.name),
            ast::Item::Function(function) => (&mut values, &function.name),
            ast::Item::Expr(_) | ast::Item::Test(_) => continue,
        };
        if !names.insert(name) {
            return Err(format!(
                "duplicate declaration `{name}`; REPL shadowing is not supported"
            ));
        }
    }
    Ok(())
}

/// Run the terminal editor. History is in memory for this session only.
#[cfg(feature = "duckdb-backend")]
pub fn run(database: &str, native_adts: bool) -> Result<(), String> {
    use crate::backend::duckdb::DuckDbBackend;
    use rustyline::{DefaultEditor, error::ReadlineError};

    let backend = if native_adts {
        DuckDbBackend::open_with_native_adts(database)?
    } else {
        DuckDbBackend::open(database)?
    };
    let mut session = Session::new(backend);
    let mut editor = DefaultEditor::new().map_err(|err| err.to_string())?;
    let mut buffer = InputBuffer::default();
    loop {
        let prompt = if buffer.is_empty() { "la> " } else { "... " };
        match editor.readline(prompt) {
            Ok(line) => {
                if buffer.is_empty() {
                    if let Some(assignment) = line.trim().strip_prefix(":param ") {
                        if let Err(err) = session.set_parameter(assignment) {
                            eprintln!("error: {err}");
                        }
                        continue;
                    }
                    if let Some(name) = line.trim().strip_prefix(":unset ") {
                        session.unset_parameter(name);
                        continue;
                    }
                }
                let history = format!("{}{line}", buffer.source);
                if let Some(source) = buffer.push_line(&line) {
                    editor
                        .add_history_entry(history)
                        .map_err(|err| err.to_string())?;
                    match session.submit(&source) {
                        Ok(outputs) => {
                            for output in outputs {
                                print!("{output}");
                            }
                        }
                        Err(err) => eprintln!("error: {err}"),
                    }
                }
            }
            Err(ReadlineError::Interrupted) => buffer.clear(),
            Err(ReadlineError::Eof) => return Ok(()),
            Err(err) => return Err(err.to_string()),
        }
    }
}

#[cfg(not(feature = "duckdb-backend"))]
pub fn run(_database: &str, _native_adts: bool) -> Result<(), String> {
    Err("DuckDB support is not enabled in this build; rebuild with `--features duckdb-system` or `--features duckdb-bundled`".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir;
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;

    #[test]
    fn multiline_input_strips_only_the_terminator() {
        let mut buffer = InputBuffer::default();
        assert!(buffer.push_line("").is_none());
        assert!(buffer.is_empty());
        assert!(buffer.push_line("table<Row>(\"rows\")").is_none());
        assert!(!buffer.is_empty());
        assert_eq!(
            buffer.push_line("    |> limit(1);  "),
            Some("table<Row>(\"rows\")\n    |> limit(1)\n".to_string())
        );
        assert!(buffer.is_empty());
    }

    #[test]
    fn semicolons_in_strings_and_comments_do_not_submit() {
        for line in [
            "\"text;\"",
            "-- comment;",
            "/* comment; */",
            "\"unfinished;",
            "query; /* unfinished;",
            "query; next",
            "\"λ;\" -- ;",
        ] {
            assert!(InputBuffer::default().push_line(line).is_none(), "{line}");
        }
        let mut buffer = InputBuffer::default();
        assert!(buffer.push_line("/* ;").is_none());
        assert!(buffer.push_line("*/ \";\"; -- trailing ;").is_some());
        assert_eq!(
            InputBuffer::default().push_line("\"λ;\"; /* ; */"),
            Some("\"λ;\" /* ; */\n".to_string())
        );
        assert_eq!(
            InputBuffer::default().push_line("query;\u{a0}"),
            Some("query\n".to_string())
        );
        // Escaped quotes do not end strings or expose semicolon terminators.
        assert!(
            InputBuffer::default()
                .push_line("\"backslash\\\";")
                .is_none()
        );
        assert!(
            InputBuffer::default()
                .push_line(r#""escaped \"; inside"; // comment ;"#)
                .is_some()
        );
    }

    #[test]
    fn clearing_input_discards_pending_strings_and_comments() {
        let mut buffer = InputBuffer::default();
        buffer.push_line("/* unfinished");
        buffer.clear();
        assert!(buffer.is_empty());
        assert_eq!(buffer.push_line("query;"), Some("query\n".to_string()));
    }

    #[derive(Default)]
    struct MockBackend {
        queries: RefCell<Vec<String>>,
        reject_catalog: Cell<bool>,
        reject_execution: Cell<bool>,
    }

    impl Backend for Rc<MockBackend> {
        fn capabilities(&self) -> crate::backend::capabilities::BackendCapabilities {
            crate::backend::capabilities::BackendCapabilities::DUCKDB
        }

        fn emit_sql(&self, plan: &ir::Relation) -> Result<String, String> {
            crate::sql::emit_sql(plan)
        }
        fn check_catalog(&self, _plans: &[ir::Relation]) -> Result<(), String> {
            if self.reject_catalog.get() {
                Err("catalog unavailable".into())
            } else {
                Ok(())
            }
        }

        fn run(&self, sql: &str) -> Result<String, String> {
            if self.reject_execution.get() {
                return Err("execution failed".into());
            }
            self.queries.borrow_mut().push(sql.to_string());
            Ok("result\n".into())
        }
    }

    #[test]
    fn declarations_persist_but_queries_are_not_replayed() {
        let backend = Rc::new(MockBackend::default());
        let mut session = Session::new(backend.clone());
        assert!(
            session
                .submit("type Row = { id: Int }\n")
                .unwrap()
                .is_empty()
        );
        session
            .submit("fn positive(n: Int) -> Bool = n > 0\n")
            .unwrap();
        session.submit("let rows = table<Row>(\"rows\")\n").unwrap();
        assert!(backend.queries.borrow().is_empty());
        assert_eq!(
            session
                .submit("rows |> filter(positive(.id))\n")
                .unwrap()
                .len(),
            1
        );
        assert_eq!(session.submit("rows |> limit(1)\n").unwrap().len(), 1);
        assert_eq!(backend.queries.borrow().len(), 2);
        assert_eq!(session.submit("rows\nrows |> limit(1)\n").unwrap().len(), 2);
        assert_eq!(backend.queries.borrow().len(), 4);
        assert_eq!(session.declarations.len(), 3);
    }

    #[test]
    fn submissions_accept_relaxed_style_and_escaped_strings() {
        let backend = Rc::new(MockBackend::default());
        let mut session = Session::new(backend.clone());
        session.submit("\ttype Row = {\n id: Int\n}").unwrap();
        session
            .submit(r#"table<Row>("rows") |> project { value = "a\";\n\t\\😀" }"#)
            .unwrap();
        let queries = backend.queries.borrow();
        assert_eq!(queries.len(), 1);
        assert!(queries[0].contains("a\";\n\t\\😀"), "{}", queries[0]);
    }

    #[test]
    fn failed_submissions_do_not_commit_declarations() {
        let backend = Rc::new(MockBackend::default());
        let mut session = Session::new(backend.clone());
        session.submit("type Row = { id: Int }\n").unwrap();
        assert!(
            session
                .submit("let rows = table<Missing>(\"rows\")\n")
                .is_err()
        );
        assert!(
            session
                .submit("let rows = table<Row>(\"rows\") |> filter(1)\n")
                .is_err()
        );
        backend.reject_catalog.set(true);
        assert!(session.submit("let rows = table<Row>(\"rows\")\n").is_err());
        backend.reject_catalog.set(false);
        backend.reject_execution.set(true);
        assert!(
            session
                .submit("let rows = table<Row>(\"rows\")\nrows\n")
                .is_err()
        );
        assert_eq!(session.declarations.len(), 1);
        backend.reject_execution.set(false);
        session
            .submit("let rows = table<Row>(\"rows\")\nrows\n")
            .unwrap();
        assert_eq!(session.declarations.len(), 2);
    }

    #[test]
    fn duplicates_are_rejected_without_changing_old_bindings() {
        let mut session = Session::new(Rc::new(MockBackend::default()));
        session
            .submit("type Row = { id: Int }\nlet rows = table<Row>(\"rows\")\n")
            .unwrap();
        for source in [
            "type Row = { other: String }\n",
            "let rows = table<Row>(\"other\")\n",
            "fn rows(n: Int) -> Int = n\n",
            "fn f(n: Int) -> Int = n\nfn f(n: Int) -> Int = n\n",
        ] {
            assert!(
                session
                    .submit(source)
                    .unwrap_err()
                    .contains("duplicate declaration")
            );
        }
        session.submit("rows |> select { id = .id }\n").unwrap();
        assert_eq!(session.declarations.len(), 2);
    }

    #[test]
    fn file_checking_still_requires_a_query() {
        assert!(crate::check::check_source_quiet("type Row = { id: Int }\n").is_err());
    }

    #[cfg(feature = "duckdb-backend")]
    #[test]
    fn duckdb_session_reuses_in_memory_connection_and_checks_bindings() {
        use crate::backend::duckdb::DuckDbBackend;

        let backend = DuckDbBackend::open(":memory:").unwrap();
        backend
            .run("CREATE TEMP TABLE rows (id INTEGER); INSERT INTO rows VALUES (7), (9)")
            .unwrap();
        let mut session = Session::new(backend);
        session.submit("type Row = { id: Int }\n").unwrap();
        assert!(
            session
                .submit("let rows = table<Row>(\"missing\")\n")
                .unwrap_err()
                .contains("[catalog]")
        );
        session.submit("let rows = table<Row>(\"rows\")\n").unwrap();
        let output = session.submit("rows |> filter(.id == 7)\n").unwrap();
        assert!(output[0].contains('7'));
        let output = session.submit("rows |> filter(.id == 9)\n").unwrap();
        assert!(output[0].contains('9'));
        session.backend.run("INSERT INTO rows VALUES (42)").unwrap();
        let output = session.submit("rows |> filter(.id == 42)\n").unwrap();
        assert!(output[0].contains("42"));
    }
}
