//! Canonical numeric lowering, independent of the source column's SQL width.
//! This pass is idempotent and does not change relation schemas/nullability.
use crate::{
    ir::{self, Expr, Field, NumericType, Relation, Type},
    typing,
};

pub fn lower_plan(plan: &Relation) -> Result<Relation, String> {
    let mut plan = plan.clone();
    match &mut plan {
        Relation::Scan { .. } => {}
        Relation::Filter {
            input, predicate, ..
        }
        | Relation::Assert {
            input, predicate, ..
        } => {
            **input = lower_plan(input)?;
            *predicate = lower_expr(predicate, input.schema())?;
        }
        Relation::Project { input, columns, .. } => {
            **input = lower_plan(input)?;
            for column in columns {
                column.expr = lower_expr(&column.expr, input.schema())?;
            }
        }
        Relation::Aggregate {
            input,
            keys,
            aggregates,
            ..
        } => {
            **input = lower_plan(input)?;
            for column in keys.iter_mut().chain(aggregates) {
                column.expr = lower_expr(&column.expr, input.schema())?;
            }
        }
        Relation::Join {
            left,
            right,
            condition,
            ..
        } => {
            **left = lower_plan(left)?;
            **right = lower_plan(right)?;
            let mut scope = left.schema().to_vec();
            scope.extend_from_slice(right.schema());
            *condition = lower_expr(condition, &scope)?;
        }
        Relation::Sort { input, keys, .. } => {
            **input = lower_plan(input)?;
            for key in keys {
                key.expr = lower_expr(&key.expr, input.schema())?;
            }
        }
        Relation::Limit { input, .. } | Relation::Distinct { input, .. } => {
            **input = lower_plan(input)?
        }
    }
    Ok(plan)
}

/// Used for wildcard output columns as well as scalar expressions. Decimal
/// precision is deliberately not changed by canonical Int/Float normalization.
pub fn canonical(expr: Expr, ty: &Type) -> Expr {
    let target = match ty.base() {
        Type::Int => NumericType::Int64,
        Type::Float => NumericType::Float64,
        _ => return expr,
    };
    cast(expr, target, ty.is_nullable())
}

fn cast(expr: Expr, target: NumericType, nullable: bool) -> Expr {
    if let Expr::Parameter(p) = &expr
        && p.ty == target.ty(nullable)
    {
        return expr;
    }
    if let Expr::PatternBinding { expr: inner, .. } = &expr
        && matches!(inner.as_ref(), Expr::NumericCast { target: existing, .. } if *existing == target)
    {
        return expr;
    }
    if matches!(&expr, Expr::NumericCast { target: existing, .. } if *existing == target)
        || matches!(
            (&expr, target),
            (Expr::Literal(ir::Literal::Int(_)), NumericType::Int64)
                | (Expr::Literal(ir::Literal::Float(_)), NumericType::Float64)
                | (Expr::CheckedIntSum { .. }, NumericType::Int64)
        )
    {
        return expr;
    }
    Expr::NumericCast {
        expr: Box::new(expr),
        target,
        nullable,
    }
}

fn promote(expr: Expr, ty: &Type, scope: &[Field]) -> Result<Expr, String> {
    let source = type_of(&expr, scope)?;
    Ok(match ty.base() {
        Type::Float => cast(expr, NumericType::Float64, source.is_nullable()),
        Type::Int => cast(expr, NumericType::Int64, source.is_nullable()),
        // Decimal promotion remains exact, with precision checked by the target
        // pass. Never use a bare DECIMAL cast with a backend's default p/s.
        _ => expr,
    })
}

