use la::{check::check_source, ir::Type, sql::emit_sql};

fn plan(source: &str) -> la::ir::Relation {
    check_source(source, |_| {}).unwrap().plans.remove(0)
}

fn types(source: &str) -> Vec<Type> {
    plan(source)
        .schema()
        .iter()
        .map(|field| field.ty.clone())
        .collect()
}

fn nullable(ty: Type) -> Type {
    ty.nullable()
}

#[test]
fn example_programs_still_typecheck() {
    for entry in std::fs::read_dir("examples").unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_some_and(|extension| extension == "la") {
            let source = std::fs::read_to_string(&path).unwrap();
            assert!(check_source(&source, |_| {}).is_ok(), "{}", path.display());
        }
    }
}

#[test]
fn expressions_propagate_nullability_and_null_checks_do_not() {
    assert_eq!(
        types(
            "type Row = { n: Int?, b: Bool? }\ntable<Row>(\"rows\") |> select { a = .n + 1, b = .n == 1, c = .n == null, d = null != .n, e = not .b, f = .b and true, g = if .b then .n else 0, h = .n / 2 }\n"
        ),
        vec![
            nullable(Type::Int),
            nullable(Type::Bool),
            Type::Bool,
            Type::Bool,
            nullable(Type::Bool),
            nullable(Type::Bool),
            nullable(Type::Int),
            nullable(Type::Float)
        ]
    );
}

#[test]
fn joins_and_aggregates_have_sound_output_schemas() {
    let source = "type Row = { n: Int, d: Decimal }\nlet rows = table<Row>(\"rows\")\nrows |> left_join(rows, (l, r) -> l.n == r.n) |> select { a = l.n, b = r.n, c = r.d + 1 }\n";
    assert_eq!(
        types(source),
        vec![Type::Int, nullable(Type::Int), nullable(Type::Decimal)]
    );
    assert_eq!(
        types(&source.replace("left_join", "inner_join")),
        vec![Type::Int, Type::Int, Type::Decimal]
    );
    assert_eq!(
        types(
            "type Row = { n: Int?, d: Decimal, f: Float }\ntable<Row>(\"rows\") |> aggregate { a = count(), b = count(.n), c = sum(.n), d = avg(.d), e = min(.f), f = max(.d) }\n"
        ),
        vec![
            Type::Int,
            Type::Int,
            nullable(Type::Int),
            nullable(Type::Float),
            nullable(Type::Float),
            nullable(Type::Decimal)
        ]
    );
}

#[test]
fn coalesce_unifies_arguments_and_removes_nullability_only_with_a_fallback() {
    assert_eq!(
        types(
            "type Row = { n: Int?, m: Int?, d: Decimal? }\ntable<Row>(\"rows\") |> select { a = coalesce(.n, 0), b = coalesce(.n, .m), c = coalesce(.n, .d, 0.0), d = to_float(.d) }\n"
        ),
        vec![
            Type::Int,
            nullable(Type::Int),
            Type::Decimal,
            nullable(Type::Float)
        ]
    );
    for expression in [
        "coalesce()",
        "coalesce(.n)",
        "coalesce(.n, true)",
        "coalesce(.n, null)",
    ] {
        let source = format!(
            "type Row = {{ n: Int? }}\ntable<Row>(\"rows\") |> select {{ x = {expression} }}\n"
        );
        assert!(check_source(&source, |_| {}).is_err(), "{expression}");
    }
}

