use la::{check::check_source, ir, sql::emit_sql};

fn plan(steps: &str) -> ir::Relation {
    check_source(
        &format!(
            "type Row = {{ id: Int, score: Int?, keep: Bool }}\ntable<Row>(\"rows\") {steps}\n"
        ),
        |_| {},
    )
    .unwrap()
    .plans
    .remove(0)
}

#[test]
fn preserved_order_is_explicit_at_the_outer_scope() {
    for steps in [
        "|> order_by(.score, .id) |> select { id = .id }",
        "|> order_by(.score, .id) |> filter(.keep)",
        "|> order_by(.score, .id) |> select { id = .id } |> filter(.id > 0) |> limit(2)",
        "|> order_by(.score, .id) |> limit(3) |> limit(2)",
    ] {
        let p = plan(steps);
        la::validate::validate_plan(&p).unwrap();
        let sql = emit_sql(&p).unwrap();
        let outer = sql.rsplit_once("\n) ").unwrap().1;
        assert!(
            outer.contains("\nORDER BY ") && outer.contains("NULLS LAST"),
            "{sql}"
        );
        assert!(sql.contains("__la_order_"), "{sql}");
        assert!(
            !p.schema()
                .iter()
                .any(|field| field.name.starts_with("__la_order_"))
        );
    }
}

#[test]
fn ordering_is_cleared_by_set_operations_and_replaced_by_sort() {
    for steps in [
        "|> order_by(.score) |> distinct()",
        "|> order_by(.score) |> aggregate { n = count() }",
        "|> order_by(.score) |> group_by(.keep) |> aggregate { n = count() }",
    ] {
        let sql = emit_sql(&plan(steps)).unwrap();
        let outer = sql.rsplit_once("\n) ").unwrap().1;
        assert!(!outer.contains("ORDER BY"), "{sql}");
    }
    let sql = emit_sql(&plan("|> order_by(.score) |> order_by(desc(.id))")).unwrap();
    let ordering = sql.rsplit_once("ORDER BY ").unwrap().1;
    assert!(
        ordering.contains(".id") && ordering.contains("DESC NULLS LAST"),
        "{sql}"
    );
    assert!(!ordering.contains(".score"), "{sql}");

    // Source lowering currently only aliases scan join inputs. Exercise the
    // general typed IR contract for an ordered/limited join input directly.
    let source = "type Row = { id: Int }\nlet rows = table<Row>(\"rows\")\nrows |> inner_join(rows, (l, r) -> l.id == r.id) |> select { id = l.id }\n";
    let mut p = check_source(source, |_| {}).unwrap().plans.remove(0);
    let ir::Relation::Project { input, .. } = &mut p else {
        panic!()
    };
    let ir::Relation::Join { left, .. } = input.as_mut() else {
        panic!()
    };
    let schema = left.schema().to_vec();
    let key = ir::SortKey {
        expr: ir::Expr::Column {
            relation: schema[0].relation.clone(),
            name: "id".into(),
        },
        direction: ir::SortDirection::Asc,
    };
    **left = ir::Relation::Limit {
        input: Box::new(ir::Relation::Sort {
            input: left.clone(),
            keys: vec![key],
            schema: schema.clone(),
        }),
        count: 2,
        schema,
    };
    la::validate::validate_plan(&p).unwrap();
    let sql = emit_sql(&p).unwrap();
    let outer = sql.rsplit_once("\n) ").unwrap().1;
    assert!(!outer.contains("ORDER BY"), "{sql}");
    assert!(sql.contains("LIMIT 2"), "{sql}");
}

#[cfg(feature = "duckdb-backend")]
mod execution {
    use super::*;
    use duckdb::Connection;

