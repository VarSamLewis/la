//! Type and shape validation for typed relational IR.
//!
//! Stage 3 of `la parse`: checks semantic/type/shape rules on a lowered plan.
//! This runs after parsing and name/schema resolution.

use crate::ir;

/// Validate a lowered relational plan.
///
/// Returns `Ok(())` if the plan passes v0 type/shape checks.
pub fn validate_plan(plan: &ir::Relation) -> Result<(), String> {
    validate_relation(plan)
}

/// Recursively validate a relation node and its children.
fn validate_relation(rel: &ir::Relation) -> Result<(), String> {
    match rel {
        ir::Relation::Scan {
            table,
            alias,
            schema,
        } => {
            if table.is_empty() {
                return Err("scan has empty table name".to_string());
            }
            if alias.is_empty() {
                return Err(format!("scan `{table}` has empty alias"));
            }
            if schema.is_empty() {
                return Err(format!("scan `{table}` has empty schema"));
            }
            Ok(())
        }
        ir::Relation::Filter {
            input,
            predicate,
            schema,
        } => {
            validate_relation(input)?;
            let scope = input.schema();
            validate_expr(predicate, scope)?;
            let ty = infer_expr_type(predicate, scope)?;
            if ty != ir::Type::Bool {
                return Err(format!(
                    "filter predicate must be Bool, got {}",
                    ty.as_str()
                ));
            }
            if schema.len() != input.schema().len() {
                return Err("filter schema length mismatch".to_string());
            }
            Ok(())
        }
        ir::Relation::Project {
            input,
            columns,
            schema,
        } => {
            validate_relation(input)?;
            let scope = input.schema();
            if columns.is_empty() {
                return Err("project requires at least one column".to_string());
            }
            for col in columns {
                if col.name.is_empty() {
                    return Err("project output has empty name".to_string());
                }
                validate_expr(&col.expr, scope)?;
            }
            if schema.len() != columns.len() {
                return Err(format!(
                    "project schema length mismatch: expected {}, got {}",
                    columns.len(),
                    schema.len()
                ));
            }
            Ok(())
        }
        ir::Relation::Join {
            left,
            right,
            condition,
            schema,
            ..
        } => {
            validate_relation(left)?;
            validate_relation(right)?;

            let scope = join_scope(left.schema(), right.schema());
            let cond_ty = infer_expr_type(condition, &scope)?;
            if cond_ty != ir::Type::Bool {
                return Err(format!(
                    "join condition must be Bool, got {}",
                    cond_ty.as_str()
                ));
            }

            if schema.is_empty() {
                return Err("join produced empty schema".to_string());
            }
            Ok(())
        }
        ir::Relation::Aggregate {
            input,
            keys,
            aggregates,
            schema,
        } => {
            validate_relation(input)?;
            let scope = input.schema();

            if aggregates.is_empty() {
                return Err("aggregate requires at least one aggregate expression".to_string());
            }

            for key in keys {
                if key.name.is_empty() {
                    return Err("group key has empty output name".to_string());
                }
                validate_expr(&key.expr, scope)?;
                let ty = infer_expr_type(&key.expr, scope)?;
                validate_group_key_type(&ty, &key.name)?;
            }

            for agg in aggregates {
                if agg.name.is_empty() {
                    return Err("aggregate output has empty name".to_string());
                }
                validate_expr(&agg.expr, scope)?;
                let _ = infer_expr_type(&agg.expr, scope)?;
            }

            let expected_len = keys.len() + aggregates.len();
            if schema.len() != expected_len {
                return Err(format!(
                    "aggregate schema length mismatch: expected {expected_len}, got {}",
                    schema.len()
                ));
            }

            Ok(())
        }
        ir::Relation::Sort {
            input,
            keys,
            schema,
        } => {
            validate_relation(input)?;
            let scope = input.schema();
            if keys.is_empty() {
                return Err("sort requires at least one key".to_string());
            }
            for key in keys {
                validate_expr(&key.expr, scope)?;
            }
            if schema.len() != input.schema().len() {
                return Err("sort schema length mismatch".to_string());
            }
            Ok(())
        }
        ir::Relation::Limit {
            input,
            count,
            schema,
        } => {
            validate_relation(input)?;
            if *count == 0 {
                return Err("limit count must be greater than 0".to_string());
            }
            if schema.len() != input.schema().len() {
                return Err("limit schema length mismatch".to_string());
            }
            Ok(())
        }
        ir::Relation::Distinct { input, schema } => {
            validate_relation(input)?;
            if schema.len() != input.schema().len() {
                return Err("distinct schema length mismatch".to_string());
            }
            Ok(())
        }
    }
}