fn lower_expr(expr: &Expr, scope: &[Field]) -> Result<Expr, String> {
    // Explicit conversions mark normalized subtrees. They must survive native
    // ADT rewriting and repeated SQL emission without accumulating casts.
    if matches!(
        expr,
        Expr::NumericCast { .. } | Expr::CheckedIntSum { .. } | Expr::TypeAnnotation { .. }
    ) {
        return Ok(expr.clone());
    }
    let mut expr = expr.clone();
    match &mut expr {
        Expr::Column { relation, name } => {
            // Native discriminator paths need no numeric conversion. Numeric
            // paths already carry casts inserted before physical ADT rewriting.
            return Ok(
                match scope
                    .iter()
                    .find(|f| f.relation == *relation && f.name == *name)
                {
                    Some(field) if matches!(field.ty.base(), Type::Int | Type::Float) => {
                        canonical(expr.clone(), &field.ty)
                    }
                    Some(field) => Expr::TypeAnnotation {
                        expr: Box::new(expr.clone()),
                        ty: field.ty.clone(),
                    },
                    None => expr,
                },
            );
        }
        Expr::Literal(_) | Expr::Parameter(_) => return Ok(expr),
        Expr::Unary { expr: value, .. }
        | Expr::IsNull { expr: value, .. }
        | Expr::FieldAccess { expr: value, .. }
        | Expr::PatternBinding { expr: value, .. } => {
            **value = lower_expr(value, scope)?;
        }
        Expr::Binary { op, left, right } => {
            **left = lower_expr(left, scope)?;
            **right = lower_expr(right, scope)?;
            let left_ty = type_of(left, scope)?;
            let right_ty = type_of(right, scope)?;
            let common = if op == &ir::BinaryOp::Div {
                Type::Float
            } else {
                typing::common(&left_ty, &right_ty)?
            };
            **left = promote(*left.clone(), &common, scope)?;
            **right = promote(*right.clone(), &common, scope)?;
        }
        Expr::Call { function, args } => {
            for arg in args.iter_mut() {
                *arg = lower_expr(arg, scope)?;
            }
            let types = args
                .iter()
                .map(|arg| type_of(arg, scope))
                .collect::<Result<Vec<_>, _>>()?;
            let result = typing::call(function, &types)?;
            if function == "sum" && types[0].base() == &Type::Int {
                return Ok(Expr::CheckedIntSum {
                    expr: Box::new(args[0].clone()),
                });
            }
            if function == "avg" || function == "to_float" {
                args[0] = promote(args[0].clone(), &Type::Float, scope)?;
                if function == "to_float" {
                    return Ok(args[0].clone());
                }
            } else if function == "coalesce" {
                for arg in args {
                    *arg = promote(arg.clone(), &result, scope)?;
                }
            }
        }
        Expr::IfCase { arms, else_expr } => {
            **else_expr = lower_expr(else_expr, scope)?;
            let mut ty = type_of(else_expr, scope)?;
            for (condition, value) in arms.iter_mut() {
                *condition = lower_expr(condition, scope)?;
                *value = lower_expr(value, scope)?;
                ty = typing::common(&ty, &type_of(value, scope)?)?;
            }
            **else_expr = promote(*else_expr.clone(), &ty, scope)?;
            for (_, value) in arms {
                *value = promote(value.clone(), &ty, scope)?;
            }
        }
        Expr::Case {
            subject,
            arms,
            invalid,
        } => {
            **subject = lower_expr(subject, scope)?;
            if let Some(invalid) = invalid {
                **invalid = lower_expr(invalid, scope)?;
            }
            let mut ty = None;
            for arm in arms.iter_mut() {
                if let Some(guard) = &mut arm.guard {
                    *guard = lower_expr(guard, scope)?;
                }
                arm.value = lower_expr(&arm.value, scope)?;
                let value_ty = type_of(&arm.value, scope)?;
                ty = Some(match ty {
                    None => value_ty,
                    Some(previous) => typing::common(&previous, &value_ty)?,
                });
            }
            if let Some(ty) = ty {
                for arm in arms {
                    arm.value = promote(arm.value.clone(), &ty, scope)?;
                }
            }
        }
        Expr::Construct { fields, .. } => {
            for (_, value) in fields {
                *value = lower_expr(value, scope)?;
            }
        }
        Expr::NumericCast { .. } | Expr::CheckedIntSum { .. } | Expr::TypeAnnotation { .. } => {
            unreachable!()
        }
    }
    let ty = type_of(&expr, scope)?;
    Ok(canonical(expr, &ty))
}

/// Read annotations without reopening a normalized subtree. Physical native ADT
/// paths no longer appear as flattened columns in the relation's logical scope.
pub(crate) fn type_of(expr: &Expr, scope: &[Field]) -> Result<Type, String> {
    match expr {
        Expr::NumericCast {
            target, nullable, ..
        } => Ok(target.ty(*nullable)),
        Expr::CheckedIntSum { .. } => Ok(Type::Int.nullable()),
        Expr::PatternBinding { ty, .. } => Ok(ty.clone()),
        Expr::TypeAnnotation { ty, .. } => Ok(ty.clone()),
        Expr::FieldAccess { expr, ty, .. } => Ok(if type_of(expr, scope)?.is_nullable() {
            ty.clone().nullable()
        } else {
            ty.clone()
        }),
        Expr::Construct { ty, .. } => Ok(Type::Adt(ty.clone())),
        Expr::Binary { op, left, right } => {
            typing::binary(op, type_of(left, scope)?, type_of(right, scope)?)
        }
        Expr::Unary { op, expr } => typing::unary(op, type_of(expr, scope)?),
        Expr::IsNull { .. } => Ok(Type::Bool),
        Expr::Call { function, args } => typing::call(
            function,
            &args
                .iter()
                .map(|arg| type_of(arg, scope))
                .collect::<Result<Vec<_>, _>>()?,
        ),
        Expr::IfCase { arms, else_expr } => arms
            .iter()
            .try_fold(type_of(else_expr, scope)?, |ty, (_, value)| {
                typing::common(&ty, &type_of(value, scope)?)
            }),
        Expr::Case { arms, .. } => {
            let mut types = arms.iter().map(|arm| type_of(&arm.value, scope));
            let first = types.next().ok_or("match requires at least one arm")??;
            types.try_fold(first, |ty, next| typing::common(&ty, &next?))
        }
        _ => typing::infer_expr_type(expr, scope),
    }
}