#[test]
fn nullable_function_signatures_are_checked_before_inlining() {
    assert_eq!(
        types(
            "fn fallback(n: Int?) -> Int = coalesce(n, 0)\nfn missing(n: Int?) -> Bool = n == null\ntype Row = { n: Int? }\ntable<Row>(\"rows\") |> select { a = fallback(.n), b = fallback(1), c = missing(.n) }\n"
        ),
        vec![Type::Int, Type::Int, Type::Bool]
    );
    for source in [
        "fn bad(n: Int?) -> Int = n\ntype Row = { n: Int }\ntable<Row>(\"rows\")\n",
        "fn id(n: Int) -> Int = n\ntype Row = { n: Int? }\ntable<Row>(\"rows\") |> select { x = id(.n) }\n",
        "fn ignored(n: Int) -> Int = 1\ntype Row = { n: Int }\ntable<Row>(\"rows\") |> select { x = ignored(true) }\n",
    ] {
        assert!(check_source(source, |_| {}).is_err(), "{source}");
    }
}

#[test]
fn constant_division_does_not_use_integer_arithmetic() {
    let source = "fn half(n: Int) -> Float = n / 2\ntype Row = { n: Int }\ntable<Row>(\"rows\") |> select { x = half(3) }\n";
    assert_eq!(types(source), vec![Type::Float]);
    let sql = emit_sql(&plan(source)).unwrap();
    assert!(sql.contains("CAST('1.5' AS DOUBLE)"), "{sql}");
}

#[test]
fn branches_and_match_arms_unify_nullable_values() {
    assert_eq!(
        types(
            "type Status = A | B\ntype Row = { s: Status, n: Int? }\ntable<Row>(\"rows\") |> select { x = match .s { A -> .n, B -> 0 } }\n"
        ),
        vec![nullable(Type::Int)]
    );
    let p = plan(
        "type Row = { n: Int? }\ntable<Row>(\"rows\") |> filter(.n > 0) |> select { n = .n }\n",
    );
    assert_eq!(p.schema()[0].ty, nullable(Type::Int)); // no implicit flow narrowing
}

#[test]
fn numeric_literals_promotion_and_precedence_are_explicit() {
    assert_eq!(
        types(
            "type Row = { n: Int }\ntable<Row>(\"rows\") |> select { a = 1.25, b = 1.25f, c = -1, d = +.n, e = 1 / 2, f = not .n == 1, g = 1 + 2.0, h = 1 + 2f, i = -9223372036854775808 }\n"
        ),
        vec![
            Type::Decimal,
            Type::Float,
            Type::Int,
            Type::Int,
            Type::Float,
            Type::Bool,
            Type::Decimal,
            Type::Float,
            Type::Int
        ]
    );
    for expression in [
        "1.0 + 2f",
        "1 == 1 == 1",
        "null < 1",
        "not 1",
        "-true",
        "999999999999999999999999999999999999999.0",
        "9223372036854775808",
    ] {
        let source = format!(
            "type Row = {{ n: Int }}\ntable<Row>(\"rows\") |> select {{ x = {expression} }}\n"
        );
        assert!(check_source(&source, |_| {}).is_err(), "{expression}");
    }
    let sql = emit_sql(&plan("type Row = { n: Int }\ntable<Row>(\"rows\") |> select { x = not .n == 1, y = 0.10, z = 1.5f }\n")).unwrap();
    assert!(sql.contains("(NOT (t0.n = CAST('1' AS BIGINT)))"), "{sql}");
    assert!(sql.contains("CAST('0.10' AS DECIMAL(2,2))"), "{sql}");
    assert!(sql.contains("CAST('1.5' AS DOUBLE)"), "{sql}");
}

#[test]
fn relational_function_contracts_preserve_nullability() {
    let source = "type Required = { n: Int }\ntype Optional = { n: Int? }\nfn identity(rows: Table<Optional>) -> Table<Optional> = rows |> select { n = .n }\ntable<Required>(\"rows\") |> identity\n";
    assert_eq!(types(source), vec![Type::Int]);
    let source = "type Optional = { n: Int? }\ntype Required = { n: Int }\nfn identity(rows: Table<Optional>) -> Table<Required> = rows |> select { n = .n }\ntable<Optional>(\"rows\") |> identity\n";
    assert!(check_source(source, |_| {}).is_err());
    let source = "type Optional = { n: Int? }\ntype Required = { n: Int }\nfn identity(rows: Table<Required>) -> Table<Required> = rows |> select { n = .n }\ntable<Optional>(\"rows\") |> identity\n";
    assert!(check_source(source, |_| {}).is_err());
}

