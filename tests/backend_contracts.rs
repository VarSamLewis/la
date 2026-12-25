use la::{
    backend::{
        capabilities::{BackendCapabilities as Caps, DecimalArithmetic},
        contracts::{DecimalShape, NumericCatalog, NumericDomain, check_contracts},
    },
    check::check_source,
    error::{ContractCode, ContractDiagnostic},
    ir::Relation,
};

fn plan(expression: &str) -> Relation {
    let source = format!(
        "type Row = {{ price: Decimal?, quantity: Decimal, n: Int }}\ntable<Row>(\"rows\") |> select {{ total = {expression} }}\n"
    );
    check_source(&source, |_| {}).unwrap().plans.remove(0)
}

fn integer_plan(step: &str) -> Relation {
    let source = format!("type Row = {{ n: Int }}\ntable<Row>(\"rows\") |> {step}\n");
    check_source(&source, |_| {}).unwrap().plans.remove(0)
}

fn check(plan: &Relation, caps: Caps) -> Result<(), Box<ContractDiagnostic>> {
    check_contracts(std::slice::from_ref(plan), caps, &NumericCatalog::default())
}

fn catalog(precision: u32, scale: u32) -> NumericCatalog {
    let mut catalog = NumericCatalog::default();
    for field in ["price", "quantity"] {
        catalog.insert(
            "t0",
            field,
            NumericDomain::Decimal(DecimalShape { precision, scale }),
        );
    }
    catalog
}

#[test]
fn limits_belong_to_backends_not_the_parser() {
    let p = plan("123456789012345678901234567890123456789.0");
    let error = check(&p, Caps::DUCKDB).unwrap_err();
    assert_eq!(error.code, ContractCode::DecimalPrecision);
    assert!(error.required.contains("Decimal(40, 1)"));
    assert!(check(&p, Caps::POSTGRESQL).is_ok());
    let error = la::sql::emit_sql(&p).unwrap_err();
    assert!(error.contains("E_DECIMAL_PRECISION"), "{error}");
}

#[test]
fn errors_explain_the_contract_limit_expression_and_remedy() {
    let p = plan(".price * .quantity");
    let error = check_contracts(&[p], Caps::DUCKDB, &catalog(21, 3)).unwrap_err();
    assert_eq!(error.code, ContractCode::DecimalPrecision);
    assert_eq!(error.backend, "DuckDB");
    assert_eq!(error.context, "query 1, select output `total`");
    assert_eq!(error.expression, "(t0.price * t0.quantity)");
    assert!(error.required.contains("Decimal(42, 6)"));
    let text = error.to_string();
    for expected in [
        "error[E_DECIMAL_PRECISION]",
        "maximum decimal precision is 38",
        "not proof that every value overflows",
        "to_float",
        "full inferred range",
    ] {
        assert!(text.contains(expected), "{text}");
    }
}

#[test]
fn precision_facts_survive_projection_join_filter_and_function_inlining() {
    let source = "fn multiply(a: Decimal?, b: Decimal) -> Decimal? = a * b\ntype Row = { price: Decimal?, quantity: Decimal }\nlet rows = table<Row>(\"rows\")\nrows |> left_join(rows, (l, r) -> l.quantity == r.quantity) |> select { p = l.price, q = l.quantity } |> filter(.p != null) |> select { total = multiply(.p, .q) }\n";
    let p = check_source(source, |_| {}).unwrap().plans.remove(0);
    let before = p.clone();
    let mut facts = NumericCatalog::default();
    for alias in ["l", "r"] {
        for name in ["price", "quantity"] {
            facts.insert(
                alias,
                name,
                NumericDomain::Decimal(DecimalShape {
                    precision: 21,
                    scale: 3,
                }),
            );
        }
    }
    let error = check_contracts(std::slice::from_ref(&p), Caps::DUCKDB, &facts).unwrap_err();
    assert!(error.required.contains("Decimal(42, 6)"), "{error}");
    assert_eq!(p, before); // target checking must never rewrite La's types
}

