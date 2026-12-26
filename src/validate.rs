//! Type and shape validation for typed relational IR.
use crate::{ir, typing::infer_expr_type};

pub fn validate_plan(plan: &ir::Relation) -> Result<(), String> {
    validate_relation(plan)
}

fn predicate(expr: &ir::Expr, scope: &[ir::Field], context: &str) -> Result<(), String> {
    let ty = infer_expr_type(expr, scope)?;
    if ty.base() != &ir::Type::Bool {
        return Err(format!("{context} must be Bool, got {ty:?}"));
    }
    Ok(())
}

/// Check assertion-specific semantics, including on physically rewritten plans.
pub(crate) fn assertion_predicate(expr: &ir::Expr, scope: &[ir::Field]) -> Result<(), String> {
    let ty = crate::numeric::type_of(expr, scope)?;
    if ty.base() != &ir::Type::Bool {
        return Err(format!("assert predicate must be Bool, got {ty:?}"));
    }
    let mut aggregate = false;
    expr.visit(&mut |expr| {
        aggregate |= matches!(expr, ir::Expr::CheckedIntSum { .. })
            || matches!(expr, ir::Expr::Call { function, .. } if matches!(function.as_str(), "count" | "sum" | "avg" | "min" | "max"));
    });
    if aggregate {
        return Err("assert requires a row predicate; aggregate first, then assert on the resulting columns".into());
    }
    Ok(())
}

fn outputs<'a>(
    columns: impl Iterator<Item = &'a ir::NamedExpr> + Clone,
    schema: &[ir::Field],
    scope: &[ir::Field],
) -> Result<(), String> {
    if columns.clone().count() != schema.len() {
        return Err("output schema length mismatch".into());
    }
    for (column, field) in columns.zip(schema) {
        if column.name.is_empty() || column.name != field.name {
            return Err("output schema name mismatch".into());
        }
        let ty = infer_expr_type(&column.expr, scope)?;
        if ty != field.ty {
            return Err(format!(
                "output `{}` schema type mismatch: {ty:?} versus {:?}",
                column.name, field.ty
            ));
        }
    }
    Ok(())
}

fn validate_relation(rel: &ir::Relation) -> Result<(), String> {
    match rel {
        ir::Relation::Scan {
            table,
            alias,
            schema,
        } => {
            if table.is_empty() || alias.is_empty() || schema.is_empty() {
                return Err("scan requires table, alias, and schema".into());
            }
        }
        ir::Relation::Filter {
            input,
            predicate: expr,
            schema,
        } => {
            validate_relation(input)?;
            predicate(expr, input.schema(), "filter predicate")?;
            if schema != input.schema() {
                return Err("filter schema mismatch".into());
            }
        }
        ir::Relation::Assert {
            input,
            predicate: expr,
            schema,
            ..
        } => {
            validate_relation(input)?;
            predicate(expr, input.schema(), "assert predicate")?;
            assertion_predicate(expr, input.schema())?;
            if schema != input.schema() {
                return Err("assert schema mismatch".into());
            }
        }
        ir::Relation::Project {
            input,
            columns,
            schema,
        } => {
            validate_relation(input)?;
            if columns.is_empty() {
                return Err("project requires at least one column".into());
            }
            outputs(columns.iter(), schema, input.schema())?;
        }
        ir::Relation::Join {
            left,
            right,
            kind,
            condition,
            schema,
        } => {
            validate_relation(left)?;
            validate_relation(right)?;
            let mut scope = left.schema().to_vec();
            scope.extend_from_slice(right.schema());
            predicate(condition, &scope, "join condition")?;
            let mut expected = left.schema().to_vec();
            expected.extend(right.schema().iter().cloned().map(|mut field| {
                if kind == &ir::JoinKind::Left {
                    field.ty = field.ty.nullable();
                }
                field
            }));
            if schema != &expected {
                return Err("join schema mismatch".into());
            }
        }
        ir::Relation::Aggregate {
            input,
            keys,
            aggregates,
            schema,
        } => {
            validate_relation(input)?;
            if aggregates.is_empty() {
                return Err("aggregate requires at least one aggregate expression".into());
            }
            outputs(keys.iter().chain(aggregates), schema, input.schema())?;
        }
        ir::Relation::Sort {
            input,
            keys,
            schema,
        } => {
            validate_relation(input)?;
            if keys.is_empty() {
                return Err("sort requires at least one key".into());
            }
            for key in keys {
                infer_expr_type(&key.expr, input.schema())?;
            }
            if schema != input.schema() {
                return Err("sort schema mismatch".into());
            }
        }
        ir::Relation::Limit {
            input,
            count,
            schema,
        } => {
            validate_relation(input)?;
            if *count == 0 {
                return Err("limit count must be greater than 0".into());
            }
            if schema != input.schema() {
                return Err("limit schema mismatch".into());
            }
        }
        ir::Relation::Distinct { input, schema } => {
            validate_relation(input)?;
            if schema != input.schema() {
                return Err("distinct schema mismatch".into());
            }
        }
    }
    Ok(())
}