    fn connection() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("CREATE TABLE rows(id INTEGER, score INTEGER, keep BOOLEAN); INSERT INTO rows VALUES (1, 30, true), (2, NULL, true), (3, 10, false), (4, 20, true), (5, 20, true)").unwrap();
        // Prove that emitted semantics do not inherit session NULL defaults.
        conn.execute_batch("SET default_null_order = 'NULLS_FIRST'")
            .unwrap();
        conn
    }

    fn ids(conn: &Connection, steps: &str) -> Vec<i64> {
        let sql = emit_sql(&plan(steps)).unwrap();
        let mut stmt = conn.prepare(&sql).unwrap();
        assert_eq!(stmt.column_count(), 1, "hidden keys leaked: {sql}");
        stmt.query_map([], |row| row.get(0))
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap()
    }

    #[test]
    fn projections_maps_and_filters_preserve_dropped_and_transformed_keys() {
        let conn = connection();
        assert_eq!(
            ids(&conn, "|> order_by(.score, .id) |> select { id = .id }"),
            vec![3, 4, 5, 1, 2]
        );
        assert_eq!(
            ids(
                &conn,
                "|> order_by(.score, .id) |> filter(.keep) |> select { id = .id }"
            ),
            vec![4, 5, 1, 2]
        );
        assert_eq!(
            ids(
                &conn,
                "|> order_by(.score, .id) |> select { id = .id } |> filter(.id != 4) |> select { id = 0 - .id }"
            ),
            vec![-3, -5, -1, -2]
        );
        assert_eq!(
            ids(
                &conn,
                "|> order_by(.score, .id) |> map(r -> { id = 0 - r.id })"
            ),
            vec![-3, -4, -5, -1, -2]
        );
        assert_eq!(
            ids(
                &conn,
                "|> order_by(0 - .score, .id) |> select { id = .id } |> select { id = .id + 10 }"
            ),
            vec![11, 14, 15, 13, 12]
        );
    }

    #[test]
    fn limits_use_preserved_order_without_moving_filters_across_them() {
        let conn = connection();
        assert_eq!(
            ids(
                &conn,
                "|> order_by(.score, .id) |> select { id = .id } |> limit(3) |> filter(.id != 4) |> limit(1)"
            ),
            vec![3]
        );
        assert_eq!(
            ids(
                &conn,
                "|> order_by(.score, .id) |> limit(3) |> filter(.keep) |> select { id = .id }"
            ),
            vec![4, 5]
        );
        assert_eq!(
            ids(
                &conn,
                "|> order_by(.score, .id) |> limit(4) |> limit(2) |> select { id = .id }"
            ),
            vec![3, 4]
        );
        assert_eq!(
            ids(
                &conn,
                "|> order_by(.score, .id) |> select { id = .id } |> filter(.id < 0) |> limit(1)"
            ),
            Vec::<i64>::new()
        );
    }

    #[test]
    fn nulls_are_last_in_both_directions_and_new_sort_replaces_old_order() {
        let conn = connection();
        assert_eq!(
            ids(
                &conn,
                "|> order_by(desc(.score), .id) |> select { id = .id }"
            ),
            vec![1, 4, 5, 3, 2]
        );
        assert_eq!(
            ids(
                &conn,
                "|> order_by(.score) |> select { id = .id } |> order_by(desc(.id))"
            ),
            vec![5, 4, 3, 2, 1]
        );
        assert_eq!(
            ids(
                &conn,
                "|> order_by(.score, .id) |> limit(3) |> order_by(desc(.id)) |> select { id = .id }"
            ),
            vec![5, 4, 3]
        );
    }

    #[test]
    fn distinct_ignores_hidden_keys_and_names_cannot_collide() {
        let conn = connection();
        let sql = emit_sql(&plan(
            "|> order_by(.id) |> select { score = .score } |> distinct() |> order_by(.score)",
        ))
        .unwrap();
        let mut stmt = conn.prepare(&sql).unwrap();
        assert_eq!(stmt.column_count(), 1);
        let scores = stmt
            .query_map([], |row| row.get::<_, Option<i64>>(0))
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        assert_eq!(scores, vec![Some(10), Some(20), Some(30), None]);
        assert_eq!(
            ids(
                &conn,
                "|> select { __LA_ORDER_0 = .id, score = .score } |> order_by(.score, .__LA_ORDER_0) |> select { id = .__LA_ORDER_0 } |> filter(.id > 0)"
            ),
            vec![3, 4, 5, 1, 2]
        );
    }
}
