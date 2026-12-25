use la::{
    check::{CheckResult, check_source_quiet},
    parameters::{Bindings, CompiledQuery, Value},
    sql::compile_query,
};

fn checked(declarations: &str, steps: &str) -> CheckResult {
    check_source_quiet(&format!(
        "{declarations}\ntype Row = {{ n: Int, amount: Decimal, name: String }}\ntable<Row>(\"rows\") {steps}\n"
    )).unwrap()
}

fn queries(result: &CheckResult) -> Vec<CompiledQuery> {
    result
        .plans
        .iter()
        .map(|p| compile_query(p).unwrap())
        .collect()
}

fn supplied(values: &[(&str, &str)]) -> Vec<(String, String)> {
    values
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

#[test]
fn declarations_are_typed_and_compile_without_values() {
    let result = checked(
        "param minimum: Decimal\nparam label: String?",
        "|> filter(.amount >= minimum) |> select { label = label }",
    );
    let q = queries(&result);
    assert_eq!(q[0].parameters.len(), 2);
    assert!(q[0].sql.contains("CAST($la_minimum AS DECIMAL(38,18))"));
    assert!(q[0].sql.contains("CAST($la_label AS VARCHAR)"));
    assert!(q[0].manifest().contains("String?"));
    assert!(
        Bindings::parse(&result.parameters, &q, &[])
            .err()
            .unwrap()
            .contains("missing parameter")
    );
}

#[test]
fn aliases_and_explicit_decimal_shapes_are_resolved() {
    let result = checked(
        "type Money = Decimal?\nparam amount: Money(18,2)",
        "|> select { value = amount }",
    );
    assert_eq!(result.parameters[0].type_label(), "Decimal(18,2)?");
    assert!(queries(&result)[0].sql.contains("DECIMAL(18,2)"));
}

#[test]
fn top_level_parameters_resolve_before_or_after_the_query() {
    let declaration = "param minimum: Decimal";
    let query =
        "type Row = { amount: Decimal }\ntable<Row>(\"rows\") |> filter(.amount >= minimum)";
    let before = check_source_quiet(&format!("{declaration}\n{query}")).unwrap();
    let after = check_source_quiet(&format!("{query}\n{declaration}")).unwrap();
    assert_eq!(before.parameters, after.parameters);
    assert_eq!(queries(&before), queries(&after));

    for source in [
        "fn invalid() -> Int = param value: Int",
        "type Row = { n: Int }\ntable<Row>(\"rows\") |> param value: Int",
    ] {
        assert!(check_source_quiet(source).is_err(), "{source}");
    }
}

#[test]
fn integer_looking_decimal_inputs_keep_the_declared_decimal_type() {
    let result = checked("param minimum: Decimal", "|> filter(.amount >= minimum)");
    let q = queries(&result);
    for value in ["10", "10.0", "10.00", "+10", "-10"] {
        let bindings =
            Bindings::parse(&result.parameters, &q, &supplied(&[("minimum", value)])).unwrap();
        assert!(matches!(bindings.get("minimum"), Some(Value::Decimal(text)) if text == value));
    }
    assert_eq!(q[0].parameters[0].ty, la::ir::Type::Decimal);
    assert_eq!(q[0].parameters[0].decimal, Some((38, 18)));
}

#[test]
fn numeric_bindings_do_not_implicitly_coerce_strings_or_approximate_values() {
    let result = checked(
        "param amount: Decimal(5,2)",
        "|> select { amount = amount }",
    );
    let q = queries(&result);
    for value in [r#""10""#, "10f", "1e1", "true"] {
        assert!(
            Bindings::parse(&result.parameters, &q, &supplied(&[("amount", value)])).is_err(),
            "{value}"
        );
    }
    for value in [Value::String("10".into()), Value::Float(10.0)] {
        assert!(Bindings::from_values(&result.parameters, &q, [("amount".into(), value)]).is_err());
    }
}

#[test]
fn decimal_scale_zero_and_all_fractional_shapes_enforce_exact_boundaries() {
    for (ty, accepted, rejected) in [
        (
            "Decimal(3,0)",
            vec!["999", "-999", "10.000", "0"],
            vec!["1000", "-1000", "0.001"],
        ),
        (
            "Decimal(3,3)",
            vec!["0", "0.999", "-0.999", "0.1000"],
            vec!["1", "-1", "0.0001"],
        ),
    ] {
        let result = checked(
            &format!("param amount: {ty}"),
            "|> select { amount = amount }",
        );
        let q = queries(&result);
        for value in accepted {
            assert!(
                Bindings::parse(&result.parameters, &q, &supplied(&[("amount", value)])).is_ok(),
                "{ty}: {value}"
            );
        }
        for value in rejected {
            assert!(
                Bindings::parse(&result.parameters, &q, &supplied(&[("amount", value)])).is_err(),
                "{ty}: {value}"
            );
        }
    }
}

#[test]
fn nullable_string_bindings_distinguish_null_text_and_empty_text() {
    let result = checked("param text: String?", "|> select { text = text }");
    let q = queries(&result);
    for (input, expected) in [
        ("null", Value::Null),
        (r#""null""#, Value::String("null".into())),
        (r#""""#, Value::String(String::new())),
    ] {
        let bindings =
            Bindings::parse(&result.parameters, &q, &supplied(&[("text", input)])).unwrap();
        assert!(bindings.get("text") == Some(&expected), "{input}");
    }
    let decimal = checked("param amount: Decimal?", "|> select { amount = amount }");
    assert!(
        Bindings::from_values(
            &decimal.parameters,
            &queries(&decimal),
            [("amount".into(), Value::Decimal("null".into()))],
        )
        .is_err()
    );
}

#[test]
fn invalid_declarations_and_non_value_positions_are_rejected() {
    for source in [
        "param x: Int\nparam x: Int",
        "param x: Int\nlet x = table<Row>(\"rows\")",
        "param x: Int\nfn x(n: Int) = n",
        "param x: Table<Row>",
        "param x: Row",
        "param null: Int",
        "type State = Ready | Done\nparam Ready: String",
        "param x: Decimal(0,0)",
        "param x: Decimal(39,2)",
        "param x: Decimal(4,5)",
        "param x: Int(4,2)",
        "type A = B\ntype B = A\nparam x: A",
    ] {
        let source = format!("{source}\ntype Row = {{ n: Int }}\ntable<Row>(\"rows\")");
        assert!(check_source_quiet(&source).is_err(), "{source}");
    }
    for source in [
        "param name: String\ntype Row = { n: Int }\ntable<Row>(name)",
        "param n: Int\ntype Row = { n: Int }\ntable<Row>(\"rows\") |> limit(n)",
    ] {
        assert!(check_source_quiet(source).is_err(), "{source}");
    }
}

#[test]
fn external_values_are_not_folded_and_functions_preserve_lexical_scope() {
    let result = checked(
        "param n: Int\nfn add(n: Int) -> Int = n + 1\nfn global() -> Int = n + 2",
        "|> select { local = add(4), external = add(n), captured = global() }",
    );
    let q = queries(&result);
    assert_eq!(q[0].parameters.len(), 1);
    assert!(q[0].sql.contains("CAST('5' AS BIGINT)"));
    assert_eq!(q[0].sql.matches("$la_n").count(), 2);
    let normalized = la::numeric::lower_plan(&result.plans[0]).unwrap();
    assert_eq!(compile_query(&normalized).unwrap(), q[0]);
}

#[test]
fn bindings_validate_names_types_nullability_and_ranges_without_echoing_values() {
    let result = checked("param x: Int\nparam unused: Bool", "|> select { x = x }");
    let q = queries(&result);
    for values in [
        supplied(&[("x", "9223372036854775808")]),
        supplied(&[("x", "null")]),
        supplied(&[("x", "sensitive-not-an-int")]),
        supplied(&[("x", "1"), ("x", "2")]),
        supplied(&[("x", "1"), ("unknown", "secret")]),
        supplied(&[("x", "1"), ("unused", "0")]),
    ] {
        let error = Bindings::parse(&result.parameters, &q, &values)
            .err()
            .unwrap();
        for (_, value) in &values {
            if value.len() > 4 {
                assert!(!error.contains(value), "{error}");
            }
        }
    }
    for value in ["-9223372036854775808", "9223372036854775807"] {
        assert!(Bindings::parse(&result.parameters, &q, &supplied(&[("x", value)])).is_ok());
    }
}

#[test]
fn decimals_are_exact_and_never_rounded_to_fit() {
    let result = checked("param x: Decimal(5,2)?", "|> select { x = x }");
    let q = queries(&result);
    for value in ["999.99", "-999.99", "0.01", "1.23000", "null", "0001.2"] {
        let bindings = Bindings::parse(&result.parameters, &q, &supplied(&[("x", value)])).unwrap();
        assert!(matches!(
            bindings.get("x"),
            Some(Value::Decimal(_) | Value::Null)
        ));
    }
    for value in ["1000", "-1000", "1.001", "NaN", "1e2", ".1", "1.", "1.2.3"] {
        assert!(
            Bindings::parse(&result.parameters, &q, &supplied(&[("x", value)])).is_err(),
            "{value}"
        );
    }
}

#[test]
fn string_and_float_bindings_use_their_declared_grammar() {
    let result = checked(
        "param text: String?\nparam number: Float\nparam flag: Bool",
        "|> select { text = text, number = number, flag = flag }",
    );
    let q = queries(&result);
    let values = supplied(&[
        ("text", r#""hello\n\u{1F600}""#),
        ("number", "1.25f"),
        ("flag", "true"),
    ]);
    let bindings = Bindings::parse(&result.parameters, &q, &values).unwrap();
    assert!(matches!(bindings.get("text"), Some(Value::String(value)) if value == "hello\n😀"));
    assert!(matches!(bindings.get("number"), Some(Value::Float(value)) if *value == 1.25));
    let mut bad = values.clone();
    bad[0].1 = "unquoted secret".into();
    assert!(Bindings::parse(&result.parameters, &q, &bad).is_err());
    for number in ["NaN", "inf", "-inf"] {
        let mut special = values.clone();
        special[1].1 = number.into();
        assert!(Bindings::parse(&result.parameters, &q, &special).is_ok());
    }
}

#[test]
fn nullable_parameter_comparison_does_not_become_a_literal_null_check() {
    let result = checked(
        "param x: Int?",
        "|> select { equal = .n == x, missing = x == null }",
    );
    let q = queries(&result);
    assert!(q[0].sql.contains("IS NULL"));
    assert!(q[0].sql.contains(" = CAST($la_x AS BIGINT)"));
    assert_eq!(
        result.plans[0].schema()[0].ty,
        la::ir::Type::Bool.nullable()
    );
}

#[test]
fn each_query_has_its_own_manifest_and_all_required_values_are_checked() {
    let result = check_source_quiet("param a: Int\nparam z: Int\ntype Row = { n: Int }\ntable<Row>(\"rows\") |> select { z = z }\ntable<Row>(\"rows\") |> select { a = a + a }").unwrap();
    let q = queries(&result);
    assert_eq!(q[0].parameters[0].name, "z");
    assert_eq!(q[1].parameters[0].name, "a");
    assert_eq!(q[1].parameters.len(), 1);
    assert!(Bindings::parse(&result.parameters, &q, &supplied(&[("z", "1")])).is_err());
    assert!(Bindings::parse(&result.parameters, &q, &supplied(&[("a", "2"), ("z", "1")])).is_ok());
}

#[test]
fn formatting_preserves_parameter_declarations() {
    let source = "param amount: Decimal(18,2)?\nparam name: String\n";
    assert_eq!(la::fmt::format_source(source).unwrap(), source);
}

#[test]
fn native_application_values_are_typed_and_checked_without_source_encoding() {
    let result = checked(
        "param count: Int\nparam text: String?\nparam amount: Decimal(10,2)",
        "|> select { count = count, text = text, amount = amount }",
    );
    let q = queries(&result);
    let values = || {
        vec![
            ("count".into(), Value::Int(3)),
            (
                "text".into(),
                Value::String("plain unquoted application text".into()),
            ),
            ("amount".into(), Value::Decimal("123.45".into())),
        ]
    };
    assert!(Bindings::from_values(&result.parameters, &q, values()).is_ok());
    let mut wrong = values();
    wrong[0].1 = Value::Float(3.0);
    assert!(Bindings::from_values(&result.parameters, &q, wrong).is_err());
    let mut wrong = values();
    wrong[2].1 = Value::Decimal("123.456".into());
    assert!(Bindings::from_values(&result.parameters, &q, wrong).is_err());
}

#[test]
fn replaced_sort_keys_do_not_leave_unused_sql_bindings_in_the_manifest() {
    let result = checked(
        "param discarded: Int",
        "|> order_by(.n + discarded) |> order_by(.n)",
    );
    let q = queries(&result);
    assert!(!q[0].sql.contains("$la_discarded"));
    assert!(q[0].parameters.is_empty());
    assert!(Bindings::parse(&result.parameters, &q, &[]).is_ok());
}

#[test]
fn pattern_bindings_shadow_external_parameters_in_guards_and_values() {
    let result = check_source_quiet("param value: Int\ntype Status = Pending | Paid { amount: Int }\ntype Row = { status: Status }\ntable<Row>(\"rows\") |> select { amount = match .status { Paid { amount: value } if value > 0 -> value, _ -> 0 } }").unwrap();
    assert!(queries(&result)[0].parameters.is_empty());
}

#[cfg(feature = "duckdb-backend")]
mod execution {
    use super::*;
    use la::backend::{Backend, duckdb::DuckDbBackend};

    fn backend() -> DuckDbBackend {
        let backend = DuckDbBackend::open(":memory:").unwrap();
        backend.run("CREATE TABLE rows(n BIGINT, amount DECIMAL(10,2), name VARCHAR); INSERT INTO rows VALUES (1, 100.25, 'one'), (2, 200.50, 'two')").unwrap();
        backend
    }

    #[test]
    fn one_template_can_run_with_multiple_values_without_changing_sql() {
        let backend = backend();
        let result = checked(
            "param x: Int",
            "|> filter(.n >= x) |> select { n = .n, repeated = x + x }",
        );
        backend.check_catalog(&result.plans).unwrap();
        backend.check_contracts(&result.plans).unwrap();
        let q = queries(&result);
        let before = q.clone();
        for (input, expected) in [("1", "2"), ("2", "4"), ("3", "n")] {
            let bindings =
                Bindings::parse(&result.parameters, &q, &supplied(&[("x", input)])).unwrap();
            let output = backend.run_query(&q[0], &bindings).unwrap();
            assert!(output.contains(expected), "{output}");
        }
        assert_eq!(q, before);
    }

    #[test]
    fn named_binding_uses_driver_order_not_sorted_manifest_order() {
        let backend = backend();
        let result = checked("param a: Int\nparam z: Int", "|> select { result = z - a }");
        let q = queries(&result);
        let b = Bindings::parse(
            &result.parameters,
            &q,
            &supplied(&[("a", "3"), ("z", "10")]),
        )
        .unwrap();
        assert!(backend.run_query(&q[0], &b).unwrap().contains("7"));
    }

    #[test]
    fn parameter_identity_is_case_sensitive_like_la_names() {
        let backend = backend();
        let result = checked(
            "param amount: Int\nparam Amount: Int",
            "|> select { value = amount - Amount }",
        );
        let q = queries(&result);
        let b = Bindings::parse(
            &result.parameters,
            &q,
            &supplied(&[("amount", "10"), ("Amount", "3")]),
        )
        .unwrap();
        let output = backend.run_query(&q[0], &b).unwrap();
        assert!(output.contains("7"), "{output}");
    }

    #[test]
    fn all_scalar_types_and_full_precision_decimals_execute_with_native_bindings() {
        let backend = backend();
        let result = checked(
            "param value: Decimal(38,18)\nparam number: Float\nparam flag: Bool\nparam n: Int",
            "|> select { value = value, number = number, flag = flag, n = n } |> limit(1)",
        );
        let q = queries(&result);
        let b = Bindings::from_values(
            &result.parameters,
            &q,
            vec![
                (
                    "value".into(),
                    Value::Decimal("12345678901234567890.123456789012345678".into()),
                ),
                ("number".into(), Value::Float(1.25)),
                ("flag".into(), Value::Bool(true)),
                ("n".into(), Value::Int(i64::MIN)),
            ],
        )
        .unwrap();
        let output = backend.run_query(&q[0], &b).unwrap();
        assert!(
            output.contains("12345678901234567890.123456789012345678"),
            "{output}"
        );
        assert!(
            output.contains("1.25")
                && output.contains("true")
                && output.contains("-9223372036854775808"),
            "{output}"
        );
    }

    #[test]
    fn relational_function_capture_and_nested_pipeline_preserve_parameters() {
        let backend = backend();
        let result = check_source_quiet("param threshold: Int\ntype Row = { n: Int }\nfn above(rows: Table<Row>) -> Table<Row> = rows |> filter(.n >= threshold)\ntable<Row>(\"rows\") |> above() |> limit(1) |> select { n = .n + threshold }").unwrap();
        let plan = backend.optimize_plan(&result.plans[0]).unwrap();
        let query = backend.compile_query(&plan).unwrap();
        let b = Bindings::parse(
            &result.parameters,
            std::slice::from_ref(&query),
            &supplied(&[("threshold", "2")]),
        )
        .unwrap();
        assert_eq!(query.parameters.len(), 1);
        assert!(backend.run_query(&query, &b).unwrap().contains("4"));
    }

    #[test]
    fn parameterized_execution_errors_do_not_echo_bound_values() {
        let backend = backend();
        let result = checked("param secret: Int", "|> select { value = .n + secret }");
        let q = queries(&result);
        let b = Bindings::parse(
            &result.parameters,
            &q,
            &supplied(&[("secret", "9223372036854775807")]),
        )
        .unwrap();
        let error = backend.run_query(&q[0], &b).unwrap_err();
        assert!(error.contains("bound values omitted"), "{error}");
        assert!(!error.contains("9223372036854775807"), "{error}");
    }

    #[test]
    fn strings_with_sql_syntax_are_data_and_not_sql() {
        let backend = backend();
        let result = checked(
            "param text: String",
            "|> select { text = text } |> limit(1)",
        );
        let q = queries(&result);
        let payload = "x'); DROP TABLE rows; -- café 😀";
        let values = supplied(&[("text", &format!("\"{payload}\""))]);
        let b = Bindings::parse(&result.parameters, &q, &values).unwrap();
        assert!(!q[0].sql.contains(payload));
        assert!(backend.run_query(&q[0], &b).unwrap().contains(payload));
        assert!(
            backend
                .run("SELECT count(*) FROM rows")
                .unwrap()
                .contains("2")
        );
    }

    #[test]
    fn decimal_and_null_values_round_trip_through_driver_binding() {
        let backend = backend();
        let result = checked(
            "param amount: Decimal(18,2)\nparam n: Int?",
            "|> select { amount = amount, n = n, equal = .n == n, missing = n == null } |> limit(1)",
        );
        let q = queries(&result);
        let b = Bindings::parse(
            &result.parameters,
            &q,
            &supplied(&[("amount", "1234567890123456.78"), ("n", "null")]),
        )
        .unwrap();
        let output = backend.run_query(&q[0], &b).unwrap();
        assert!(output.contains("1234567890123456.78"), "{output}");
        assert!(
            output.contains("NULL") && output.contains("true"),
            "{output}"
        );
    }

    #[test]
    fn bare_decimal_can_be_used_as_a_filter_without_values_at_compile_time() {
        let backend = backend();
        let result = checked("param minimum: Decimal", "|> filter(.amount >= minimum)");
        backend.check_contracts(&result.plans).unwrap();
        let q = queries(&result);
        let b =
            Bindings::parse(&result.parameters, &q, &supplied(&[("minimum", "150.00")])).unwrap();
        let output = backend.run_query(&q[0], &b).unwrap();
        assert!(
            output.contains("two") && !output.contains("one"),
            "{output}"
        );
    }

    #[test]
    fn decimal_filter_results_are_identical_for_integer_and_decimal_spellings() {
        let backend = backend();
        let result = checked("param minimum: Decimal", "|> filter(.amount >= minimum)");
        let q = queries(&result);
        let mut outputs = Vec::new();
        for value in ["150", "150.0", "150.00"] {
            let bindings =
                Bindings::parse(&result.parameters, &q, &supplied(&[("minimum", value)])).unwrap();
            outputs.push(backend.run_query(&q[0], &bindings).unwrap());
        }
        assert!(outputs[0].contains("two") && !outputs[0].contains("one"));
        assert!(outputs.windows(2).all(|pair| pair[0] == pair[1]));
    }

    #[test]
    fn int_parameter_comparison_with_decimal_column_preserves_exact_promotion() {
        let backend = backend();
        let result = checked("param minimum: Int", "|> filter(.amount >= minimum)");
        backend.check_contracts(&result.plans).unwrap();
        let q = queries(&result);
        assert_eq!(q[0].parameters[0].ty, la::ir::Type::Int);
        for (value, expected_names) in [
            ("100", vec!["one", "two"]),
            ("101", vec!["two"]),
            ("201", vec![]),
        ] {
            let bindings =
                Bindings::parse(&result.parameters, &q, &supplied(&[("minimum", value)])).unwrap();
            let output = backend.run_query(&q[0], &bindings).unwrap();
            for name in ["one", "two"] {
                assert_eq!(
                    output.contains(name),
                    expected_names.contains(&name),
                    "{value}: {output}"
                );
            }
        }
    }

    #[test]
    fn repl_bindings_are_separate_replaceable_and_checked_before_execution() {
        let mut session = la::repl::Session::new(backend());
        session
            .submit("param minimum: Int\ntype Row = { n: Int }\nlet rows = table<Row>(\"rows\")")
            .unwrap();
        assert!(
            session
                .submit("rows |> filter(.n >= minimum)")
                .unwrap_err()
                .contains("missing parameter")
        );
        assert!(
            session
                .set_parameter("minimum=secret")
                .unwrap_err()
                .contains("value omitted")
        );
        session.set_parameter("minimum=1").unwrap();
        assert_eq!(
            session
                .submit("rows |> filter(.n >= minimum)")
                .unwrap()
                .len(),
            1
        );
        session.set_parameter("minimum=2").unwrap();
        let outputs = session.submit("rows |> filter(.n >= minimum)").unwrap();
        assert!(!outputs[0].contains("│ 1"));
        session.unset_parameter("minimum");
        assert!(session.submit("rows |> filter(.n >= minimum)").is_err());
    }
}
