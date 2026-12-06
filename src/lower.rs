//! Lower parsed AST into a typed relational IR.
//!
//! This is the v0 lowering pass. It resolves names, assigns relation aliases,
//! tracks schemas through pipeline steps, and produces the typed IR used by SQL
//! generation.

use std::collections::HashMap;

use crate::ast;
use crate::ir;

/// Lower a parsed file into one or more relational queries.
///
/// Top-level expressions produce output queries in source order. Type declarations
/// and let bindings contribute to the environment but do not produce outputs.
pub fn lower_file(file: &ast::File) -> Result<Vec<ir::Relation>, String> {
    let mut types: HashMap<String, Vec<ir::Field>> = HashMap::new();
    let mut bindings: HashMap<String, ir::Relation> = HashMap::new();
    let mut plans = Vec::new();
    let mut alias_counter = 0usize;

    for item in &file.items {
        match item {
            ast::Item::TypeDecl(decl) => {
                let schema = lower_type_decl(decl)?;
                types.insert(decl.name.clone(), schema);
            }
            ast::Item::Let(binding) => {
                let rel = lower_expr(&binding.value, &types, &bindings, &mut alias_counter)?;
                bindings.insert(binding.name.clone(), rel);
            }
            ast::Item::Expr(expr) => {
                let rel = lower_expr(expr, &types, &bindings, &mut alias_counter)?;
                plans.push(rel);
            }
        }
    }

    if plans.is_empty() {
        return Err("file does not contain a query expression".to_string());
    }

    Ok(plans)
}

/// Lower a type declaration into an IR schema template.
///
/// The `relation` field on each IR field is left empty here; it gets filled in
/// when a scan is created with a concrete alias.
fn lower_type_decl(decl: &ast::TypeDecl) -> Result<Vec<ir::Field>, String> {
    let mut fields = Vec::new();
    for field in &decl.fields {
        let ty = ir::Type::from_name(&field.ty.name)
            .ok_or_else(|| format!("unknown type `{}` in type `{}`", field.ty.name, decl.name))?;
        fields.push(ir::Field {
            relation: String::new(),
            name: field.name.clone(),
            ty,
        });
    }
    Ok(fields)
}

/// Lower an AST expression into a relational IR node.
fn lower_expr(
    expr: &ast::Expr,
    types: &HashMap<String, Vec<ir::Field>>,
    bindings: &HashMap<String, ir::Relation>,
    alias_counter: &mut usize,
) -> Result<ir::Relation, String> {
    match expr {
        ast::Expr::Ident(name) => bindings
            .get(name)
            .cloned()
            .ok_or_else(|| format!("unknown binding `{name}`")),
        ast::Expr::Table { ty, name } => lower_table(ty, name, types, alias_counter),
        ast::Expr::Pipeline { head, steps } => {
            let mut rel = lower_expr(head, types, bindings, alias_counter)?;
            for step in steps {
                rel = lower_step(rel, step, types, bindings, alias_counter)?;
            }
            Ok(rel)
        }
        _ => Err(format!("expected a relation expression, got {expr:?}")),
    }
}

/// Lower a `table<Type>("NAME")` expression into a Scan.
fn lower_table(
    ty: &ast::TypeRef,
    table_name: &str,
    types: &HashMap<String, Vec<ir::Field>>,
    alias_counter: &mut usize,
) -> Result<ir::Relation, String> {
    let template = types
        .get(&ty.name)
        .ok_or_else(|| format!("unknown declared type `{}`", ty.name))?;

    // Generate a deterministic default alias. Join lowering may rename it later.
    let alias = format!("t{}", *alias_counter);
    *alias_counter += 1;

    // Fill in the relation alias on each schema field.
    let schema = template
        .iter()
        .map(|f| ir::Field {
            relation: alias.clone(),
            name: f.name.clone(),
            ty: f.ty.clone(),
        })
        .collect();

    Ok(ir::Relation::Scan {
        table: table_name.to_string(),
        alias,
        schema,
    })
}

