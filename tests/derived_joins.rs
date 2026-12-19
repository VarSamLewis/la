use la::{check::check_source, ir, sql::emit_sql};

fn plan(left: &str, right: &str, join: &str, tail: &str) -> ir::Relation {
    let source = format!(
        "type Row = {{ id: Int, v: Int }}\nlet a = table<Row>(\"left_rows\") {left}\nlet b = table<Row>(\"right_rows\") {right}\na |> {join}(b, (l, r) -> l.id == r.id) {tail}\n"
    );
    let p = check_source(&source, |_| {}).unwrap().plans.remove(0);
    la::validate::validate_plan(&p).unwrap();
    p
}

#[test]
fn transformed_join_inputs_keep_types_and_left_join_nullability() {
    let p = plan(
        "|> filter(.v > 10) |> order_by(desc(.v)) |> limit(2)",
        "|> select { id = .id, v = .v + 1 }",
        "left_join",
        "|> select { id = l.id, lv = l.v, rv = r.v }",
    );
    assert_eq!(
        p.schema().iter().map(|f| f.ty.clone()).collect::<Vec<_>>(),
        vec![ir::Type::Int, ir::Type::Int, ir::Type::Int.nullable()]
    );
    let sql = emit_sql(&p).unwrap();
    assert!(sql.contains(") l") && sql.contains(") r"), "{sql}");
    assert!(sql.contains("LIMIT 2"), "{sql}");
    let outer = sql.rsplit_once("\n) ").unwrap().1;
    assert!(
        !outer.contains("ORDER BY"),
        "join must clear ordering: {sql}"
    );
}

#[test]
fn ambiguous_derived_outputs_and_duplicate_lambda_aliases_are_rejected() {
    let prefix = "type Row = { id: Int }\nlet rows = table<Row>(\"rows\")\n";
    for aliases in ["(x, x)", "(x, X)"] {
        let error = check_source(
            &format!("{prefix}rows |> inner_join(rows, {aliases} -> true)\n"),
            |_| {},
        )
        .unwrap_err();
        assert!(error.contains("distinct aliases"), "{error}");
    }
    let error = check_source(&format!("{prefix}let joined = rows |> inner_join(rows, (l, r) -> l.id == r.id)\njoined |> inner_join(rows, (a, b) -> a.id == b.id)\n"), |_| {}).unwrap_err();
    assert!(
        error.contains("duplicate output column") && error.contains("project"),
        "{error}"
    );
}

#[cfg(feature = "duckdb-backend")]
mod execution {
    use super::*;
    use duckdb::Connection;

    fn connection() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("CREATE TABLE left_rows(id INTEGER, v INTEGER); CREATE TABLE right_rows(id SMALLINT, v BIGINT); INSERT INTO left_rows VALUES (1,10), (2,20), (3,30), (4,40); INSERT INTO right_rows VALUES (1,100), (2,200), (2,201), (3,300), (5,500)").unwrap();
        conn
    }

    fn results(conn: &Connection, p: &ir::Relation) -> Vec<(i64, Option<i64>)> {
        let sql = emit_sql(p).unwrap();
        conn.prepare(&sql)
            .unwrap()
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap()
    }

    #[test]
    fn filters_projections_and_maps_work_on_both_sides() {
        let p = plan(
            "|> filter(.id >= 2) |> select { id = .id + 10, v = .v }",
            "|> filter(.v >= 200) |> map(x -> { id = x.id + 10, v = x.v })",
            "inner_join",
            "|> select { id = l.id, v = r.v } |> order_by(.id, .v)",
        );
        assert_eq!(
            results(&connection(), &p),
            vec![(12, Some(200)), (12, Some(201)), (13, Some(300))]
        );
    }

    #[test]
    fn ordered_limits_select_rows_before_joining_and_left_join_extends_nulls() {
        let p = plan(
            "|> order_by(desc(.v)) |> limit(2) |> select { id = .id, v = .v }",
            "|> order_by(desc(.v)) |> limit(3)",
            "left_join",
            "|> select { id = l.id, v = r.v } |> order_by(.id)",
        );
        assert_eq!(results(&connection(), &p), vec![(3, Some(300)), (4, None)]);
        let p = plan(
            "|> order_by(desc(.v)) |> limit(2)",
            "|> order_by(desc(.v)) |> limit(3)",
            "inner_join",
            "|> select { id = l.id, v = r.v } |> order_by(.id)",
        );
        assert_eq!(results(&connection(), &p), vec![(3, Some(300))]);
    }

    #[test]
    fn aggregate_and_distinct_inputs_are_subqueries_not_flattened_into_join() {
        let p = plan(
            "|> select { id = .id } |> distinct()",
            "|> group_by(.id) |> aggregate { v = sum(.v) }",
            "inner_join",
            "|> select { id = l.id, v = r.v } |> order_by(.id)",
        );
        assert_eq!(
            results(&connection(), &p),
            vec![(1, Some(100)), (2, Some(401)), (3, Some(300))]
        );
    }

    #[test]
    fn reused_derived_bindings_and_nested_joins_do_not_capture_inner_aliases() {
        let source = "type Row = { id: Int, v: Int }\nlet rows = table<Row>(\"left_rows\") |> filter(.v >= 20) |> order_by(desc(.id)) |> limit(2)\nlet joined = rows |> inner_join(rows, (l, r) -> l.id == r.id) |> select { id = l.id, v = r.v }\njoined |> inner_join(rows, (l, r) -> l.id == r.id) |> select { id = l.id, v = r.v } |> order_by(.id)\n";
        let p = check_source(source, |_| {}).unwrap().plans.remove(0);
        la::validate::validate_plan(&p).unwrap();
        assert_eq!(
            results(&connection(), &p),
            vec![(3, Some(30)), (4, Some(40))]
        );
    }

    #[test]
    fn derived_native_adt_inputs_keep_paths_and_nullable_join_results() {
        use la::backend::{Backend, duckdb::DuckDbBackend};
        let backend = DuckDbBackend::open_with_native_adts(":memory:").unwrap();
        backend.run("CREATE TABLE rows(id INTEGER, value STRUCT(tag VARCHAR, present_n SMALLINT)); INSERT INTO rows VALUES (1, {'tag':'Present', 'present_n':42}), (2, {'tag':'Missing', 'present_n':NULL})").unwrap();
        let source = "type Value = Present { n: Int } | Missing\ntype Row = { id: Int, value: Value }\nlet rows = table<Row>(\"rows\") |> filter(.id > 0) |> order_by(.id) |> limit(2)\nrows |> left_join(rows, (l, r) -> l.id == r.id + 1) |> select { id = l.id, n = match r.value { Present { n } -> n, Missing -> 0, null -> -1 } } |> order_by(.id)\n";
        let p = check_source(source, |_| {}).unwrap().plans.remove(0);
        let p = backend.optimize_plan(&p).unwrap();
        let output = backend.run(&backend.emit_sql(&p).unwrap()).unwrap();
        assert!(output.contains("42") && output.contains("-1"), "{output}");
    }
}