#[test]
fn scale_and_integer_capacity_are_independent_limits() {
    let mut caps = Caps::DUCKDB;
    caps.decimal.as_mut().unwrap().scale = 2;
    assert_eq!(
        check(&plan("0.001"), caps).unwrap_err().code,
        ContractCode::DecimalScale
    );
    caps.decimal.as_mut().unwrap().scale = 38;
    caps.decimal.as_mut().unwrap().integer_digits = 2;
    assert_eq!(
        check(&plan("123.0"), caps).unwrap_err().code,
        ContractCode::DecimalPrecision
    );
}

#[test]
fn sqlite_numeric_affinity_is_not_exact_decimal_support() {
    let error = check(&plan("coalesce(.price, 0.0)"), Caps::SQLITE).unwrap_err();
    assert_eq!(error.code, ContractCode::DecimalUnavailable);
    assert!(error.context.contains("column `price`"));
    assert!(error.help.contains("Float"));
    let error = check(&integer_plan("select { total = .n + 1 }"), Caps::SQLITE).unwrap_err();
    assert_eq!(error.code, ContractCode::IntegerSemantics);
}

#[test]
fn profiles_reject_native_semantics_until_an_adapter_can_preserve_them() {
    let division = integer_plan("select { total = .n / 2 }");
    assert!(check(&division, Caps::DUCKDB).is_ok());
    for caps in [
        Caps::POSTGRESQL,
        Caps::SQLITE,
        Caps::MYSQL,
        Caps::SQL_SERVER,
        Caps::BIGQUERY,
        Caps::SNOWFLAKE,
    ] {
        assert_eq!(
            check(&division, caps).unwrap_err().code,
            ContractCode::DivisionSemantics
        );
    }
    for caps in [
        Caps::MYSQL,
        Caps::SQL_SERVER,
        Caps::BIGQUERY,
        Caps::SNOWFLAKE,
    ] {
        assert_eq!(
            check(&plan(".price * .quantity"), caps).unwrap_err().code,
            ContractCode::DecimalRounding
        );
    }
    let avg = integer_plan("aggregate { total = avg(.n) }");
    assert!(check(&avg, Caps::BIGQUERY).is_ok());
    for caps in [
        Caps::POSTGRESQL,
        Caps::SQL_SERVER,
        Caps::MYSQL,
        Caps::SNOWFLAKE,
    ] {
        // Shared lowering now converts AVG inputs to Float64 before aggregation.
        assert!(check(&avg, caps).is_ok());
        assert!(
            check(
                &integer_plan("aggregate { total = avg(to_float(.n)) }"),
                caps
            )
            .is_ok()
        );
    }
}

#[test]
fn no_final_cast_or_coalesce_can_hide_an_unsupported_intermediate() {
    for expr in [
        ".price * .quantity",
        "to_float(.price * .quantity)",
        "coalesce(.price * .quantity, 0.0)",
    ] {
        let error = check_contracts(&[plan(expr)], Caps::DUCKDB, &catalog(21, 3)).unwrap_err();
        assert_eq!(error.code, ContractCode::DecimalPrecision);
    }
    assert!(
        check_contracts(
            &[plan("to_float(.price) * to_float(.quantity)")],
            Caps::DUCKDB,
            &catalog(21, 3)
        )
        .is_ok()
    );
    let literal_product =
        plan("0.000000000000000000000000000001 * 0.000000000000000000000000000001");
    assert_eq!(
        check(&literal_product, Caps::DUCKDB).unwrap_err().code,
        ContractCode::DecimalScale
    );
}

#[test]
fn unknown_bounds_do_not_invent_a_proof_of_safety_or_overflow() {
    let p = plan(".price * .quantity");
    assert!(check(&p, Caps::DUCKDB).is_ok()); // exact-or-error, p/s not known
    let mut caps = Caps::DUCKDB;
    caps.decimal_arithmetic = DecimalArithmetic::MayRound;
    assert_eq!(
        check(&p, caps).unwrap_err().code,
        ContractCode::DecimalRounding
    );
    let p = integer_plan("aggregate { total = sum(.n) }");
    assert!(check(&p, Caps::DUCKDB).is_ok()); // no fabricated row-count bound
    assert_eq!(
        check(&p, Caps::POSTGRESQL).unwrap_err().code,
        ContractCode::AggregateSemantics
    );
}