/// Lower a pipeline step by applying it to the current relation.
fn lower_step(
    input: ir::Relation,
    step: &ast::PipelineStep,
    types: &HashMap<String, Vec<ir::Field>>,
    bindings: &HashMap<String, ir::Relation>,
    alias_counter: &mut usize,
) -> Result<ir::Relation, String> {
    match step.name.as_str() {
        "left_join" => lower_join(
            input,
            step,
            types,
            bindings,
            alias_counter,
            ir::JoinKind::Left,
        ),
        "inner_join" | "join" => lower_join(
            input,
            step,
            types,
            bindings,
            alias_counter,
            ir::JoinKind::Inner,
        ),
        "group_by" => lower_group_by(input, step),
        "aggregate" => lower_aggregate(input, step),
        "filter" | "where" | "having" => lower_filter(input, step),
        "select" | "project" => lower_select(input, step),
        "order_by" | "sort" => lower_sort(input, step),
        "limit" => lower_limit(input, step),
        "distinct" => lower_distinct(input, step),
        other => Err(format!("unknown pipeline step `{other}`")),
    }
}

/// Lower a join step: `left_join(right, (l, r) -> condition)`, `inner_join(...)`, etc.
fn lower_join(
    left: ir::Relation,
    step: &ast::PipelineStep,
    types: &HashMap<String, Vec<ir::Field>>,
    bindings: &HashMap<String, ir::Relation>,
    alias_counter: &mut usize,
    kind: ir::JoinKind,
) -> Result<ir::Relation, String> {
    if step.args.len() != 2 {
        return Err(format!(
            "{} expects 2 arguments: right relation and join lambda",
            step.name
        ));
    }

    let right = lower_expr(&step.args[0], types, bindings, alias_counter)?;

    let ast::Expr::Lambda { params, body } = &step.args[1] else {
        return Err(format!("{} second argument must be a lambda", step.name));
    };
    if params.len() != 2 {
        return Err(format!(
            "{} lambda must have exactly 2 parameters",
            step.name
        ));
    }
    let left_alias = &params[0];
    let right_alias = &params[1];

    let left = rename_relation_alias(left, left_alias)?;
    let right = rename_relation_alias(right, right_alias)?;

    let mut scope = Vec::new();
    scope.extend(left.schema().iter().cloned());
    scope.extend(right.schema().iter().cloned());

    let condition = lower_scalar_expr(body, &scope)?;

    let mut schema = Vec::new();
    schema.extend(left.schema().iter().cloned());
    schema.extend(right.schema().iter().cloned());

    Ok(ir::Relation::Join {
        left: Box::new(left),
        right: Box::new(right),
        kind,
        condition,
        schema,
    })
}

/// Lower a `group_by(.COLUMN, ...)` step.
///
/// v0 represents group_by as setting grouping keys on the current relation.
/// Because the SQL form in our target combines group_by + aggregate, we store
/// keys by wrapping in an Aggregate with empty aggregates only if needed later.
/// For simplicity, we encode group keys as an Aggregate node with no aggregates
/// yet and merge it when the next aggregate step arrives.
///
/// To keep the IR simple, we use a special marker: Aggregate with empty
/// aggregates and empty schema placeholder is treated as "pending group keys".
/// Instead of that hack, we lower group_by into an Aggregate that carries keys
/// and placeholder schema; aggregate step will fill it.
fn lower_group_by(input: ir::Relation, step: &ast::PipelineStep) -> Result<ir::Relation, String> {
    if step.args.is_empty() {
        return Err("group_by expects at least one argument".to_string());
    }

    let scope = input.schema().to_vec();
    let mut keys = Vec::new();
    for arg in &step.args {
        let expr = lower_scalar_expr(arg, &scope)?;
        let name = infer_expr_name(arg, &expr);
        keys.push(ir::NamedExpr { name, expr });
    }

    // Represent grouping as a pending aggregate node. The aggregate step will
    // populate aggregates and final schema. If no aggregate follows, this is an
    // incomplete query; SQL generation can report that.
    Ok(ir::Relation::Aggregate {
        input: Box::new(input),
        keys,
        aggregates: Vec::new(),
        schema: Vec::new(), // filled by aggregate step
    })
}