#[cfg(feature = "duckdb-backend")]
mod duckdb_tests {
    use super::*;
    use duckdb::Connection;
    use la::backend::{Backend, duckdb::DuckDbBackend};

    fn sql(expressions: &str) -> String {
        emit_sql(&plan(&format!(
            "type Row = {{ n: Int?, b: Bool? }}\ntable<Row>(\"rows\") |> {expressions}\n"
        )))
        .unwrap()
    }

    #[test]
    fn null_comparisons_and_three_valued_logic_execute_as_typed() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE rows(n BIGINT, b BOOLEAN); INSERT INTO rows VALUES (NULL, NULL)",
        )
        .unwrap();
        let query = sql(
            "select { a = .n == null, b = .n == .n, c = coalesce(.n, 7), d = .b and false, e = .b or true, f = not .b, g = if .b then 1 else 2 }",
        );
        let values = conn
            .query_row(&query, [], |row| {
                Ok((
                    row.get::<_, bool>(0)?,
                    row.get::<_, Option<bool>>(1)?,
                    row.get::<_, i64>(2)?,
                    row.get::<_, bool>(3)?,
                    row.get::<_, bool>(4)?,
                    row.get::<_, Option<bool>>(5)?,
                    row.get::<_, i64>(6)?,
                ))
            })
            .unwrap();
        assert_eq!(values, (true, None, 7, false, true, None, 2));
        let count: i64 = conn
            .query_row(
                &sql("filter(.n == .n) |> aggregate { n = count() }"),
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(count, 0);
    }

    #[test]
    fn empty_and_all_null_aggregates_return_null_except_count() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("CREATE TABLE rows(n BIGINT, b BOOLEAN)")
            .unwrap();
        let query = sql(
            "aggregate { a = count(), b = count(.n), c = sum(.n), d = avg(.n), e = coalesce(sum(.n), 0), f = min(.n), g = max(.n) }",
        );
        for expected_count in [0, 1] {
            let values = conn
                .query_row(&query, [], |row| {
                    Ok((
                        row.get::<_, i64>(0)?,
                        row.get::<_, i64>(1)?,
                        row.get::<_, Option<i64>>(2)?,
                        row.get::<_, Option<f64>>(3)?,
                        row.get::<_, i64>(4)?,
                        row.get::<_, Option<i64>>(5)?,
                        row.get::<_, Option<i64>>(6)?,
                    ))
                })
                .unwrap();
            assert_eq!(values, (expected_count, 0, None, None, 0, None, None));
            conn.execute_batch("INSERT INTO rows VALUES (NULL, NULL)")
                .unwrap();
        }
    }

    #[test]
    fn decimals_are_exact_and_division_is_approximate() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE rows(n BIGINT, b BOOLEAN); INSERT INTO rows VALUES (1, true)",
        )
        .unwrap();
        let query = sql(
            "select { a = 0.1 + 0.2 == 0.3, b = 1 / 2, c = to_float(0.25) + 0.5f, d = not .n == 2, e = 1 / 0, f = 0 / 0 }",
        );
        let values = conn
            .query_row(&query, [], |row| {
                Ok((
                    row.get::<_, bool>(0)?,
                    row.get::<_, f64>(1)?,
                    row.get::<_, f64>(2)?,
                    row.get::<_, bool>(3)?,
                    row.get::<_, f64>(4)?,
                    row.get::<_, f64>(5)?,
                ))
            })
            .unwrap();
        assert_eq!(
            (values.0, values.1, values.2, values.3),
            (true, 0.5, 0.75, true)
        );
        assert!(values.4.is_infinite());
        assert!(values.5.is_nan());
        let query = sql("select { a = 9223372036854775807 + 1 }");
        let error = conn
            .query_row(&query, [], |row| row.get::<_, i64>(0))
            .unwrap_err();
        assert!(
            error.to_string().to_lowercase().contains("overflow"),
            "{error}"
        );
        let query = sql("select { a = 9999999999999999999999999999999999999.0 * 100.0 }");
        let error = conn
            .query_row(&query, [], |row| row.get::<_, String>(0))
            .unwrap_err();
        assert!(
            error.to_string().to_lowercase().contains("overflow"),
            "{error}"
        );
        let query = sql(
            "select { a = 2147483647 + 1, b = -9223372036854775808, c = -coalesce(.n, 0), d = +coalesce(.n, 0) }",
        );
        let values = conn
            .query_row(&query, [], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, i64>(1)?,
                    row.get::<_, i64>(2)?,
                    row.get::<_, i64>(3)?,
                ))
            })
            .unwrap();
        assert_eq!(values, (2147483648, i64::MIN, -1, 1));
    }

    #[test]
    fn unmatched_left_join_outputs_are_missing_and_can_be_coalesced() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("CREATE TABLE left_rows(n BIGINT NOT NULL); CREATE TABLE right_rows(n BIGINT NOT NULL); INSERT INTO left_rows VALUES (1)").unwrap();
        let query = emit_sql(&plan("type Row = { n: Int }\ntable<Row>(\"left_rows\") |> left_join(table<Row>(\"right_rows\"), (l, r) -> l.n == r.n) |> select { a = r.n, b = coalesce(r.n, 0) }\n")).unwrap();
        let values = conn
            .query_row(&query, [], |row| {
                Ok((row.get::<_, Option<i64>>(0)?, row.get::<_, i64>(1)?))
            })
            .unwrap();
        assert_eq!(values, (None, 0));
    }

    #[test]
    fn boolean_truth_tables_match_sql_three_valued_logic() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("CREATE TABLE rows(a BOOLEAN, b BOOLEAN)")
            .unwrap();
        let query = emit_sql(&plan("type Row = { a: Bool?, b: Bool? }\ntable<Row>(\"rows\") |> select { a = .a and .b, b = .a or .b, c = not .a, d = .a == .b }\n")).unwrap();
        for a in [None, Some(false), Some(true)] {
            for b in [None, Some(false), Some(true)] {
                conn.execute_batch("DELETE FROM rows").unwrap();
                conn.execute("INSERT INTO rows VALUES (?, ?)", [a, b])
                    .unwrap();
                let values = conn
                    .query_row(&query, [], |row| {
                        Ok((
                            row.get::<_, Option<bool>>(0)?,
                            row.get::<_, Option<bool>>(1)?,
                            row.get::<_, Option<bool>>(2)?,
                            row.get::<_, Option<bool>>(3)?,
                        ))
                    })
                    .unwrap();
                let and = match (a, b) {
                    (Some(false), _) | (_, Some(false)) => Some(false),
                    (Some(true), Some(true)) => Some(true),
                    _ => None,
                };
                let or = match (a, b) {
                    (Some(true), _) | (_, Some(true)) => Some(true),
                    (Some(false), Some(false)) => Some(false),
                    _ => None,
                };
                assert_eq!(
                    values,
                    (and, or, a.map(|v| !v), a.zip(b).map(|(a, b)| a == b))
                );
            }
        }
    }

    #[test]
    fn decimal_schema_rejects_approximate_catalog_types() {
        let backend = DuckDbBackend::open(":memory:").unwrap();
        backend
            .run("CREATE TABLE approximate(n DOUBLE); CREATE TABLE exact(n DECIMAL(18,2))")
            .unwrap();
        for (table, compatible) in [("approximate", false), ("exact", true)] {
            let p = plan(&format!(
                "type Row = {{ n: Decimal }}\ntable<Row>(\"{table}\")\n"
            ));
            assert_eq!(backend.check_catalog(&[p]).is_ok(), compatible);
        }
    }
}
