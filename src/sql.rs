//! SQL generation for the v0 La compiler.
//!
//! This module emits DuckDB-compatible SQL from the typed relational IR.
//! It is intentionally small and focused on the v0 query shape.

use crate::ir;

/// Emit a SQL query string for a relational IR node.
pub fn emit_sql(relation: &ir::Relation) -> Result<String, String> {
    match relation {
        ir::Relation::Aggregate { .. } => emit_aggregate(relation),
        ir::Relation::Scan { .. } | ir::Relation::Join { .. } => {
            // For non-aggregate relations, emit a simple SELECT * FROM <source>.
            let source = emit_relation_source(relation)?;
            Ok(format!("SELECT *\nFROM {source};"))
        }
    }
}

/// Emit an Aggregate relation as a SELECT/GROUP BY query.
fn emit_aggregate(relation: &ir::Relation) -> Result<String, String> {
    let ir::Relation::Aggregate {
        input,
        keys,
        aggregates,
        ..
    } = relation
    else {
        return Err("expected aggregate relation".to_string());
    };

    if aggregates.is_empty() && keys.is_empty() {
        return Err("aggregate has no keys or aggregates".to_string());
    }

    // Build SELECT list: group keys first, then aggregate expressions.
    let mut select_items: Vec<String> = Vec::new();
    for key in keys {
        select_items.push(emit_expr(&key.expr)?);
    }
    for agg in aggregates {
        let expr = emit_expr(&agg.expr)?;
        select_items.push(format!("{expr} AS {}", agg.name));
    }

    // Build FROM/JOIN source from the input relation.
    let source = emit_relation_source(input)?;

    let mut sql = String::new();
    sql.push_str("SELECT\n");
    for (i, item) in select_items.iter().enumerate() {
        sql.push_str("    ");
        sql.push_str(item);
        if i + 1 < select_items.len() {
            sql.push(',');
        }
        sql.push('\n');
    }
    sql.push_str("FROM ");
    sql.push_str(&source);

    // Emit GROUP BY if there are group keys.
    if !keys.is_empty() {
        sql.push_str("\nGROUP BY ");
        let group_items: Vec<String> = keys
            .iter()
            .map(|k| emit_expr(&k.expr))
            .collect::<Result<_, _>>()?;
        sql.push_str(&group_items.join(", "));
    }

    sql.push(';');
    Ok(sql)
}

/// Emit the FROM/JOIN source for a relation.
///
/// Scans become `TABLE AS alias`; joins become recursive join clauses.
fn emit_relation_source(relation: &ir::Relation) -> Result<String, String> {
    match relation {
        ir::Relation::Scan { table, alias, .. } => Ok(format!("{table} {alias}")),
        ir::Relation::Join {
            left,
            right,
            kind,
            condition,
            ..
        } => {
            let left_sql = emit_relation_source(left)?;
            let right_sql = emit_relation_source(right)?;
            let join_kw = match kind {
                ir::JoinKind::Left => "LEFT JOIN",
            };
            let cond = emit_expr(condition)?;
            Ok(format!("{left_sql}\n{join_kw} {right_sql}\n    ON {cond}"))
        }
        ir::Relation::Aggregate { .. } => {
            // v0 does not support nested aggregate subqueries yet.
            Err("nested aggregate in FROM source is not supported in v0".to_string())
        }
    }
}

/// Emit a scalar IR expression as SQL.
fn emit_expr(expr: &ir::Expr) -> Result<String, String> {
    match expr {
        ir::Expr::Column { relation, name } => Ok(format!("{relation}.{name}")),
        ir::Expr::Call { function, args } => {
            let args_sql: Vec<String> = args.iter().map(emit_expr).collect::<Result<_, _>>()?;
            // Emit function name in upper case for conventional SQL style.
            Ok(format!(
                "{}({})",
                function.to_uppercase(),
                args_sql.join(", ")
            ))
        }
        ir::Expr::Binary { op, left, right } => {
            let left = emit_expr(left)?;
            let right = emit_expr(right)?;
            let op = match op {
                ir::BinaryOp::Eq => "=",
            };
            Ok(format!("{left} {op} {right}"))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{lower::lower_file, parse_file};

    #[test]
    fn emits_v0_sql() {
        let input = r#"type Customer = {
    CUSTOMER_ID: Int,
    NAME: String
}

type Sale = {
    SALE_ID: Int,
    CUSTOMER_ID: Int,
    AMOUNT: Decimal
}

let customers = table<Customer>("CUSTOMER")
let sales = table<Sale>("SALES")

customers
|> left_join(sales, (c, s) -> c.CUSTOMER_ID == s.CUSTOMER_ID)
|> group_by(.CUSTOMER_ID)
|> aggregate {
    AVG_AMOUNT = avg(.AMOUNT)
}
"#;
        let ast = parse_file(input).expect("parse");
        let plan = lower_file(&ast).expect("lower");
        let sql = emit_sql(&plan).expect("sql");
        let expected = "\
SELECT
    c.CUSTOMER_ID,
    AVG(s.AMOUNT) AS AVG_AMOUNT
FROM CUSTOMER c
LEFT JOIN SALES s
    ON c.CUSTOMER_ID = s.CUSTOMER_ID
GROUP BY c.CUSTOMER_ID;";
        assert_eq!(sql, expected);
    }
}