/// Lower an `aggregate { NAME = expr, ... }` step.
fn lower_aggregate(input: ir::Relation, step: &ast::PipelineStep) -> Result<ir::Relation, String> {
    if step.args.len() != 1 {
        return Err("aggregate expects 1 argument: aggregate body".to_string());
    }
    let ast::Expr::AggregateBody { fields } = &step.args[0] else {
        return Err("aggregate argument must be an aggregate body `{ ... }`".to_string());
    };

    // If the input is already a pending Aggregate from group_by, merge into it.
    let (source, keys) = match input {
        ir::Relation::Aggregate {
            input,
            keys,
            aggregates,
            ..
        } => {
            if !aggregates.is_empty() {
                return Err(
                    "aggregate step received an aggregate that already has aggregates".to_string(),
                );
            }
            (*input, keys)
        }
        other => (other, Vec::new()),
    };

    let scope = source.schema().to_vec();
    let mut aggregates = Vec::new();
    for field in fields {
        let expr = lower_scalar_expr(&field.expr, &scope)?;
        aggregates.push(ir::NamedExpr {
            name: field.name.clone(),
            expr,
        });
    }

    ensure_unique_names(
        aggregates.iter().map(|field| field.name.as_str()),
        "aggregate output",
    )?;

    // Build output schema: group keys first, then aggregate outputs.
    let mut schema = Vec::new();
    for key in &keys {
        let ty = infer_expr_type(&key.expr, &scope)?;
        schema.push(ir::Field {
            relation: "agg".to_string(),
            name: key.name.clone(),
            ty,
        });
    }
    for agg in &aggregates {
        let ty = infer_expr_type(&agg.expr, &scope)?;
        schema.push(ir::Field {
            relation: "agg".to_string(),
            name: agg.name.clone(),
            ty,
        });
    }

    Ok(ir::Relation::Aggregate {
        input: Box::new(source),
        keys,
        aggregates,
        schema,
    })
}

/// Lower a `filter(predicate)` step.
fn lower_filter(input: ir::Relation, step: &ast::PipelineStep) -> Result<ir::Relation, String> {
    if step.args.len() != 1 {
        return Err("filter expects 1 argument: predicate expression".to_string());
    }
    let scope = input.schema().to_vec();
    let pred_expr = match &step.args[0] {
        ast::Expr::Lambda { params, body } => {
            if params.len() != 1 {
                return Err("filter lambda must have exactly 1 parameter".to_string());
            }
            // Simple case: lambda param is just a name; we lower body in current scope.
            // For v0, ignore param renaming and resolve against input schema.
            lower_scalar_expr(body, &scope)?
        }
        other => lower_scalar_expr(other, &scope)?,
    };
    let schema = input.schema().to_vec();
    Ok(ir::Relation::Filter {
        input: Box::new(input),
        predicate: pred_expr,
        schema,
    })
}