/// Build the visible scope for a join condition: left schema then right schema.
fn join_scope(left: &[ir::Field], right: &[ir::Field]) -> Vec<ir::Field> {
    let mut scope = Vec::with_capacity(left.len() + right.len());
    scope.extend_from_slice(left);
    scope.extend_from_slice(right);
    scope
}

/// Validate a scalar expression.
fn validate_expr(expr: &ir::Expr, scope: &[ir::Field]) -> Result<(), String> {
    match expr {
        ir::Expr::Column { relation, name } => {
            let exists = scope
                .iter()
                .any(|f| f.relation == *relation && f.name == *name);
            if !exists {
                return Err(format!("unknown column `{relation}.{name}`"));
            }
            Ok(())
        }
        ir::Expr::Literal(_) => Ok(()),
        ir::Expr::Call { function, args } => {
            for arg in args {
                validate_expr(arg, scope)?;
            }
            validate_call(function, args, scope)
        }
        ir::Expr::Unary { op, expr } => {
            validate_expr(expr, scope)?;
            let ty = infer_expr_type(expr, scope)?;
            match op {
                ir::UnaryOp::Not => {
                    if ty != ir::Type::Bool {
                        return Err(format!("not expects Bool, got {}", ty.as_str()));
                    }
                }
            }
            Ok(())
        }
        ir::Expr::Binary { op, left, right } => {
            validate_expr(left, scope)?;
            validate_expr(right, scope)?;
            let left_ty = infer_expr_type(left, scope)?;
            let right_ty = infer_expr_type(right, scope)?;
            match op {
                ir::BinaryOp::Eq | ir::BinaryOp::NotEq => {
                    if left_ty != right_ty && !(is_numeric(&left_ty) && is_numeric(&right_ty)) {
                        return Err(format!(
                            "cannot compare {} and {}: types must match",
                            left_ty.as_str(),
                            right_ty.as_str()
                        ));
                    }
                }
                ir::BinaryOp::Lt | ir::BinaryOp::Lte | ir::BinaryOp::Gt | ir::BinaryOp::Gte => {
                    if left_ty != right_ty && !(is_numeric(&left_ty) && is_numeric(&right_ty)) {
                        return Err(format!(
                            "cannot compare {} and {}: types must match",
                            left_ty.as_str(),
                            right_ty.as_str()
                        ));
                    }
                }
                ir::BinaryOp::And | ir::BinaryOp::Or => {
                    if left_ty != ir::Type::Bool || right_ty != ir::Type::Bool {
                        return Err(format!(
                            "logical operators require Bool operands, got {} and {}",
                            left_ty.as_str(),
                            right_ty.as_str()
                        ));
                    }
                }
                ir::BinaryOp::Add | ir::BinaryOp::Sub | ir::BinaryOp::Mul | ir::BinaryOp::Div => {
                    if !is_numeric(&left_ty) || !is_numeric(&right_ty) {
                        return Err(format!(
                            "arithmetic operators require numeric operands, got {} and {}",
                            left_ty.as_str(),
                            right_ty.as_str()
                        ));
                    }
                }
            }
            Ok(())
        }
        ir::Expr::Case {
            subject,
            arms,
            invalid,
        } => {
            validate_expr(subject, scope)?;
            if arms.is_empty() {
                return Err("match requires at least one arm".to_string());
            }
            let subject_ty = infer_expr_type(subject, scope)?;
            if !matches!(subject_ty, ir::Type::Enum(_) | ir::Type::Adt(_)) {
                return Err("match subject must have an ADT type".to_string());
            }
            if let Some(invalid) = invalid {
                validate_expr(invalid, scope)?;
            }
            let mut result_ty: Option<ir::Type> = None;
            for arm in arms {
                if let Some(guard) = &arm.guard {
                    validate_expr(guard, scope)?;
                    if infer_expr_type(guard, scope)? != ir::Type::Bool {
                        return Err("match guard must have type Bool".to_string());
                    }
                }
                validate_expr(&arm.value, scope)?;
                let ty = infer_expr_type(&arm.value, scope)?;
                if let Some(expected) = &result_ty {
                    if expected != &ty {
                        return Err("match arms must return the same type".to_string());
                    }
                } else {
                    result_ty = Some(ty);
                }
            }
            Ok(())
        }
        ir::Expr::IfCase { arms, else_expr } => {
            let mut expected = None;
            for (condition, value) in arms {
                validate_expr(condition, scope)?;
                if infer_expr_type(condition, scope)? != ir::Type::Bool {
                    return Err("if condition must have type Bool".to_string());
                }
                validate_expr(value, scope)?;
                let ty = infer_expr_type(value, scope)?;
                if expected.as_ref().is_some_and(|e| e != &ty) {
                    return Err("if branches must return the same type".to_string());
                }
                expected = Some(ty);
            }
            validate_expr(else_expr, scope)?;
            if expected
                .as_ref()
                .is_some_and(|e| e != &infer_expr_type(else_expr, scope).unwrap_or(ir::Type::Bool))
            {
                return Err("if branches must return the same type".to_string());
            }
            Ok(())
        }
        ir::Expr::Construct { fields, .. } => {
            for (_, value) in fields {
                validate_expr(value, scope)?;
            }
            Ok(())
        }
        ir::Expr::IsNull { expr, .. } => validate_expr(expr, scope),
        ir::Expr::FieldAccess { expr, .. } => validate_expr(expr, scope),
    }
}

