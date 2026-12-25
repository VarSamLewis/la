use la::{
    check::check_source,
    ir::{self, Expr, NumericType, Type},
    numeric,
    sql::emit_sql,
};

fn plan(fields: &str, steps: &str) -> ir::Relation {
    let suffix = if steps.is_empty() {
        String::new()
    } else {
        format!(" {steps}")
    };
    check_source(
        &format!("type Row = {{ {fields} }}\ntable<Row>(\"rows\"){suffix}\n"),
        |_| {},
    )
    .unwrap()
    .plans
    .remove(0)
}

#[test]
fn lowering_makes_widths_and_aggregate_policy_explicit_without_changing_nullability() {
    let p = plan(
        "n: Int?, f: Float?",
        "|> aggregate { total = sum(.n), average = avg(.n), float_total = sum(.f), count = count(.n) }",
    );
    assert_eq!(
        p.schema().iter().map(|f| f.ty.clone()).collect::<Vec<_>>(),
        vec![
            Type::Int.nullable(),
            Type::Float.nullable(),
            Type::Float.nullable(),
            Type::Int
        ]
    );
    la::validate::validate_plan(&p).unwrap();
    let mut checked_sums = 0;
    let mut float_averages = 0;
    p.visit_exprs(&mut |expr| match expr {
        Expr::CheckedIntSum { .. } => checked_sums += 1,
        Expr::Call { function, args } if function == "avg" => {
            assert!(matches!(
                &args[0],
                Expr::NumericCast {
                    target: NumericType::Float64,
                    nullable: true,
                    ..
                }
            ));
            float_averages += 1;
        }
        _ => {}
    });
    assert_eq!((checked_sums, float_averages), (1, 1));
    let sql = emit_sql(&p).unwrap();
    assert!(
        sql.contains("CAST(SUM(CAST(CAST(t0.n AS BIGINT) AS HUGEINT)) AS BIGINT)"),
        "{sql}"
    );
    assert!(
        sql.contains("AVG(CAST(CAST(t0.n AS BIGINT) AS DOUBLE))"),
        "{sql}"
    );
    assert!(sql.contains("SUM(CAST(t0.f AS DOUBLE))"), "{sql}");
}

#[test]
fn numeric_lowering_and_sql_emission_are_idempotent() {
    let p = plan(
        "n: Int?, f: Float?",
        "|> select { n = coalesce(.n, 0), f = if .n > 0 then .f else .n, half = .n / 2 }",
    );
    assert_eq!(numeric::lower_plan(&p).unwrap(), p);
    let sql = emit_sql(&p).unwrap();
    assert_eq!(emit_sql(&numeric::lower_plan(&p).unwrap()).unwrap(), sql);
}

#[test]
fn raw_typed_ir_is_normalized_by_the_sql_emitter_too() {
    let input = ir::Relation::Scan {
        table: "rows".into(),
        alias: "t0".into(),
        schema: vec![ir::Field {
            relation: "t0".into(),
            name: "n".into(),
            ty: Type::Int,
        }],
    };
    let sum = ir::Relation::Aggregate {
        input: Box::new(input),
        keys: vec![],
        aggregates: vec![ir::NamedExpr {
            name: "total".into(),
            expr: Expr::Call {
                function: "sum".into(),
                args: vec![Expr::Column {
                    relation: "t0".into(),
                    name: "n".into(),
                }],
            },
        }],
        schema: vec![ir::Field {
            relation: "agg".into(),
            name: "total".into(),
            ty: Type::Int.nullable(),
        }],
    };
    assert!(emit_sql(&sum).unwrap().contains("AS HUGEINT"));
}

#[test]
fn adapters_without_checked_wide_sum_cannot_inherit_a_native_aggregate() {
    use la::backend::{
        capabilities::BackendCapabilities as Caps,
        contracts::{NumericCatalog, check_contracts},
    };
    let p = plan("n: Int?", "|> aggregate { total = sum(.n) }");
    for caps in [
        Caps::POSTGRESQL,
        Caps::SQLITE,
        Caps::MYSQL,
        Caps::SQL_SERVER,
        Caps::BIGQUERY,
        Caps::SNOWFLAKE,
    ] {
        let error = check_contracts(std::slice::from_ref(&p), caps, &NumericCatalog::default())
            .unwrap_err();
        assert_eq!(error.code, la::error::ContractCode::AggregateSemantics);
        assert!(error.required.contains("signed-128"), "{error}");
        assert!(error.required.contains("signed-64"), "{error}");
    }
}

#[cfg(feature = "duckdb-backend")]
mod execution {
    use super::*;
    use duckdb::Connection;
    use la::backend::{Backend, duckdb::DuckDbBackend};

    fn sql(fields: &str, steps: &str) -> String {
        emit_sql(&plan(fields, steps)).unwrap()
    }