/// Lower a `select(...)` / `project(...)` step.
///
/// Supports:
/// - `select(.COL, .OTHER)`
/// - `select { OUT = expr, ... }` (aggregate-body-like syntax)
fn lower_select(input: ir::Relation, step: &ast::PipelineStep) -> Result<ir::Relation, String> {
    if step.args.is_empty() {
        return Err("select expects at least one argument".to_string());
    }
    let scope = input.schema().to_vec();

    // Brace-body form: select { NAME = expr, ... }
    if step.args.len() == 1 {
        if let ast::Expr::AggregateBody { fields } = &step.args[0] {
            let mut columns = Vec::new();
            let mut schema = Vec::new();
            for field in fields {
                let expr = lower_scalar_expr(&field.expr, &scope)?;
                let ty = infer_expr_type(&expr, &scope)?;
                schema.push(ir::Field {
                    relation: "sel".to_string(),
                    name: field.name.clone(),
                    ty,
                });
                columns.push(ir::NamedExpr {
                    name: field.name.clone(),
                    expr,
                });
            }
            ensure_unique_names(
                columns.iter().map(|column| column.name.as_str()),
                "select output",
            )?;
            return Ok(ir::Relation::Project {
                input: Box::new(input),
                columns,
                schema,
            });
        }
    }

    // Positional form: select(.COL, expr, ...)
    let mut columns = Vec::new();
    let mut schema = Vec::new();
    for arg in &step.args {
        let expr = lower_scalar_expr(arg, &scope)?;
        let name = infer_expr_name(arg, &expr);
        let ty = infer_expr_type(&expr, &scope)?;
        schema.push(ir::Field {
            relation: "sel".to_string(),
            name: name.clone(),
            ty,
        });
        columns.push(ir::NamedExpr { name, expr });
    }
    ensure_unique_names(
        columns.iter().map(|column| column.name.as_str()),
        "select output",
    )?;
    Ok(ir::Relation::Project {
        input: Box::new(input),
        columns,
        schema,
    })
}

/// Lower an `order_by(...)` / `sort(...)` step.
///
/// Supports `order_by(.COL)` and `order_by(desc(.COL), asc(.COL))`.
fn lower_sort(input: ir::Relation, step: &ast::PipelineStep) -> Result<ir::Relation, String> {
    if step.args.is_empty() {
        return Err("order_by expects at least one argument".to_string());
    }
    let scope = input.schema().to_vec();
    let mut keys = Vec::new();
    for arg in &step.args {
        let (expr_ast, direction) = match arg {
            ast::Expr::Call { name, args } if name == "asc" || name == "desc" => {
                if args.len() != 1 {
                    return Err(format!("{name}() expects 1 argument in order_by"));
                }
                let dir = if name == "desc" {
                    ir::SortDirection::Desc
                } else {
                    ir::SortDirection::Asc
                };
                (&args[0], dir)
            }
            other => (other, ir::SortDirection::Asc),
        };
        let expr = lower_scalar_expr(expr_ast, &scope)?;
        keys.push(ir::SortKey { expr, direction });
    }
    let schema = input.schema().to_vec();
    Ok(ir::Relation::Sort {
        input: Box::new(input),
        keys,
        schema,
    })
}

/// Lower a `limit(n)` step.
fn lower_limit(input: ir::Relation, step: &ast::PipelineStep) -> Result<ir::Relation, String> {
    if step.args.len() != 1 {
        return Err("limit expects 1 argument: integer count".to_string());
    }
    let count = match &step.args[0] {
        ast::Expr::Int(n) if *n >= 0 => *n as usize,
        _ => return Err("limit argument must be a non-negative integer literal".to_string()),
    };
    let schema = input.schema().to_vec();
    Ok(ir::Relation::Limit {
        input: Box::new(input),
        count,
        schema,
    })
}

/// Lower a `distinct()` step.
fn lower_distinct(input: ir::Relation, step: &ast::PipelineStep) -> Result<ir::Relation, String> {
    if !step.args.is_empty() {
        return Err("distinct expects no arguments".to_string());
    }
    let schema = input.schema().to_vec();
    Ok(ir::Relation::Distinct {
        input: Box::new(input),
        schema,
    })
}

