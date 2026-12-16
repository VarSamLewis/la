use la::{check::check_source, ir::Type, sql::emit_sql};

fn plan(source: &str) -> la::ir::Relation {
    check_source(source, |_| {}).unwrap().plans.remove(0)
}

const DECLARATIONS: &str = "type Outcome = Success { value: Int } | Failure { reason: String }\ntype Row = { outcome: Outcome? }\n";

fn source(arms: &str) -> String {
    format!(
        "{DECLARATIONS}table<Row>(\"rows\") |> select {{ result = match .outcome {{ {arms} }} }}\n"
    )
}

#[test]
fn null_patterns_and_wildcards_cover_nullable_adts() {
    for arms in [
        "Success { value } -> value, Failure { reason } -> 0, null -> -1",
        "null -> -1, Success { value } -> value, Failure { reason } -> 0",
        "Success { value } -> value, Failure { reason } -> 0, _ -> -1",
        "null if false -> -2, Success { value } -> value, Failure { reason } -> 0, _ -> -1",
    ] {
        let p = plan(&source(arms));
        assert_eq!(p.schema()[0].ty, Type::Int);
        assert!(emit_sql(&p).unwrap().contains("CASE"));
    }
}

#[test]
fn nullable_matches_reject_missing_or_unreachable_cases() {
    for (arms, expected) in [
        (
            "Success { value } -> value, Failure { reason } -> 0",
            "missing: null",
        ),
        (
            "null if true -> -1, Success { value } -> value, Failure { reason } -> 0",
            "missing: null",
        ),
        ("null -> -1, null -> -2, _ -> 0", "duplicate null"),
        ("_ -> 0, null -> -1", "unreachable match arm"),
        ("null -> -1, Success { value } -> value", "missing: Failure"),
    ] {
        let error = check_source(&source(arms), |_| {}).unwrap_err();
        assert!(error.contains(expected), "{error}");
    }
    let non_null = source("null -> -1, _ -> 0").replace("outcome: Outcome?", "outcome: Outcome");
    let error = check_source(&non_null, |_| {}).unwrap_err();
    assert!(
        error.contains("null pattern requires a nullable ADT"),
        "{error}"
    );
}

#[test]
fn variant_bindings_remove_only_enclosing_nullability() {
    let source = "fn increment(n: Int) -> Int = n + 1\ntype Outcome = Success { required: Int, optional: Int? } | Failure\ntype Row = { outcome: Outcome? }\ntable<Row>(\"rows\") |> select { a = match .outcome { Success { required } -> increment(required), Failure -> 0, null -> -1 }, b = match .outcome { Success { optional } -> optional, _ -> 0 } }\n";
    let p = plan(source);
    assert_eq!(p.schema()[0].ty, Type::Int);
    assert_eq!(p.schema()[1].ty, Type::Int.nullable());
    let invalid = source.replace(
        "optional } -> optional",
        "optional } -> increment(optional)",
    );
    assert!(check_source(&invalid, |_| {}).is_err());
}

#[test]
fn nullable_nested_adts_can_be_matched_inside_variant_arms() {
    let source = "type Inner = Some { value: Int } | Empty\ntype Outer = Wrapped { inner: Inner? } | Other\ntype Row = { outer: Outer? }\ntable<Row>(\"rows\") |> select { result = match .outer { Wrapped { inner } -> match inner { Some { value } -> value, Empty -> 0, null -> -1 }, Other -> -2, null -> -3 } }\n";
    assert_eq!(plan(source).schema()[0].ty, Type::Int);
    let aliased = source
        .replace("type Outer =", "type MaybeInner = Inner?\ntype Outer =")
        .replace("inner: Inner?", "inner: MaybeInner")
        .replace("type Row =", "type MaybeOuter = Outer?\ntype Row =")
        .replace("outer: Outer?", "outer: MaybeOuter");
    assert_eq!(plan(&aliased).schema()[0].ty, Type::Int);
}

#[test]
fn nullable_enum_only_adts_require_null_coverage() {
    let query = "type Status = Open | Closed\ntype Row = { status: Status? }\ntable<Row>(\"rows\") |> select { value = match .status { Open -> 1, Closed -> 2, null -> 0 } }\n";
    assert_eq!(plan(query).schema()[0].ty, Type::Int);
    let error = check_source(&query.replace(", null -> 0", ""), |_| {}).unwrap_err();
    assert!(error.contains("missing: null"), "{error}");
}

#[cfg(feature = "duckdb-backend")]
mod execution {
    use super::*;
    use la::backend::{Backend, duckdb::DuckDbBackend};