    fn result_types(conn: &Connection, query: &str) -> Vec<String> {
        conn.prepare(&format!("DESCRIBE {}", query.trim_end_matches(';')))
            .unwrap()
            .query_map([], |row| row.get::<_, String>(1))
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap()
    }

    fn arithmetic_error(conn: &Connection, query: &str) {
        let error = conn
            .query_row(query, [], |row| row.get::<_, i64>(0))
            .unwrap_err()
            .to_string()
            .to_lowercase();
        assert!(
            error.contains("overflow") || error.contains("out of range"),
            "{query}\n{error}"
        );
    }

    #[test]
    fn narrow_integer_columns_calculate_and_return_int64() {
        for (physical, value) in [
            ("TINYINT", 127_i64),
            ("TINYINT", -128),
            ("SMALLINT", 32767),
            ("SMALLINT", -32768),
            ("INTEGER", 2147483647),
            ("INTEGER", -2147483648),
            ("BIGINT", 2147483647),
        ] {
            let conn = Connection::open_in_memory().unwrap();
            conn.execute_batch(&format!(
                "CREATE TABLE rows(n {physical}); INSERT INTO rows VALUES ({value})"
            ))
            .unwrap();
            let query = sql(
                "n: Int",
                "|> select { added = .n + .n, multiplied = .n * 2, negative = -.n }",
            );
            let result = conn
                .query_row(&query, [], |row| {
                    Ok((
                        row.get::<_, i64>(0)?,
                        row.get::<_, i64>(1)?,
                        row.get::<_, i64>(2)?,
                    ))
                })
                .unwrap();
            assert_eq!(result, (value * 2, value * 2, -value));
            assert_eq!(result_types(&conn, &query), vec!["BIGINT"; 3]);
        }
    }