/// Lower a scalar AST expression into an IR expression.
///
/// `scope` is the set of fields visible in the current relational context.
fn lower_scalar_expr(expr: &ast::Expr, scope: &[ir::Field]) -> Result<ir::Expr, String> {
    match expr {
        ast::Expr::ColumnRef(name) => resolve_unqualified_column(name, scope),
        ast::Expr::QualifiedColumn { relation, name } => {
            // Validate that the qualified column exists in scope.
            let exists = scope
                .iter()
                .any(|f| f.relation == *relation && f.name == *name);
            if !exists {
                return Err(format!("unknown column `{relation}.{name}`"));
            }
            Ok(ir::Expr::Column {
                relation: relation.clone(),
                name: name.clone(),
            })
        }
        ast::Expr::Call { name, args } => {
            let mut lowered_args = Vec::new();
            for arg in args {
                lowered_args.push(lower_scalar_expr(arg, scope)?);
            }
            Ok(ir::Expr::Call {
                function: name.clone(),
                args: lowered_args,
            })
        }
        ast::Expr::Unary { op, expr } => {
            let expr = lower_scalar_expr(expr, scope)?;
            let op = match op {
                ast::UnaryOp::Not => ir::UnaryOp::Not,
            };
            Ok(ir::Expr::Unary {
                op,
                expr: Box::new(expr),
            })
        }
        ast::Expr::Int(v) => Ok(ir::Expr::Literal(ir::Literal::Int(*v))),
        ast::Expr::String(s) => Ok(ir::Expr::Literal(ir::Literal::String(s.clone()))),
        ast::Expr::Bool(v) => Ok(ir::Expr::Literal(ir::Literal::Bool(*v))),
        ast::Expr::Binary { left, op, right } => {
            let left = lower_scalar_expr(left, scope)?;
            let right = lower_scalar_expr(right, scope)?;
            let op = match op {
                ast::BinaryOp::Eq => ir::BinaryOp::Eq,
                ast::BinaryOp::NotEq => ir::BinaryOp::NotEq,
                ast::BinaryOp::Lt => ir::BinaryOp::Lt,
                ast::BinaryOp::Lte => ir::BinaryOp::Lte,
                ast::BinaryOp::Gt => ir::BinaryOp::Gt,
                ast::BinaryOp::Gte => ir::BinaryOp::Gte,
                ast::BinaryOp::And => ir::BinaryOp::And,
                ast::BinaryOp::Or => ir::BinaryOp::Or,
                ast::BinaryOp::Add => ir::BinaryOp::Add,
                ast::BinaryOp::Sub => ir::BinaryOp::Sub,
                ast::BinaryOp::Mul => ir::BinaryOp::Mul,
                ast::BinaryOp::Div => ir::BinaryOp::Div,
            };
            Ok(ir::Expr::Binary {
                op,
                left: Box::new(left),
                right: Box::new(right),
            })
        }
        other => Err(format!(
            "unsupported scalar expression in v0 lowering: {other:?}"
        )),
    }
}

/// Resolve an unqualified column reference like `.CUSTOMER_ID`.
///
/// An unqualified reference must resolve to exactly one visible field.
fn resolve_unqualified_column(name: &str, scope: &[ir::Field]) -> Result<ir::Expr, String> {
    let matches: Vec<&ir::Field> = scope.iter().filter(|f| f.name == name).collect();
    match matches.as_slice() {
        [] => Err(format!("unknown column `{name}`")),
        [field] => Ok(ir::Expr::Column {
            relation: field.relation.clone(),
            name: field.name.clone(),
        }),
        fields => Err(format!(
            "ambiguous column `.{name}`; qualify it with one of: {}",
            fields
                .iter()
                .map(|field| field.relation.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        )),
    }
}

fn ensure_unique_names<'a>(names: impl Iterator<Item = &'a str>, kind: &str) -> Result<(), String> {
    let mut seen = std::collections::HashSet::new();
    for name in names {
        if !seen.insert(name) {
            return Err(format!("duplicate {kind} name `{name}`"));
        }
    }
    Ok(())
}

/// Infer a reasonable output name for an expression used as a group key.
fn infer_expr_name(arg: &ast::Expr, lowered: &ir::Expr) -> String {
    match arg {
        ast::Expr::ColumnRef(name) => name.clone(),
        ast::Expr::QualifiedColumn { name, .. } => name.clone(),
        _ => match lowered {
            ir::Expr::Column { name, .. } => name.clone(),
            _ => "key".to_string(),
        },
    }
}

