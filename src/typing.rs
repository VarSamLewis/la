//! One source of truth for scalar expression types and built-in signatures.
use crate::ir::{BinaryOp, Expr, Field, Literal, Type, UnaryOp};

pub fn numeric(ty: &Type) -> bool {
    matches!(ty.base(), Type::Int | Type::Decimal | Type::Float)
}

/// Common type, preserving nullability. Decimal/Float mixing must be explicit.
pub fn common(left: &Type, right: &Type) -> Result<Type, String> {
    let base = match (left.base(), right.base()) {
        (l, r) if l == r => l.clone(),
        (Type::Int, Type::Decimal) | (Type::Decimal, Type::Int) => Type::Decimal,
        (Type::Int, Type::Float) | (Type::Float, Type::Int) => Type::Float,
        _ => {
            return Err(format!(
                "incompatible types: {left:?} and {right:?}; types must match or support numeric promotion"
            ));
        }
    };
    Ok(if left.is_nullable() || right.is_nullable() {
        base.nullable()
    } else {
        base
    })
}

pub fn unary(op: &UnaryOp, ty: Type) -> Result<Type, String> {
    match op {
        UnaryOp::Not if ty.base() == &Type::Bool => Ok(ty),
        UnaryOp::Not => Err(format!("not expects Bool, got {ty:?}")),
        UnaryOp::Plus | UnaryOp::Minus if numeric(&ty) => Ok(ty),
        _ => Err(format!(
            "unary arithmetic expects numeric operand, got {ty:?}"
        )),
    }
}

pub fn binary(op: &BinaryOp, left: Type, right: Type) -> Result<Type, String> {
    let combined = common(&left, &right)?;
    let result = match op {
        BinaryOp::And | BinaryOp::Or => {
            if combined.base() != &Type::Bool {
                return Err("logical operators require Bool operands".into());
            }
            Type::Bool
        }
        BinaryOp::Eq
        | BinaryOp::NotEq
        | BinaryOp::Lt
        | BinaryOp::Lte
        | BinaryOp::Gt
        | BinaryOp::Gte => Type::Bool,
        BinaryOp::Add | BinaryOp::Sub | BinaryOp::Mul | BinaryOp::Div => {
            if !numeric(&combined) {
                return Err("arithmetic operators require numeric operands".into());
            }
            if op == &BinaryOp::Div {
                Type::Float
            } else {
                combined.base().clone()
            }
        }
    };
    Ok(if combined.is_nullable() {
        result.nullable()
    } else {
        result
    })
}

pub fn call(function: &str, args: &[Type]) -> Result<Type, String> {
    match function {
        "to_float" => {
            if args.len() != 1 || !numeric(&args[0]) {
                return Err("to_float expects 1 numeric argument".into());
            }
            Ok(if args[0].is_nullable() {
                Type::Float.nullable()
            } else {
                Type::Float
            })
        }
        "count" if args.len() <= 1 => Ok(Type::Int),
        "count" => Err("count expects 0 or 1 arguments".into()),
        "coalesce" => {
            if args.len() < 2 {
                return Err("coalesce expects at least 2 arguments".into());
            }
            let mut ty = args[0].clone();
            for arg in &args[1..] {
                ty = common(&ty, arg)?;
            }
            Ok(if args.iter().any(|arg| !arg.is_nullable()) {
                ty.base().clone()
            } else {
                ty
            })
        }
        "avg" | "sum" | "min" | "max" => {
            if args.len() != 1 {
                return Err(format!("{function} expects 1 argument"));
            }
            let ty = &args[0];
            if !numeric(ty) {
                return Err(format!("{function} expects numeric argument, got {ty:?}"));
            }
            Ok(if function == "avg" {
                Type::Float.nullable()
            } else {
                ty.clone().nullable()
            })
        }
        _ => Err(format!("unknown function `{function}`")),
    }
}