#[test]
fn float_special_values_and_nan_comparisons_are_not_assumed_portable() {
    let comparison = integer_plan("select { total = to_float(.n) == 1f }");
    assert!(check(&comparison, Caps::DUCKDB).is_ok());
    assert_eq!(
        check(&comparison, Caps::BIGQUERY).unwrap_err().code,
        ContractCode::FloatSemantics
    );
    let overflow_literal = integer_plan(&format!("select {{ total = {}f }}", "9".repeat(400)));
    assert_eq!(
        check(&overflow_literal, Caps::SQL_SERVER).unwrap_err().code,
        ContractCode::FloatSemantics
    );
}

#[test]
fn identical_aliases_in_separate_queries_do_not_share_catalog_facts() {
    let plans = [plan(".price * .quantity"), plan(".price * .quantity")];
    let mut facts = NumericCatalog::default();
    for (query, precision) in [(1, 18), (2, 21)] {
        for name in ["price", "quantity"] {
            facts.insert_for_query(
                query,
                "t0",
                name,
                NumericDomain::Decimal(DecimalShape {
                    precision,
                    scale: 3,
                }),
            );
        }
    }
    let error = check_contracts(&plans, Caps::DUCKDB, &facts).unwrap_err();
    assert_eq!(error.context, "query 2, select output `total`");
}

#[test]
fn comparisons_cannot_hide_a_lossy_common_decimal_range() {
    let mut facts = NumericCatalog::default();
    for (name, scale) in [("price", 0), ("quantity", 38)] {
        facts.insert(
            "t0",
            name,
            NumericDomain::Decimal(DecimalShape {
                precision: 38,
                scale,
            }),
        );
    }
    let error = check_contracts(&[plan(".price == .quantity")], Caps::DUCKDB, &facts).unwrap_err();
    assert_eq!(error.code, ContractCode::DecimalPrecision);
    assert!(error.required.contains("Decimal(76, 38)"), "{error}");
}

#[test]
fn variant_refinement_preserves_integer_range_metadata() {
    let source = "type Outcome = Some { n: Int } | Empty\ntype Row = { outcome: Outcome? }\ntable<Row>(\"rows\") |> select { total = match .outcome { Some { n } -> n + 0.0, _ -> 0.0 } }\n";
    let p = check_source(source, |_| {}).unwrap().plans.remove(0);
    let mut facts = NumericCatalog::default();
    facts.insert(
        "t0",
        "outcome_SOME_N",
        NumericDomain::Integer { digits: 39 },
    );
    let error = check_contracts(&[p], Caps::DUCKDB, &facts).unwrap_err();
    assert_eq!(error.code, ContractCode::IntegerRange);
    assert!(error.required.contains("signed 64-bit"), "{error}");
}

#[cfg(feature = "duckdb-backend")]
mod duckdb_tests {
    use super::*;
    use la::backend::{Backend, duckdb::DuckDbBackend};

    #[test]
    fn catalog_ranges_are_checked_without_reading_values() {
        let backend = DuckDbBackend::open(":memory:").unwrap();
        backend.run("CREATE VIEW rows AS SELECT CAST(error('must not execute') AS DECIMAL(21,3)) AS price, CAST(1 AS DECIMAL(21,3)) AS quantity, 1 AS n").unwrap();
        let p = plan(".price * .quantity");
        backend.check_catalog(std::slice::from_ref(&p)).unwrap();
        let error = backend
            .check_contracts(std::slice::from_ref(&p))
            .unwrap_err();
        assert!(error.contains("E_DECIMAL_PRECISION"), "{error}");
        assert!(!error.contains("must not execute"), "{error}");
        assert!(
            backend
                .emit_sql(&p)
                .unwrap_err()
                .contains("E_DECIMAL_PRECISION")
        );
    }