    #[test]
    fn scan_and_schema_preserving_outputs_are_canonical_widths() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE rows(n TINYINT, f FLOAT); INSERT INTO rows VALUES (1, 1.5)",
        )
        .unwrap();
        for steps in [
            "",
            "|> filter(.n > 0)",
            "|> order_by(.n) |> limit(1)",
            "|> distinct()",
        ] {
            let query = sql("n: Int, f: Float", steps);
            assert_eq!(
                result_types(&conn, &query),
                vec!["BIGINT", "DOUBLE"],
                "{query}"
            );
            let result = conn
                .query_row(&query, [], |row| {
                    Ok((row.get::<_, i64>(0)?, row.get::<_, f64>(1)?))
                })
                .unwrap();
            assert_eq!(result, (1, 1.5));
        }
    }

    #[test]
    fn float32_inputs_are_widened_before_calculation_and_comparison() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("CREATE TABLE rows(a FLOAT, b FLOAT, n BIGINT); INSERT INTO rows VALUES (16777216, 1, 16777217)").unwrap();
        let query = sql(
            "a: Float, b: Float, n: Int",
            "|> select { added = .a + .b, equal = .a == .n, mixed = .b + .n }",
        );
        let result = conn
            .query_row(&query, [], |row| {
                Ok((
                    row.get::<_, f64>(0)?,
                    row.get::<_, bool>(1)?,
                    row.get::<_, f64>(2)?,
                ))
            })
            .unwrap();
        assert_eq!(result, (16777217.0, false, 16777218.0));
        assert_eq!(
            result_types(&conn, &query),
            vec!["DOUBLE", "BOOLEAN", "DOUBLE"]
        );
    }

    #[test]
    fn branches_and_coalesce_promote_inputs_without_losing_nullability() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("CREATE TABLE rows(n BIGINT, f FLOAT, b BOOLEAN); INSERT INTO rows VALUES (16777217, NULL, false)").unwrap();
        let query = sql(
            "n: Int, f: Float?, b: Bool",
            "|> select { fallback = coalesce(.f, .n), chosen = if .b then .f else .n }",
        );
        let result = conn
            .query_row(&query, [], |row| {
                Ok((row.get::<_, f64>(0)?, row.get::<_, Option<f64>>(1)?))
            })
            .unwrap();
        assert_eq!(result, (16777217.0, Some(16777217.0)));
        assert_eq!(result_types(&conn, &query), vec!["DOUBLE"; 2]);
        conn.execute_batch("UPDATE rows SET b = true").unwrap();
        let chosen = conn
            .query_row(&query, [], |row| row.get::<_, Option<f64>>(1))
            .unwrap();
        assert_eq!(chosen, None);
    }

    #[test]
    fn each_integer_intermediate_is_checked_at_64_bits() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE rows(n BIGINT); INSERT INTO rows VALUES (9223372036854775807)",
        )
        .unwrap();
        for expression in [".n + 1", ".n * 2", "(.n + 1) - 1"] {
            arithmetic_error(
                &conn,
                &sql("n: Int", &format!("|> select {{ value = {expression} }}")),
            );
        }
        conn.execute_batch("UPDATE rows SET n = -9223372036854775808")
            .unwrap();
        for expression in [".n - 1", "-.n"] {
            arithmetic_error(
                &conn,
                &sql("n: Int", &format!("|> select {{ value = {expression} }}")),
            );
        }
    }

    #[test]
    fn sum_uses_a_wide_accumulator_but_a_checked_int64_result() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("CREATE TABLE rows(n BIGINT)").unwrap();
        let query = sql(
            "n: Int?",
            "|> aggregate { total = sum(.n), fallback = coalesce(sum(.n), 0) }",
        );
        assert_eq!(result_types(&conn, &query), vec!["BIGINT"; 2]);
        for (values, expected) in [
            ("(9223372036854775807)", Some(i64::MAX)),
            ("(-9223372036854775808)", Some(i64::MIN)),
            (
                "(9223372036854775807), (9223372036854775807), (-9223372036854775808)",
                Some(i64::MAX - 1),
            ),
            (
                "(-9223372036854775808), (9223372036854775807), (9223372036854775807)",
                Some(i64::MAX - 1),
            ),
            (
                "(-9223372036854775808), (-9223372036854775808), (9223372036854775807), (9223372036854775807)",
                Some(-2),
            ),
            ("(NULL)", None),
        ] {
            conn.execute_batch(&format!(
                "DELETE FROM rows; INSERT INTO rows VALUES {values}"
            ))
            .unwrap();
            let result = conn
                .query_row(&query, [], |row| {
                    Ok((row.get::<_, Option<i64>>(0)?, row.get::<_, i64>(1)?))
                })
                .unwrap();
            assert_eq!(result, (expected, expected.unwrap_or(0)));
        }
        for values in ["(9223372036854775807), (1)", "(-9223372036854775808), (-1)"] {
            conn.execute_batch(&format!(
                "DELETE FROM rows; INSERT INTO rows VALUES {values}"
            ))
            .unwrap();
            arithmetic_error(&conn, &query);
        }
        conn.execute_batch("DELETE FROM rows").unwrap();
        assert_eq!(
            conn.query_row(&query, [], |row| row.get::<_, Option<i64>>(0))
                .unwrap(),
            None
        );
        // Verify the backend primitive advertised by checked_integer_sum too.
        // Language Int inputs cannot themselves contain this 128-bit value.
        let error = conn.query_row("SELECT CAST(SUM(n) AS VARCHAR) FROM (VALUES (170141183460469231731687303715884105727::HUGEINT), (1::HUGEINT)) t(n)", [], |row| row.get::<_, String>(0)).unwrap_err();
        assert!(
            error.to_string().to_lowercase().contains("overflow"),
            "{error}"
        );
    }

    #[test]
    fn average_converts_inputs_before_aggregation_and_remains_nullable() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("CREATE TABLE rows(n BIGINT, f FLOAT, d DECIMAL(18,2)); INSERT INTO rows VALUES (1, 16777216, 0.10), (2, 1, 0.20)").unwrap();
        let query = sql(
            "n: Int?, f: Float?, d: Decimal?",
            "|> aggregate { n = avg(.n), f = avg(.f), d = avg(.d), total = sum(.f), count = count() }",
        );
        let result = conn
            .query_row(&query, [], |row| {
                Ok((
                    row.get::<_, f64>(0)?,
                    row.get::<_, f64>(1)?,
                    row.get::<_, f64>(2)?,
                    row.get::<_, f64>(3)?,
                ))
            })
            .unwrap();
        assert_eq!((result.0, result.1, result.3), (1.5, 8388608.5, 16777217.0));
        assert!((result.2 - 0.15).abs() < 1e-15);
        assert_eq!(
            result_types(&conn, &query),
            vec!["DOUBLE", "DOUBLE", "DOUBLE", "DOUBLE", "BIGINT"]
        );
        conn.execute_batch("DELETE FROM rows; INSERT INTO rows VALUES (9223372036854775807, NULL, NULL), (9223372036854775807, NULL, NULL)").unwrap();
        assert!(
            conn.query_row(&query, [], |row| row.get::<_, f64>(0))
                .unwrap()
                .is_finite()
        );
        conn.execute_batch("DELETE FROM rows").unwrap();
        assert_eq!(
            conn.query_row(&query, [], |row| row.get::<_, Option<f64>>(0))
                .unwrap(),
            None
        );
    }

    #[test]
    fn aggregate_results_do_not_leak_wide_accumulators_to_following_steps() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE rows(n BIGINT); INSERT INTO rows VALUES (9223372036854775807)",
        )
        .unwrap();
        arithmetic_error(
            &conn,
            &sql(
                "n: Int",
                "|> aggregate { total = sum(.n) } |> select { next = .total + 1 }",
            ),
        );
    }

    #[test]
    fn group_keys_min_and_max_have_canonical_output_widths() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE rows(n TINYINT, f FLOAT); INSERT INTO rows VALUES (1, 1.5), (1, 2.5)",
        )
        .unwrap();
        let query = sql(
            "n: Int, f: Float",
            "|> group_by(.n) |> aggregate { lo = min(.n), hi = max(.f) }",
        );
        assert_eq!(
            result_types(&conn, &query),
            vec!["BIGINT", "BIGINT", "DOUBLE"]
        );
        assert_eq!(
            conn.query_row(&query, [], |row| row.get::<_, f64>(2))
                .unwrap(),
            2.5
        );
    }

    #[test]
    fn catalog_accepts_lossless_widening_but_rejects_wider_integer_ranges() {
        for physical in [
            "TINYINT",
            "SMALLINT",
            "INTEGER",
            "BIGINT",
            "UTINYINT",
            "USMALLINT",
            "UINTEGER",
            "UBIGINT",
            "HUGEINT",
            "UHUGEINT",
        ] {
            let backend = DuckDbBackend::open(":memory:").unwrap();
            backend
                .run(&format!("CREATE TABLE rows(n {physical})"))
                .unwrap();
            let p = plan("n: Int", "");
            let result = backend.emit_sql(&p);
            if ["UBIGINT", "HUGEINT", "UHUGEINT"].contains(&physical) {
                let error = result.unwrap_err();
                assert!(
                    error.contains("E_INTEGER_RANGE")
                        && error.contains(physical)
                        && error.contains("64-bit"),
                    "{error}"
                );
            } else {
                assert!(result.unwrap().contains("AS BIGINT"));
            }
        }
    }

    #[test]
    fn native_adt_payloads_use_the_same_numeric_conversions() {
        let source = "type Value = Exact { n: Int } | Approx { a: Float, b: Float }\ntype Row = { value: Value? }\ntable<Row>(\"rows\") |> select { result = match .value { Exact { n } -> to_float(n), Approx { a, b } -> a + b, null -> 0f } }\n";
        let backend = DuckDbBackend::open_with_native_adts(":memory:").unwrap();
        backend.run("CREATE TABLE rows(value STRUCT(tag VARCHAR, exact_n BIGINT, approx_a FLOAT, approx_b FLOAT)); INSERT INTO rows VALUES ({'tag': 'Exact', 'exact_n': 42, 'approx_a': NULL, 'approx_b': NULL}), ({'tag': 'Approx', 'exact_n': NULL, 'approx_a': 16777216, 'approx_b': 1}), (NULL)").unwrap();
        let p = check_source(source, |_| {}).unwrap().plans.remove(0);
        let p = backend.optimize_plan(&p).unwrap();
        let query = backend.emit_sql(&p).unwrap();
        let output = backend.run(&query).unwrap();
        assert!(output.contains("16777217"), "{output}");
        assert!(output.contains("42"), "{output}");
    }

    #[test]
    fn native_rewriting_preserves_non_numeric_types_during_repeat_lowering() {
        let backend = DuckDbBackend::open_with_native_adts(":memory:").unwrap();
        backend.run("CREATE TABLE rows(status STRUCT(tag VARCHAR)); INSERT INTO rows VALUES (NULL), ({'tag': 'Complete'})").unwrap();
        let source = "type Status = Pending | Complete\ntype Row = { status: Status? }\ntable<Row>(\"rows\") |> select { value = coalesce(.status, Pending) }\n";
        let p = backend
            .optimize_plan(&check_source(source, |_| {}).unwrap().plans.remove(0))
            .unwrap();
        let sql = backend.emit_sql(&p).unwrap();
        let result = backend.run(&sql).unwrap();
        assert!(
            result.contains("Pending") && result.contains("Complete"),
            "{result}"
        );
        assert_eq!(
            backend.emit_sql(&numeric::lower_plan(&p).unwrap()).unwrap(),
            sql
        );

        let backend = DuckDbBackend::open_with_native_adts(":memory:").unwrap();
        backend.run("CREATE TABLE rows(status STRUCT(tag VARCHAR, present_name VARCHAR)); INSERT INTO rows VALUES (NULL), ({'tag': 'Present', 'present_name': 'name'})").unwrap();
        let source = "type Status = Present { name: String? } | Missing\ntype Row = { status: Status? }\ntable<Row>(\"rows\") |> select { value = coalesce(.status_PRESENT_NAME, \"fallback\") }\n";
        let p = backend
            .optimize_plan(&check_source(source, |_| {}).unwrap().plans.remove(0))
            .unwrap();
        let result = backend.run(&backend.emit_sql(&p).unwrap()).unwrap();
        assert!(
            result.contains("fallback") && result.contains("name"),
            "{result}"
        );
    }
}