pub fn infer_expr_type(expr: &Expr, scope: &[Field]) -> Result<Type, String> {
    match expr {
        Expr::Parameter(p) => {
            p.validate()?;
            Ok(p.ty.clone())
        }
        Expr::TypeAnnotation { expr, ty } => {
            if infer_expr_type(expr, scope)? != *ty {
                return Err(
                    "type annotation must preserve the resolved type and nullability".into(),
                );
            }
            Ok(ty.clone())
        }
        Expr::NumericCast {
            expr,
            target,
            nullable,
        } => {
            let source = infer_expr_type(expr, scope)?;
            if !numeric(&source)
                || (target == &crate::ir::NumericType::Int64 && source.base() != &Type::Int)
            {
                return Err("canonical numeric conversion requires an integer source for Int64, or a numeric source for Float64".into());
            }
            if *nullable != source.is_nullable() {
                return Err("numeric conversion must preserve nullability".into());
            }
            Ok(target.ty(*nullable))
        }
        Expr::CheckedIntSum { expr } => {
            if infer_expr_type(expr, scope)?.base() != &Type::Int {
                return Err("checked integer sum expects Int or Int?".into());
            }
            Ok(Type::Int.nullable())
        }
        Expr::Column { relation, name } => scope
            .iter()
            .find(|f| f.relation == *relation && f.name == *name)
            .map(|f| f.ty.clone())
            .ok_or_else(|| format!("unknown column `{relation}.{name}`")),
        Expr::Literal(lit) => Ok(match lit {
            Literal::Int(_) => Type::Int,
            Literal::Decimal(_) => Type::Decimal,
            Literal::Float(_) => Type::Float,
            Literal::String(_) => Type::String,
            Literal::Bool(_) => Type::Bool,
            Literal::Null => return Err("null has no standalone type".into()),
            Literal::Enum { ty, .. } => Type::Enum(ty.clone()),
        }),
        Expr::Call { function, args } => call(
            function,
            &args
                .iter()
                .map(|arg| infer_expr_type(arg, scope))
                .collect::<Result<Vec<_>, _>>()?,
        ),
        Expr::Unary { op, expr } => unary(op, infer_expr_type(expr, scope)?),
        Expr::Binary { op, left, right } => binary(
            op,
            infer_expr_type(left, scope)?,
            infer_expr_type(right, scope)?,
        ),
        Expr::IsNull { expr, .. } => {
            infer_expr_type(expr, scope)?;
            Ok(Type::Bool)
        }
        Expr::FieldAccess { expr, ty, .. } => {
            let owner = infer_expr_type(expr, scope)?;
            Ok(if owner.is_nullable() {
                ty.clone().nullable()
            } else {
                ty.clone()
            })
        }
        Expr::PatternBinding { expr, ty } => {
            let actual = infer_expr_type(expr, scope)?;
            if actual.base() != ty.base() {
                return Err("pattern binding type mismatch".into());
            }
            Ok(ty.clone())
        }
        Expr::Construct { ty, fields, .. } => {
            for (_, value) in fields {
                infer_expr_type(value, scope)?;
            }
            Ok(Type::Adt(ty.clone()))
        }
        Expr::IfCase { arms, else_expr } => {
            let mut ty = infer_expr_type(else_expr, scope)?;
            for (condition, value) in arms {
                if infer_expr_type(condition, scope)?.base() != &Type::Bool {
                    return Err("if condition must have type Bool".into());
                }
                ty = common(&ty, &infer_expr_type(value, scope)?)?;
            }
            Ok(ty)
        }
        Expr::Case {
            subject,
            arms,
            invalid,
        } => {
            if !matches!(
                infer_expr_type(subject, scope)?.base(),
                Type::Enum(_) | Type::Adt(_)
            ) {
                return Err("match subject must have an ADT type".into());
            }
            if let Some(invalid) = invalid {
                infer_expr_type(invalid, scope)?;
            }
            let mut result = None;
            for arm in arms {
                if let Some(guard) = &arm.guard
                    && infer_expr_type(guard, scope)?.base() != &Type::Bool
                {
                    return Err("match guard must have type Bool".into());
                }
                let ty = infer_expr_type(&arm.value, scope)?;
                result = Some(match result {
                    None => ty,
                    Some(previous) => common(&previous, &ty)?,
                });
            }
            result.ok_or_else(|| "match requires at least one arm".into())
        }
    }
}