/// Infer the scalar type of an IR expression from the visible scope.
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
        }),
        ir::Expr::Call { function, args } => {
            // v0 type rules for built-in aggregates/functions.
            match function.as_str() {
                "avg" => {
                    if args.len() != 1 {
                        return Err("avg expects 1 argument".to_string());
                    }
                    Ok(ir::Type::Decimal)
                }
                "count" => Ok(ir::Type::Int),
                "sum" | "min" | "max" => {
                    if args.len() != 1 {
                        return Err(format!("{function} expects 1 argument"));
                    }
                    // Preserve numeric type when possible; default to Decimal.
                    let ty = infer_expr_type(&args[0], scope)?;
                    Ok(match ty {
                        ir::Type::Int => ir::Type::Int,
                        _ => ir::Type::Decimal,
                    })
                }
                _ => Err(format!("unknown function `{function}` in type inference")),
            }
        }
        ir::Expr::Unary { op, .. } => Ok(match op {
            ir::UnaryOp::Not => ir::Type::Bool,
        }),
        ir::Expr::Binary { op, .. } => Ok(match op {
            ir::BinaryOp::Eq
            | ir::BinaryOp::NotEq
            | ir::BinaryOp::Lt
            | ir::BinaryOp::Lte
            | ir::BinaryOp::Gt
            | ir::BinaryOp::Gte
            | ir::BinaryOp::And
            | ir::BinaryOp::Or => ir::Type::Bool,
            ir::BinaryOp::Add | ir::BinaryOp::Sub | ir::BinaryOp::Mul | ir::BinaryOp::Div => {
                ir::Type::Decimal
            }
        }),
    }
}

/// Rename the exposed alias of a relation.
///
/// v0 supports renaming scans directly. Joins/aggregates have multiple internal
/// aliases and are not renamed as whole relations in this simple pass.
fn rename_relation_alias(rel: ir::Relation, new_alias: &str) -> Result<ir::Relation, String> {
    match rel {
        ir::Relation::Scan {
            table,
            alias: old_alias,
            schema,
        } => {
            let schema = schema
                .into_iter()
                .map(|mut f| {
                    if f.relation == old_alias {
                        f.relation = new_alias.to_string();
                    }
                    f
                })
                .collect();
            Ok(ir::Relation::Scan {
                table,
                alias: new_alias.to_string(),
                schema,
            })
        }
        ir::Relation::Filter { .. }
        | ir::Relation::Project { .. }
        | ir::Relation::Join { .. }
        | ir::Relation::Aggregate { .. }
        | ir::Relation::Sort { .. }
        | ir::Relation::Limit { .. }
        | ir::Relation::Distinct { .. } => {
            Err("v0 lowering only supports renaming scan relations in join inputs".to_string())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse_file;

    #[test]
    fn lowers_v0_example() {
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
|> group_by(c.CUSTOMER_ID)
|> aggregate {
    AVG_AMOUNT = avg(.AMOUNT)
}
"#;
        let ast = parse_file(input).expect("parse");
        let plans = lower_file(&ast).expect("lower");
        assert_eq!(plans.len(), 1);
        assert!(matches!(plans[0], ir::Relation::Aggregate { .. }));
    }

    #[test]
    fn lowers_filter_select_sort_limit() {
        let input = r#"
type Sale = {
    SALE_ID: Int,
    AMOUNT: Decimal
}

let sales = table<Sale>("SALES")

sales
|> filter(.AMOUNT > 10)
|> select(.SALE_ID, .AMOUNT)
|> order_by(desc(.AMOUNT))
|> limit(5)
"#;
        let ast = parse_file(input).expect("parse");
        let plans = lower_file(&ast).expect("lower");
        assert_eq!(plans.len(), 1);
        assert!(matches!(plans[0], ir::Relation::Limit { .. }));
    }
}