    fn values(result: &str) -> Vec<i64> {
        let mut values: Vec<_> = result
            .lines()
            .filter_map(|line| {
                line.strip_prefix('│')?
                    .strip_suffix('│')?
                    .trim()
                    .parse()
                    .ok()
            })
            .collect();
        values.sort();
        values
    }

    fn execute(source: &str, setup: &str, native: bool) -> Result<String, String> {
        let backend = if native {
            DuckDbBackend::open_with_native_adts(":memory:")
        } else {
            DuckDbBackend::open(":memory:")
        }
        .unwrap();
        backend.run(setup).unwrap();
        let p = backend.optimize_plan(&plan(source)).unwrap();
        backend.check_catalog(std::slice::from_ref(&p)).unwrap();
        backend.run(&emit_sql(&p).unwrap())
    }

    #[test]
    fn flattened_and_native_nullable_values_match_identically() {
        let query = source("Success { value } -> value, Failure { reason } -> 0, null -> -1");
        let flat = execute(&query, "CREATE TABLE rows(outcome_TAG VARCHAR, outcome_SUCCESS_VALUE INTEGER, outcome_FAILURE_REASON VARCHAR); INSERT INTO rows VALUES (NULL, NULL, NULL), ('Success', 42, NULL), ('Failure', NULL, 'bad');", false).unwrap();
        let native = execute(&query, "CREATE TABLE rows(outcome STRUCT(tag VARCHAR, success_value INTEGER, failure_reason VARCHAR)); INSERT INTO rows VALUES (NULL), ({'tag': NULL, 'success_value': NULL, 'failure_reason': NULL}), ({'tag': 'Success', 'success_value': 42, 'failure_reason': NULL}), ({'tag': 'Failure', 'success_value': NULL, 'failure_reason': 'bad'});", true).unwrap();
        assert_eq!(values(&flat), vec![-1, 0, 42]);
        assert_eq!(values(&native), vec![-1, -1, 0, 42]);
    }

    #[test]
    fn null_and_wildcard_arms_do_not_hide_malformed_nullable_adts() {
        for arms in ["null -> -1, _ -> 0", "_ -> 0"] {
            for values in [
                "(NULL, 1, NULL)",
                "('Unknown', NULL, NULL)",
                "('Success', NULL, NULL)",
                "('Success', 1, 'inactive')",
            ] {
                let result = execute(
                    &source(arms),
                    &format!(
                        "CREATE TABLE rows(outcome_TAG VARCHAR, outcome_SUCCESS_VALUE INTEGER, outcome_FAILURE_REASON VARCHAR); INSERT INTO rows VALUES {values}"
                    ),
                    false,
                );
                assert!(result.is_err(), "{arms}: {values}: {result:?}");
                let error = result.unwrap_err();
                assert!(error.contains("invalid ADT value"), "{values}: {error}");
            }
            for value in [
                "{'tag': NULL, 'success_value': 1, 'failure_reason': NULL}",
                "{'tag': 'Unknown', 'success_value': NULL, 'failure_reason': NULL}",
                "{'tag': 'Success', 'success_value': NULL, 'failure_reason': NULL}",
                "{'tag': 'Success', 'success_value': 1, 'failure_reason': 'inactive'}",
            ] {
                let error = execute(&source(arms), &format!("CREATE TABLE rows(outcome STRUCT(tag VARCHAR, success_value INTEGER, failure_reason VARCHAR)); INSERT INTO rows VALUES ({value})"), true).unwrap_err();
                assert!(error.contains("invalid ADT value"), "{value}: {error}");
            }
        }
    }

    #[test]
    fn left_join_null_extension_can_be_matched_without_nullable_payload_leaks() {
        let query = "fn increment(n: Int) -> Int = n + 1\ntype Key = { id: Int }\ntype Outcome = Success { value: Int } | Failure { reason: String }\ntype Data = { id: Int, outcome: Outcome }\ntable<Key>(\"keys\") |> left_join(table<Data>(\"data\"), (k, d) -> k.id == d.id) |> select { result = match d.outcome { Success { value } -> increment(value), Failure { reason } -> 0, null -> -1 } }\n";
        for (native, table, values) in [
            (
                false,
                "outcome_TAG VARCHAR, outcome_SUCCESS_VALUE INTEGER, outcome_FAILURE_REASON VARCHAR",
                "(1, 'Success', 9, NULL)",
            ),
            (
                true,
                "outcome STRUCT(tag VARCHAR, success_value INTEGER, failure_reason VARCHAR)",
                "(1, {'tag': 'Success', 'success_value': 9, 'failure_reason': NULL})",
            ),
        ] {
            let result = execute(query, &format!("CREATE TABLE keys(id INTEGER); INSERT INTO keys VALUES (1), (2); CREATE TABLE data(id INTEGER, {table}); INSERT INTO data VALUES {values}"), native).unwrap();
            assert_eq!(self::values(&result), vec![-1, 10]);
        }
    }