    #[test]
    fn native_and_flattened_adt_payloads_keep_catalog_precision() {
        let source = "type Payment = Card { amount: Decimal } | Cash\ntype Row = { payment: Payment? }\ntable<Row>(\"rows\") |> select { total = match .payment { Card { amount } -> amount * amount, Cash -> 0.0, null -> 0.0 } }\n";
        for native in [false, true] {
            let backend = DuckDbBackend::open(":memory:").unwrap();
            backend
                .run(if native {
                    "CREATE TABLE rows(payment STRUCT(tag VARCHAR, card_amount DECIMAL(21,3)))"
                } else {
                    "CREATE TABLE rows(payment_TAG VARCHAR, payment_CARD_AMOUNT DECIMAL(21,3))"
                })
                .unwrap();
            let p = check_source(source, |_| {}).unwrap().plans.remove(0);
            let p = backend.optimize_plan(&p).unwrap();
            let error = backend.check_contracts(&[p]).unwrap_err();
            assert!(error.contains("Decimal(42, 6)"), "{error}");
        }
    }

    #[test]
    fn catalog_mismatches_explain_why_a_float_cannot_be_decimal() {
        let backend = DuckDbBackend::open(":memory:").unwrap();
        backend
            .run("CREATE TABLE rows(price DOUBLE, quantity DECIMAL(18,3), n BIGINT)")
            .unwrap();
        let error = backend.check_catalog(&[plan(".price")]).unwrap_err();
        for expected in [
            "E_DECIMAL_CATALOG",
            "price",
            "DOUBLE",
            "previously lost precision",
            "Float",
        ] {
            assert!(error.contains(expected), "{error}");
        }
    }

    #[test]
    fn repl_rejects_contract_violations_before_executing_queries() {
        let backend = DuckDbBackend::open(":memory:").unwrap();
        backend
            .run("CREATE TABLE rows(price DECIMAL(21,3), quantity DECIMAL(21,3), n BIGINT)")
            .unwrap();
        let mut session = la::repl::Session::new(backend);
        session
            .submit("type Row = { price: Decimal, quantity: Decimal, n: Int }\n")
            .unwrap();
        let error = session
            .submit("table<Row>(\"rows\") |> select { total = .price * .quantity }\n")
            .unwrap_err();
        assert!(error.contains("[backend contracts]"), "{error}");
        assert!(error.contains("E_DECIMAL_PRECISION"), "{error}");
        assert!(session.submit("table<Row>(\"rows\") |> select { total = to_float(.price) * to_float(.quantity) }\n").is_ok());
    }

    #[test]
    fn compile_and_run_report_contract_errors_before_sql_emission() {
        let unique = format!(
            "la-contract-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let source_path = std::env::temp_dir().join(format!("{unique}.la"));
        let db_path = std::env::temp_dir().join(format!("{unique}.duckdb"));
        std::fs::write(&source_path, "type Row = { price: Decimal, quantity: Decimal }\ntable<Row>(\"rows\") |> select { total = .price * .quantity }\n").unwrap();
        let backend = DuckDbBackend::open(db_path.to_str().unwrap()).unwrap();
        backend
            .run("CREATE TABLE rows(price DECIMAL(21,3), quantity DECIMAL(21,3))")
            .unwrap();
        drop(backend);
        for command in ["compile", "run"] {
            let output = std::process::Command::new(env!("CARGO_BIN_EXE_la"))
                .arg(command)
                .arg("--db")
                .arg(&db_path)
                .arg(&source_path)
                .output()
                .unwrap();
            assert_eq!(output.status.code(), Some(1));
            let stderr = String::from_utf8_lossy(&output.stderr);
            for expected in [
                "E_DECIMAL_PRECISION",
                "query 1, select output `total`",
                "Decimal(42, 6)",
                "maximum decimal precision is 38",
                "to_float",
            ] {
                assert!(stderr.contains(expected), "{stderr}");
            }
            let stdout = String::from_utf8_lossy(&output.stdout);
            assert!(!stdout.contains("SQL emission"), "{stdout}");
            assert!(!stdout.contains("Execution"), "{stdout}");
        }
        assert!(
            !std::path::Path::new("target")
                .join(format!("{unique}.sql"))
                .exists()
        );
        std::fs::remove_file(source_path).unwrap();
        std::fs::remove_file(db_path).unwrap();
    }
}
