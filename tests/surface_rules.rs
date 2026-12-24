use la::{
    check::check_source_quiet,
    fmt::{check_format, format_source},
    parse_file,
};

fn query(steps: &str) -> String {
    format!("type Row = {{ id: Int, active: Bool, name: String }}\ntable<Row>(\"rows\") {steps}\n")
}

#[test]
fn aliases_stay_accepted_and_format_to_canonical_spellings() {
    for (alias, canonical) in [
        ("where(.active)", "filter(.active)"),
        ("having(.active)", "filter(.active)"),
        ("project { name = .name }", "select { name = .name }"),
        ("sort(.id)", "order_by(.id)"),
        (
            "join(table<Row>(\"rows\"), (l, r) -> l.id == r.id)",
            "inner_join(table<Row>(\"rows\"), (l, r) -> l.id == r.id)",
        ),
    ] {
        let source = query(&format!("|> {alias}"));
        let formatted = format_source(&source).unwrap();
        assert!(formatted.contains(canonical), "{formatted}");
        assert_eq!(
            check_source_quiet(&source).unwrap().plans,
            check_source_quiet(&formatted).unwrap().plans
        );
    }
    let map = query("|> map(row -> { name = row.name })");
    assert!(format_source(&map).unwrap().contains("map(row ->"));
}

#[test]
fn named_outputs_are_required_for_canonical_and_alias_projections() {
    for step in ["select(1)", "select(.id)", "project(.name)"] {
        let error = check_source_quiet(&query(&format!("|> {step}"))).unwrap_err();
        assert!(
            error.contains("outputs must be named") && error.contains("select {"),
            "{error}"
        );
    }
}

#[test]
fn language_resolution_is_case_sensitive_but_sql_output_names_must_not_collide() {
    assert!(check_source_quiet(&query("|> select { ID = .id, NAME = .name }")).is_ok());
    assert!(check_source_quiet(&query("|> select { value = .ID }")).is_err());
    for steps in [
        "|> select { name = .name, Name = .name }",
        "|> aggregate { n = count(), N = count() }",
    ] {
        let error = check_source_quiet(&query(steps)).unwrap_err();
        assert!(error.contains("ignoring case"), "{error}");
    }
    let source = "type Row = { name: String, Name: String }\ntable<Row>(\"rows\")\n";
    assert!(
        check_source_quiet(source)
            .unwrap_err()
            .contains("collision")
    );
    let source = "type Row = { id: Int }\nlet rows = table<Row>(\"rows\")\nRows\n";
    assert!(check_source_quiet(source).is_err());
}

#[test]
fn source_strings_decode_the_agreed_escapes_and_unicode() {
    let source = r#""She said \"hi\". C:\\data\nsplit\r\ttab \u{1F600} 😀 \u{0}""#;
    let parsed = parse_file(source).unwrap();
    assert_eq!(
        parsed.items,
        vec![la::ast::Item::Expr(la::ast::Expr::String(
            "She said \"hi\". C:\\data\nsplit\r\ttab 😀 😀 \0".into()
        ))]
    );
    for source in [
        r#""\q""#,
        r#""\u{}""#,
        r#""\u{D800}""#,
        r#""\u{110000}""#,
        r#""\u{1234567}""#,
        r#""\u1234""#,
        "\"raw\nnewline\"",
        "\"raw\rnewline\"",
        "\"unfinished\\",
    ] {
        let error = parse_file(source).unwrap_err();
        assert!(error.contains("line 1, column 1"), "{error}");
    }
}

#[test]
fn formatting_is_explicit_idempotent_and_preserves_strings_and_comments() {
    let source = "\ttype Row = {\n id: Int,  \n  name: String\n}\n// keep sort and where\ntable<Row>(\"rows\")\n  |> /* keep alias comment */ where(.id > 0)\n |> project {\n  name = \"where \\\"; -- \\n 😀\"\n} -- trailing comment";
    assert!(check_source_quiet(source).is_ok());
    let formatted = format_source(source).unwrap();
    assert!(formatted.contains("    id: Int,"), "{formatted}");
    assert!(formatted.contains("/* keep alias comment */ filter"));
    assert!(formatted.contains("// keep sort and where"));
    assert!(formatted.contains(r#""where \"; -- \n 😀""#));
    assert_eq!(formatted, format_source(&formatted).unwrap());
    assert!(check_format(source).is_err());
    check_format(&formatted).unwrap();
    assert_eq!(
        check_source_quiet(source).unwrap().plans,
        check_source_quiet(&formatted).unwrap().plans
    );
    assert_eq!(format_source("").unwrap(), "");
    assert_eq!(
        format_source("/* a\n   comment */").unwrap(),
        "/* a\n   comment */\n"
    );
}

#[test]
fn formatter_does_not_rewrite_user_functions_that_shadow_aliases() {
    for declaration in [
        "fn where(rows: Table<Row>) = rows |> limit(1)",
        "fn filter(rows: Table<Row>) = rows |> limit(1)",
    ] {
        let source = format!(
            "type Row = {{ id: Int }}\n{declaration}\ntable<Row>(\"rows\") |> where(.id > 0)\n"
        );
        assert!(format_source(&source).unwrap().contains("|> where("));
    }
    let source = "fn apply(rows: Table<Row>, f: Function) = f(rows)\nfn outer(rows: Table<Row>) = apply(rows, where -> where |> sort(.id))\n";
    let formatted = format_source(source).unwrap();
    assert!(formatted.contains("where -> where |> order_by(.id)"));
}

#[test]
fn all_example_programs_remain_valid_and_format_without_changing_syntax() {
    for entry in std::fs::read_dir("examples").unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_none_or(|ext| ext != "la") {
            continue;
        }
        let source = std::fs::read_to_string(&path).unwrap();
        let original = check_source_quiet(&source)
            .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
        let formatted = format_source(&source).unwrap();
        assert_eq!(
            formatted,
            format_source(&formatted).unwrap(),
            "{}",
            path.display()
        );
        // ADT lowering currently uses hash-map iteration for generated checks;
        // compare parsed syntax rather than incidental generated-plan order.
        assert_eq!(
            original.ast,
            check_source_quiet(&formatted).unwrap().ast,
            "{}",
            path.display()
        );
    }
}

#[cfg(feature = "duckdb-backend")]
#[test]
fn escaped_strings_round_trip_through_duckdb_sql() {
    let conn = duckdb::Connection::open_in_memory().unwrap();
    conn.execute_batch("CREATE TABLE rows(id INT, active BOOLEAN, name VARCHAR); INSERT INTO rows VALUES (1, true, 'x')").unwrap();
    for (literal, expected) in [
        (r#""quote: \" ' \\""#, "quote: \" ' \\"),
        (r#""a\nb\rc\td""#, "a\nb\rc\td"),
        (r#""\u{1F600}😀""#, "😀😀"),
        (r#""a\u{0}b""#, "a\0b"),
    ] {
        let p = check_source_quiet(&query(&format!("|> select {{ value = {literal} }}")))
            .unwrap()
            .plans
            .remove(0);
        let sql = la::sql::emit_sql(&p).unwrap();
        assert_eq!(
            conn.query_row(&sql, [], |row| row.get::<_, String>(0))
                .unwrap(),
            expected
        );
    }
}