    #[test]
    fn nested_optional_values_and_nullable_scalar_payloads_are_valid() {
        let query = "type Inner = Some { value: Int? } | Empty\ntype Outer = Wrapped { inner: Inner? } | Other\ntype Row = { outer: Outer? }\ntable<Row>(\"rows\") |> select { result = match .outer { Wrapped { inner } -> match inner { Some { value } -> coalesce(value, 7), Empty -> 0, null -> -1 }, Other -> -2, null -> -3 } }\n";
        let result = execute(query, "CREATE TABLE rows(outer_TAG VARCHAR, outer_WRAPPED_INNER_TAG VARCHAR, outer_WRAPPED_INNER_SOME_VALUE INTEGER); INSERT INTO rows VALUES (NULL, NULL, NULL), ('Wrapped', NULL, NULL), ('Wrapped', 'Some', NULL), ('Wrapped', 'Some', 42), ('Wrapped', 'Empty', NULL), ('Other', NULL, NULL)", false).unwrap();
        assert_eq!(values(&result), vec![-3, -2, -1, 0, 7, 42]);
        let error = execute(query, "CREATE TABLE rows(outer_TAG VARCHAR, outer_WRAPPED_INNER_TAG VARCHAR, outer_WRAPPED_INNER_SOME_VALUE INTEGER); INSERT INTO rows VALUES ('Wrapped', NULL, 1)", false).unwrap_err();
        assert!(error.contains("invalid ADT value"), "{error}");
        let result = execute(&query.replace("outer", "item"), "CREATE TABLE rows(item STRUCT(tag VARCHAR, wrapped_inner_tag VARCHAR, wrapped_inner_some_value INTEGER)); INSERT INTO rows VALUES (NULL), ({'tag': 'Wrapped', 'wrapped_inner_tag': NULL, 'wrapped_inner_some_value': NULL}), ({'tag': 'Wrapped', 'wrapped_inner_tag': 'Some', 'wrapped_inner_some_value': NULL}), ({'tag': 'Wrapped', 'wrapped_inner_tag': 'Some', 'wrapped_inner_some_value': 42}), ({'tag': 'Wrapped', 'wrapped_inner_tag': 'Empty', 'wrapped_inner_some_value': NULL}), ({'tag': 'Other', 'wrapped_inner_tag': NULL, 'wrapped_inner_some_value': NULL})", true).unwrap();
        assert_eq!(values(&result), vec![-3, -2, -1, 0, 7, 42]);
    }

    #[test]
    fn required_nested_values_cannot_be_missing_in_a_present_variant() {
        let query = "type Inner = Some { value: Int } | Empty\ntype Outer = Wrapped { inner: Inner } | Other\ntype Row = { outer: Outer? }\ntable<Row>(\"rows\") |> select { result = match .outer { null -> -1, _ -> 0 } }\n";
        let error = execute(query, "CREATE TABLE rows(outer_TAG VARCHAR, outer_WRAPPED_INNER_TAG VARCHAR, outer_WRAPPED_INNER_SOME_VALUE INTEGER); INSERT INTO rows VALUES ('Wrapped', NULL, NULL)", false).unwrap_err();
        assert!(error.contains("invalid ADT value"), "{error}");
    }

    #[test]
    fn null_guards_and_wildcard_fallback_execute_in_source_order() {
        let query = source(
            "null if false -> -2, Success { value } if value > 0 -> value, Failure { reason } -> 0, _ -> -1",
        );
        let result = execute(&query, "CREATE TABLE rows(outcome_TAG VARCHAR, outcome_SUCCESS_VALUE INTEGER, outcome_FAILURE_REASON VARCHAR); INSERT INTO rows VALUES (NULL, NULL, NULL), ('Success', 0, NULL), ('Success', 3, NULL)", false).unwrap();
        assert_eq!(values(&result), vec![-1, -1, 3]);
    }

    #[test]
    fn missing_adt_validation_ignores_unrelated_columns_with_a_shared_prefix() {
        let query = source("null -> -1, _ -> 0").replace(
            "outcome: Outcome?",
            "outcome: Outcome?, outcome_summary: Int",
        );
        let result = execute(&query, "CREATE TABLE rows(outcome_TAG VARCHAR, outcome_SUCCESS_VALUE INTEGER, outcome_FAILURE_REASON VARCHAR, outcome_summary INTEGER); INSERT INTO rows VALUES (NULL, NULL, NULL, 99)", false).unwrap();
        assert_eq!(values(&result), vec![-1]);
    }
}