fn is_numeric(ty: &ir::Type) -> bool {
    matches!(ty, ir::Type::Int | ir::Type::Decimal)
}

/// Validate a function call's shape and argument types.
fn validate_call(function: &str, args: &[ir::Expr], scope: &[ir::Field]) -> Result<(), String> {
    match function {
        "avg" => {
            if args.len() != 1 {
                return Err(format!("avg expects 1 argument, got {}", args.len()));
            }
            let ty = infer_expr_type(&args[0], scope)?;
            match ty {
                ir::Type::Int | ir::Type::Decimal => Ok(()),
                other => Err(format!(
                    "avg expects numeric argument, got {}",
                    other.as_str()
                )),
            }
        }
        "count" => {
            if args.len() > 1 {
                return Err(format!(
                    "count expects 0 or 1 arguments, got {}",
                    args.len()
                ));
            }
            Ok(())
        }
        "sum" | "min" | "max" => {
            if args.len() != 1 {
                return Err(format!("{function} expects 1 argument, got {}", args.len()));
            }
            let ty = infer_expr_type(&args[0], scope)?;
            if !is_numeric(&ty) {
                return Err(format!(
                    "{function} expects numeric argument, got {}",
                    ty.as_str()
                ));
            }
            Ok(())
        }
        other => Err(format!("unknown function `{other}`")),
    }
}

/// Validate that a type is usable as a group key in v0.
///
/// All current scalar types are groupable; this function exists as an explicit
/// validation point for future type additions.
fn validate_group_key_type(_ty: &ir::Type, _name: &str) -> Result<(), String> {
    Ok(())
}

/// Infer the type of a scalar IR expression.
///
/// This duplicates some logic from lowering for now; a shared type system
/// module can unify them later.
fn infer_expr_type(expr: &ir::Expr, scope: &[ir::Field]) -> Result<ir::Type, String> {
    match expr {
        ir::Expr::Column { relation, name } => scope
            .iter()
            .find(|f| f.relation == *relation && f.name == *name)
            .map(|f| f.ty.clone())
            .ok_or_else(|| format!("unknown column `{relation}.{name}`")),
        ir::Expr::Literal(lit) => Ok(match lit {
            ir::Literal::Int(_) => ir::Type::Int,
            ir::Literal::String(_) => ir::Type::String,
            ir::Literal::Bool(_) => ir::Type::Bool,
            ir::Literal::Null => return Err("null has no standalone type".to_string()),
            ir::Literal::Enum { ty, .. } => ir::Type::Enum(ty.clone()),
        }),
        ir::Expr::Call { function, args } => match function.as_str() {
            "avg" => {
                if args.len() != 1 {
                    return Err("avg expects 1 argument".to_string());
                }
                let ty = infer_expr_type(&args[0], scope)?;
                match ty {
                    ir::Type::Int | ir::Type::Decimal => Ok(ir::Type::Decimal),
                    other => Err(format!(
                        "avg expects numeric argument, got {}",
                        other.as_str()
                    )),
                }
            }
            "count" => Ok(ir::Type::Int),
            "sum" | "min" | "max" => {
                if args.len() != 1 {
                    return Err(format!("{function} expects 1 argument"));
                }
                let ty = infer_expr_type(&args[0], scope)?;
                match ty {
                    ir::Type::Int => Ok(ir::Type::Int),
                    ir::Type::Decimal => Ok(ir::Type::Decimal),
                    other => Err(format!(
                        "{function} expects numeric argument, got {}",
                        other.as_str()
                    )),
                }
            }
            other => Err(format!("unknown function `{other}`")),
        },
        ir::Expr::Unary { op, .. } => Ok(match op {
            ir::UnaryOp::Not => ir::Type::Bool,
        }),
        ir::Expr::Binary { op, left, right } => Ok(match op {
            ir::BinaryOp::Eq
            | ir::BinaryOp::NotEq
            | ir::BinaryOp::Lt
            | ir::BinaryOp::Lte
            | ir::BinaryOp::Gt
            | ir::BinaryOp::Gte
            | ir::BinaryOp::And
            | ir::BinaryOp::Or => ir::Type::Bool,
            ir::BinaryOp::Add | ir::BinaryOp::Sub | ir::BinaryOp::Mul | ir::BinaryOp::Div => {
                let l = infer_expr_type(left, scope)?;
                let r = infer_expr_type(right, scope)?;
                if l == ir::Type::Decimal || r == ir::Type::Decimal {
                    ir::Type::Decimal
                } else {
                    ir::Type::Int
                }
            }
        }),
        ir::Expr::Case { arms, .. } => arms
            .first()
            .map(|arm| infer_expr_type(&arm.value, scope))
            .unwrap_or_else(|| Err("match requires at least one arm".to_string())),
        ir::Expr::IfCase { arms, else_expr } => {
            let ty = arms
                .first()
                .map(|(_, value)| infer_expr_type(value, scope))
                .unwrap_or_else(|| Err("if requires a then branch".to_string()))?;
            if infer_expr_type(else_expr, scope)? != ty {
                return Err("if branches must return the same type".to_string());
            }
            Ok(ty)
        }
        ir::Expr::Construct { ty, .. } => Ok(ir::Type::Adt(ty.clone())),
        ir::Expr::IsNull { .. } => Ok(ir::Type::Bool),
        ir::Expr::FieldAccess { ty, .. } => Ok(ty.clone()),
    }
}
