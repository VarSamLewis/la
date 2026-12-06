//! Lower parsed AST into a typed relational IR.
//!
//! This is the v0 lowering pass. It resolves names, assigns relation aliases,
//! tracks schemas through pipeline steps, and produces the typed IR used by SQL
//! generation.

use std::collections::HashMap;

use crate::ast;
use crate::ir;

#[derive(Clone)]
struct VariantInfo {
    enum_name: String,
    fields: Vec<ir::Field>,
}

/// Lower a parsed file into one or more relational queries.
///
/// Top-level expressions produce output queries in source order. Type declarations
/// and let bindings contribute to the environment but do not produce outputs.
pub fn lower_file(file: &ast::File) -> Result<Vec<ir::Relation>, String> {
    let mut types: HashMap<String, Vec<ir::Field>> = HashMap::new();
    let mut enums: HashMap<String, Vec<String>> = HashMap::new();
    let mut variants: HashMap<String, VariantInfo> = HashMap::new();
    let mut bindings: HashMap<String, ir::Relation> = HashMap::new();
    let mut plans = Vec::new();
    let mut alias_counter = 0usize;

    for item in &file.items {
        match item {
            ast::Item::TypeDecl(decl) => match &decl.body {
                ast::TypeDeclBody::Record(_) => {
                    let schema = lower_type_decl(decl, &enums, &variants)?;
                    types.insert(decl.name.clone(), schema);
                }
                ast::TypeDeclBody::Enum(declared_variants) => {
                    if declared_variants.is_empty() {
                        return Err(format!(
                            "enum `{}` must declare at least one variant",
                            decl.name
                        ));
                    }
                    let names = declared_variants
                        .iter()
                        .map(|variant| variant.name.clone())
                        .collect::<Vec<_>>();
                    for variant in declared_variants {
                        if variants.contains_key(&variant.name) {
                            return Err(format!(
                                "enum variant `{}` is declared more than once",
                                variant.name
                            ));
                        }
                        let mut payload = Vec::new();
                        for field in &variant.fields {
                            let ty = ir::Type::from_name(&field.ty.name)
                                .or_else(|| {
                                    enums
                                        .contains_key(&field.ty.name)
                                        .then(|| ir::Type::Adt(field.ty.name.clone()))
                                })
                                .ok_or_else(|| {
                                    format!("unknown payload type `{}`", field.ty.name)
                                })?;
                            payload.push(ir::Field {
                                relation: String::new(),
                                name: field.name.clone(),
                                ty,
                            });
                        }
                        variants.insert(
                            variant.name.clone(),
                            VariantInfo {
                                enum_name: decl.name.clone(),
                                fields: payload,
                            },
                        );
                    }
                    enums.insert(decl.name.clone(), names);
                }
            },
            ast::Item::Let(binding) => {
                let rel = lower_expr(
                    &binding.value,
                    &types,
                    &bindings,
                    &variants,
                    &mut alias_counter,
                )?;
                bindings.insert(binding.name.clone(), rel);
            }
            ast::Item::Expr(expr) => {
                let rel = lower_expr(expr, &types, &bindings, &variants, &mut alias_counter)?;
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
fn lower_type_decl(
    decl: &ast::TypeDecl,
    enums: &HashMap<String, Vec<String>>,
    variants: &HashMap<String, VariantInfo>,
) -> Result<Vec<ir::Field>, String> {
    let mut fields = Vec::new();
    let ast::TypeDeclBody::Record(declared_fields) = &decl.body else {
        return Err(format!(
            "enum `{}` cannot be used as a table schema",
            decl.name
        ));
    };
    for field in declared_fields {
        if let Some(enum_variants) = enums.get(&field.ty.name) {
            let make_definition = |name: &str, names: &[String]| ir::AdtDefinition {
                name: name.to_string(),
                variants: names
                    .iter()
                    .filter_map(|variant_name| {
                        variants.get(variant_name).map(|info| ir::AdtVariant {
                            name: variant_name.clone(),
                            fields: info.fields.clone(),
                        })
                    })
                    .collect(),
            };
            let definitions = enums
                .iter()
                .map(|(name, names)| make_definition(name, names))
                .collect::<Vec<_>>();
            let definition = make_definition(&field.ty.name, enum_variants);
            let mapping =
                crate::physical::flatten_adt_field("", &field.name, &definition, &definitions)?;
            fields.extend(mapping.columns);
            continue;
        }
        let ty = ir::Type::from_name(&field.ty.name)
            .ok_or_else(|| format!("unknown type `{}` in type `{}`", field.ty.name, decl.name))?;
        fields.push(ir::Field {
            relation: String::new(),
            name: field.name.clone(),
            ty,
        });
    }
    crate::physical::validate_unique_physical_names(&fields)?;
    Ok(fields)
}

/// Lower an AST expression into a relational IR node.
fn lower_expr(
    expr: &ast::Expr,
    types: &HashMap<String, Vec<ir::Field>>,
    bindings: &HashMap<String, ir::Relation>,
    variants: &HashMap<String, VariantInfo>,
    alias_counter: &mut usize,
) -> Result<ir::Relation, String> {
    match expr {
        ast::Expr::Ident(name) => bindings
            .get(name)
            .cloned()
            .ok_or_else(|| format!("unknown binding `{name}`")),
        ast::Expr::Table { ty, name } => lower_table(ty, name, types, alias_counter),
        ast::Expr::Pipeline { head, steps } => {
            let mut rel = lower_expr(head, types, bindings, variants, alias_counter)?;
            for step in steps {
                rel = lower_step(rel, step, types, bindings, variants, alias_counter)?;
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
    variants: &HashMap<String, VariantInfo>,
    alias_counter: &mut usize,
) -> Result<ir::Relation, String> {
    match step.name.as_str() {
        "left_join" => lower_join(
            input,
            step,
            types,
            bindings,
            variants,
            alias_counter,
            ir::JoinKind::Left,
        ),
        "inner_join" | "join" => lower_join(
            input,
            step,
            types,
            bindings,
            variants,
            alias_counter,
            ir::JoinKind::Inner,
        ),
        "group_by" => lower_group_by(input, step, variants),
        "aggregate" => lower_aggregate(input, step, variants),
        "filter" | "where" | "having" => lower_filter(input, step, variants),
        "select" | "project" => lower_select(input, step, variants),
        "order_by" | "sort" => lower_sort(input, step, variants),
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
    variants: &HashMap<String, VariantInfo>,
    alias_counter: &mut usize,
    kind: ir::JoinKind,
) -> Result<ir::Relation, String> {
    if step.args.len() != 2 {
        return Err(format!(
            "{} expects 2 arguments: right relation and join lambda",
            step.name
        ));
    }

    let right = lower_expr(&step.args[0], types, bindings, variants, alias_counter)?;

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

    let condition = lower_scalar_expr(body, &scope, variants)?;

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
fn lower_group_by(
    input: ir::Relation,
    step: &ast::PipelineStep,
    variants: &HashMap<String, VariantInfo>,
) -> Result<ir::Relation, String> {
    if step.args.is_empty() {
        return Err("group_by expects at least one argument".to_string());
    }

    let scope = input.schema().to_vec();
    let mut keys = Vec::new();
    for arg in &step.args {
        let expr = lower_scalar_expr(arg, &scope, variants)?;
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
fn lower_aggregate(
    input: ir::Relation,
    step: &ast::PipelineStep,
    variants: &HashMap<String, VariantInfo>,
) -> Result<ir::Relation, String> {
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
        let expr = lower_scalar_expr(&field.expr, &scope, variants)?;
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
fn lower_filter(
    input: ir::Relation,
    step: &ast::PipelineStep,
    variants: &HashMap<String, VariantInfo>,
) -> Result<ir::Relation, String> {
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
            lower_scalar_expr(body, &scope, variants)?
        }
        other => lower_scalar_expr(other, &scope, variants)?,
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
fn lower_select(
    input: ir::Relation,
    step: &ast::PipelineStep,
    variants: &HashMap<String, VariantInfo>,
) -> Result<ir::Relation, String> {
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
                let expr = lower_scalar_expr(&field.expr, &scope, variants)?;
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
        let expr = lower_scalar_expr(arg, &scope, variants)?;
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
fn lower_sort(
    input: ir::Relation,
    step: &ast::PipelineStep,
    variants: &HashMap<String, VariantInfo>,
) -> Result<ir::Relation, String> {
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
        let expr = lower_scalar_expr(expr_ast, &scope, variants)?;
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
fn lower_scalar_expr(
    expr: &ast::Expr,
    scope: &[ir::Field],
    variants: &HashMap<String, VariantInfo>,
) -> Result<ir::Expr, String> {
    lower_scalar_expr_with_bindings(expr, scope, variants, &HashMap::new())
}

fn lower_scalar_expr_with_bindings(
    expr: &ast::Expr,
    scope: &[ir::Field],
    variants: &HashMap<String, VariantInfo>,
    bindings: &HashMap<String, ir::Expr>,
) -> Result<ir::Expr, String> {
    match expr {
        ast::Expr::ColumnRef(name) => resolve_unqualified_column(name, scope),
        ast::Expr::QualifiedColumn { relation, name } => {
            // Validate that the qualified column exists in scope.
            let exists = scope
                .iter()
                .any(|f| f.relation == *relation && f.name == *name);
            if !exists {
                let tag_name = format!("{name}_TAG");
                if scope
                    .iter()
                    .any(|f| f.relation == *relation && f.name == tag_name)
                {
                    return Ok(ir::Expr::Column {
                        relation: relation.clone(),
                        name: tag_name,
                    });
                }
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
                lowered_args.push(lower_scalar_expr_with_bindings(
                    arg, scope, variants, bindings,
                )?);
            }
            Ok(ir::Expr::Call {
                function: name.clone(),
                args: lowered_args,
            })
        }
        ast::Expr::Unary { op, expr } => {
            let expr = lower_scalar_expr_with_bindings(expr, scope, variants, bindings)?;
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
        ast::Expr::Ident(variant) => {
            if let Some(value) = bindings.get(variant) {
                return Ok(value.clone());
            }
            let info = variants
                .get(variant)
                .ok_or_else(|| format!("unknown enum variant `{variant}`"))?;
            if !info.fields.is_empty() {
                return Err(format!("variant `{variant}` requires payload fields"));
            }
            Ok(ir::Expr::Literal(ir::Literal::Enum {
                ty: info.enum_name.clone(),
                variant: variant.clone(),
            }))
        }
        ast::Expr::Binary { left, op, right } => {
            let left = lower_scalar_expr_with_bindings(left, scope, variants, bindings)?;
            let right = lower_scalar_expr_with_bindings(right, scope, variants, bindings)?;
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
        ast::Expr::Constructor { variant, fields } => {
            let info = variants
                .get(variant)
                .ok_or_else(|| format!("unknown variant `{variant}`"))?;
            let mut lowered = Vec::new();
            for (name, value) in fields {
                if lowered
                    .iter()
                    .any(|(existing, _): &(String, ir::Expr)| existing == name)
                {
                    return Err(format!("duplicate constructor field `{name}`"));
                }
                let expected = info
                    .fields
                    .iter()
                    .find(|field| field.name == *name)
                    .ok_or_else(|| format!("variant `{variant}` has no payload field `{name}`"))?;
                let value = lower_scalar_expr_with_bindings(value, scope, variants, bindings)?;
                let actual = infer_expr_type(&value, scope)?;
                if actual != expected.ty {
                    return Err(format!(
                        "constructor field `{name}` expects {}, got {}",
                        expected.ty.as_str(),
                        actual.as_str()
                    ));
                }
                lowered.push((name.clone(), value));
            }
            let missing = info
                .fields
                .iter()
                .filter(|field| !lowered.iter().any(|(name, _)| name == &field.name))
                .map(|field| field.name.clone())
                .collect::<Vec<_>>();
            if !missing.is_empty() {
                return Err(format!(
                    "constructor `{variant}` is missing field(s): {}",
                    missing.join(", ")
                ));
            }
            Ok(ir::Expr::Construct {
                ty: info.enum_name.clone(),
                variant: variant.clone(),
                fields: lowered,
                adt_variants: variants
                    .iter()
                    .filter_map(|(name, variant)| {
                        (variant.enum_name == info.enum_name).then(|| ir::AdtVariant {
                            name: name.clone(),
                            fields: variant.fields.clone(),
                        })
                    })
                    .collect(),
            })
        }
        ast::Expr::Match { subject, arms } => {
            let subject_value =
                lower_scalar_expr_with_bindings(subject, scope, variants, bindings)?;
            let subject_ty = infer_expr_type(&subject_value, scope)?;
            let known_variant = resolved_constructor_value(&subject_value).and_then(|value| {
                if let ir::Expr::Construct { variant, .. } = value {
                    Some(variant.clone())
                } else {
                    None
                }
            });
            let (subject, enum_ty, logical_subject) = match &subject_ty {
                ir::Type::Enum(enum_ty) => (subject_value.clone(), enum_ty.clone(), None),
                ir::Type::Adt(enum_ty) => (
                    ir::Expr::FieldAccess {
                        expr: Box::new(subject_value.clone()),
                        field: "tag".to_string(),
                        ty: ir::Type::Enum(enum_ty.clone()),
                    },
                    enum_ty.clone(),
                    Some(subject_value),
                ),
                _ => return Err("match subject must have an ADT type".to_string()),
            };
            let expected: std::collections::HashSet<&str> = variants
                .iter()
                .filter_map(|(variant, info)| {
                    (info.enum_name == enum_ty
                        && known_variant
                            .as_deref()
                            .is_none_or(|known| known == variant))
                    .then_some(variant.as_str())
                })
                .collect();
            let mut covered = std::collections::HashSet::new();
            let mut lowered_arms = Vec::new();
            let mut result_ty: Option<ir::Type> = None;
            let mut wildcard_covers_rest = false;
            for arm in arms {
                if wildcard_covers_rest {
                    return Err("unreachable match arm after unguarded wildcard".to_string());
                }
                let (arm_variant, arm_fields, info) = match &arm.pattern {
                    ast::MatchPattern::Variant { name, fields } => {
                        let Some(info) =
                            variants.get(name).filter(|info| info.enum_name == enum_ty)
                        else {
                            return Err(format!("`{name}` is not a variant of enum `{enum_ty}`"));
                        };
                        let mut pattern_fields = std::collections::HashSet::new();
                        let mut bindings = std::collections::HashSet::new();
                        for (field_name, binding_name) in fields {
                            if !pattern_fields.insert(field_name) {
                                return Err(format!(
                                    "duplicate payload field `{field_name}` in match pattern"
                                ));
                            }
                            if !bindings.insert(binding_name) {
                                return Err(format!(
                                    "duplicate binding `{binding_name}` in match pattern"
                                ));
                            }
                            if !info.fields.iter().any(|field| field.name == *field_name) {
                                return Err(format!(
                                    "variant `{name}` has no payload field `{field_name}`"
                                ));
                            }
                        }
                        if known_variant.as_deref().is_some_and(|known| known != name) {
                            continue;
                        }
                        (Some(name.clone()), fields.as_slice(), Some(info))
                    }
                    ast::MatchPattern::Wildcard => {
                        if expected.iter().all(|variant| covered.contains(*variant)) {
                            return Err("unreachable wildcard match arm".to_string());
                        }
                        (None, &[][..], None)
                    }
                };
                if let Some(variant) = &arm_variant {
                    if covered.contains(variant.as_str()) {
                        return Err(format!("unreachable duplicate match arm `{variant}`"));
                    }
                    if arm.guard.is_none() {
                        covered.insert(variant.clone());
                    }
                } else if arm.guard.is_none() {
                    wildcard_covers_rest = true;
                }
                let mut arm_bindings = bindings.clone();
                let mut bound_names = std::collections::HashSet::new();
                let mut pattern_fields = std::collections::HashSet::new();
                for (payload_name, binding_name) in arm_fields {
                    if !pattern_fields.insert(payload_name) {
                        return Err(format!(
                            "duplicate payload field `{payload_name}` in match pattern"
                        ));
                    }
                    if !bound_names.insert(binding_name) {
                        return Err(format!(
                            "duplicate binding `{binding_name}` in match pattern"
                        ));
                    }
                    let info = info.expect("variant pattern has variant info");
                    let payload = info
                        .fields
                        .iter()
                        .find(|field| field.name == *payload_name)
                        .ok_or_else(|| {
                            format!(
                                "variant `{}` has no payload field `{payload_name}`",
                                arm_variant.as_deref().unwrap_or("_")
                            )
                        })?;
                    if let Some(logical_subject) = &logical_subject {
                        let payload_struct = ir::Expr::FieldAccess {
                            expr: Box::new(logical_subject.clone()),
                            field: "payload".to_string(),
                            ty: ir::Type::Adt(enum_ty.clone()),
                        };
                        let variant_payload = ir::Expr::FieldAccess {
                            expr: Box::new(payload_struct),
                            field: arm_variant.as_ref().unwrap().clone(),
                            ty: ir::Type::Adt(enum_ty.clone()),
                        };
                        let value = ir::Expr::FieldAccess {
                            expr: Box::new(variant_payload),
                            field: payload_name.clone(),
                            ty: payload.ty.clone(),
                        };
                        arm_bindings.insert(binding_name.clone(), value);
                        continue;
                    }
                    let tag_column = match &subject {
                        ir::Expr::Column { relation, name } => {
                            (relation.clone(), name.trim_end_matches("_TAG").to_string())
                        }
                        _ => {
                            return Err(
                                "payload match currently requires a column reference".to_string()
                            );
                        }
                    };
                    let mut physical_name = format!(
                        "{}_{}_{}",
                        tag_column.1,
                        upper_snake(arm_variant.as_deref().unwrap()),
                        upper_snake(payload_name)
                    );
                    if matches!(payload.ty, ir::Type::Adt(_)) {
                        physical_name.push_str("_TAG");
                    }
                    if !scope
                        .iter()
                        .any(|field| field.relation == tag_column.0 && field.name == physical_name)
                    {
                        return Err(format!(
                            "physical payload column `{physical_name}` is missing from the relation schema"
                        ));
                    }
                    arm_bindings.insert(
                        binding_name.clone(),
                        ir::Expr::Column {
                            relation: tag_column.0.clone(),
                            name: physical_name,
                        },
                    );
                }
                let value =
                    lower_scalar_expr_with_bindings(&arm.value, scope, variants, &arm_bindings)?;
                let guard = arm
                    .guard
                    .as_ref()
                    .map(|guard| {
                        let guard =
                            lower_scalar_expr_with_bindings(guard, scope, variants, &arm_bindings)?;
                        if infer_expr_type(&guard, scope)? != ir::Type::Bool {
                            return Err("match guard must have type Bool".to_string());
                        }
                        Ok(guard)
                    })
                    .transpose()?;
                let ty = infer_expr_type(&value, scope)?;
                if let Some(expected_ty) = &result_ty {
                    if expected_ty != &ty {
                        return Err(format!(
                            "match arms must return the same type, got {} and {}",
                            expected_ty.as_str(),
                            ty.as_str()
                        ));
                    }
                } else {
                    result_ty = Some(ty);
                }
                lowered_arms.push(ir::CaseArm {
                    variant: arm_variant,
                    fields: arm_fields.to_vec(),
                    guard,
                    value,
                });
            }
            let expected_names = expected
                .iter()
                .copied()
                .collect::<std::collections::HashSet<_>>();
            let missing = if wildcard_covers_rest {
                Vec::new()
            } else {
                expected_names
                    .difference(&covered.iter().map(String::as_str).collect())
                    .copied()
                    .collect::<Vec<_>>()
            };
            if !missing.is_empty() {
                return Err(format!(
                    "non-exhaustive match on `{enum_ty}`; missing: {}",
                    missing.join(", ")
                ));
            }
            let invalid = match (&subject_ty, &subject) {
                (ir::Type::Enum(_), ir::Expr::Column { relation, name }) => {
                    let prefix = name.strip_suffix("_TAG").ok_or_else(|| {
                        "matched enum column must use the portable `_TAG` mapping".to_string()
                    })?;
                    Some(Box::new(adt_invariant_violation(
                        &enum_ty, prefix, relation, scope, variants,
                    )?))
                }
                _ => None,
            };
            Ok(ir::Expr::Case {
                subject: Box::new(subject),
                arms: lowered_arms,
                invalid,
            })
        }
        other => Err(format!(
            "unsupported scalar expression in v0 lowering: {other:?}"
        )),
    }
}

fn adt_invariant_violation(
    enum_name: &str,
    prefix: &str,
    relation: &str,
    scope: &[ir::Field],
    variants: &HashMap<String, VariantInfo>,
) -> Result<ir::Expr, String> {
    let tag_name = format!("{prefix}_TAG");
    let tag = scope
        .iter()
        .find(|field| field.relation == relation && field.name.eq_ignore_ascii_case(&tag_name))
        .map(|field| ir::Expr::Column {
            relation: relation.to_string(),
            name: field.name.clone(),
        })
        .ok_or_else(|| format!("missing ADT discriminator column `{tag_name}`"))?;

    let adt_variants = variants
        .iter()
        .filter(|(_, info)| info.enum_name == enum_name)
        .collect::<Vec<_>>();
    if adt_variants.is_empty() {
        return Err(format!("ADT `{enum_name}` has no declared variants"));
    }
    let known_tags = adt_variants
        .iter()
        .map(|(name, _)| ir::Expr::Binary {
            op: ir::BinaryOp::Eq,
            left: Box::new(tag.clone()),
            right: Box::new(ir::Expr::Literal(ir::Literal::Enum {
                ty: enum_name.to_string(),
                variant: (*name).clone(),
            })),
        })
        .collect::<Vec<_>>();
    let unknown_tag = ir::Expr::Binary {
        op: ir::BinaryOp::Or,
        left: Box::new(ir::Expr::IsNull {
            expr: Box::new(tag.clone()),
            negated: false,
        }),
        right: Box::new(ir::Expr::Unary {
            op: ir::UnaryOp::Not,
            expr: Box::new(combine_bool(known_tags, ir::BinaryOp::Or)),
        }),
    };

    let mut invalid_cases = vec![unknown_tag];
    for (variant_name, info) in &adt_variants {
        let active_tag = ir::Expr::Binary {
            op: ir::BinaryOp::Eq,
            left: Box::new(tag.clone()),
            right: Box::new(ir::Expr::Literal(ir::Literal::Enum {
                ty: enum_name.to_string(),
                variant: (*variant_name).clone(),
            })),
        };
        let mut payload_invalid = Vec::new();
        for payload in &info.fields {
            let payload_prefix = format!(
                "{}_{}_{}",
                prefix,
                upper_snake(variant_name),
                upper_snake(&payload.name)
            );
            if let ir::Type::Adt(nested_name) = &payload.ty {
                payload_invalid.push(adt_invariant_violation(
                    nested_name,
                    &payload_prefix,
                    relation,
                    scope,
                    variants,
                )?);
            } else {
                let column = scope
                    .iter()
                    .find(|field| {
                        field.relation == relation
                            && field.name.eq_ignore_ascii_case(&payload_prefix)
                    })
                    .ok_or_else(|| format!("missing payload column `{payload_prefix}`"))?;
                payload_invalid.push(ir::Expr::IsNull {
                    expr: Box::new(ir::Expr::Column {
                        relation: relation.to_string(),
                        name: column.name.clone(),
                    }),
                    negated: false,
                });
            }
        }
        for (other_name, _) in &adt_variants {
            if other_name == variant_name {
                continue;
            }
            let other_prefix = format!("{}_{}_", prefix, upper_snake(other_name));
            payload_invalid.extend(
                scope
                    .iter()
                    .filter(|field| {
                        field.relation == relation
                            && field.name.to_ascii_uppercase().starts_with(&other_prefix)
                    })
                    .map(|field| ir::Expr::IsNull {
                        expr: Box::new(ir::Expr::Column {
                            relation: relation.to_string(),
                            name: field.name.clone(),
                        }),
                        negated: true,
                    }),
            );
        }
        if !payload_invalid.is_empty() {
            invalid_cases.push(ir::Expr::Binary {
                op: ir::BinaryOp::And,
                left: Box::new(active_tag),
                right: Box::new(combine_bool(payload_invalid, ir::BinaryOp::Or)),
            });
        }
    }
    Ok(combine_bool(invalid_cases, ir::BinaryOp::Or))
}

fn combine_bool(mut expressions: Vec<ir::Expr>, op: ir::BinaryOp) -> ir::Expr {
    let Some(first) = expressions.pop() else {
        return ir::Expr::Literal(ir::Literal::Bool(false));
    };
    expressions
        .into_iter()
        .rev()
        .fold(first, |right, left| ir::Expr::Binary {
            op: op.clone(),
            left: Box::new(left),
            right: Box::new(right),
        })
}

/// Resolve statically known ADT values through nested constructor field access.
fn resolved_constructor_value(expr: &ir::Expr) -> Option<&ir::Expr> {
    match expr {
        ir::Expr::Construct { .. } => Some(expr),
        ir::Expr::FieldAccess {
            expr: parent,
            field,
            ..
        } => {
            let constructor = resolved_constructor_value(parent)?;
            let ir::Expr::Construct { fields, .. } = constructor else {
                return None;
            };
            if field == "tag" || field == "payload" {
                return Some(constructor);
            }
            fields
                .iter()
                .find(|(name, _)| name == field)
                .and_then(|(_, value)| resolved_constructor_value(value))
        }
        _ => None,
    }
}

fn upper_snake(name: &str) -> String {
    let mut result = String::new();
    let chars = name.chars().collect::<Vec<_>>();
    for (index, ch) in chars.iter().enumerate() {
        if ch.is_ascii_uppercase()
            && index > 0
            && (chars[index - 1].is_ascii_lowercase()
                || (chars[index - 1].is_ascii_uppercase()
                    && chars
                        .get(index + 1)
                        .is_some_and(|next| next.is_ascii_lowercase())))
            && !result.ends_with('_')
        {
            result.push('_');
        }
        result.push(ch.to_ascii_uppercase());
    }
    result
}

/// Resolve an unqualified column reference like `.CUSTOMER_ID`.
///
/// An unqualified reference must resolve to exactly one visible field.
fn resolve_unqualified_column(name: &str, scope: &[ir::Field]) -> Result<ir::Expr, String> {
    let matches: Vec<&ir::Field> = scope.iter().filter(|f| f.name == name).collect();
    match matches.as_slice() {
        [] => {
            let tag_name = format!("{name}_TAG");
            scope
                .iter()
                .find(|field| field.name == tag_name)
                .map(|field| ir::Expr::Column {
                    relation: field.relation.clone(),
                    name: field.name.clone(),
                })
                .ok_or_else(|| format!("unknown column `{name}`"))
        }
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
            ir::Literal::Enum { ty, .. } => ir::Type::Enum(ty.clone()),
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
        ir::Expr::Case { arms, .. } => arms
            .first()
            .map(|arm| infer_expr_type(&arm.value, scope))
            .unwrap_or_else(|| Err("match requires at least one arm".to_string())),
        ir::Expr::Construct { ty, .. } => Ok(ir::Type::Adt(ty.clone())),
        ir::Expr::IsNull { .. } => Ok(ir::Type::Bool),
        ir::Expr::FieldAccess { ty, .. } => Ok(ty.clone()),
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

    #[test]
    fn lowers_enum_constructor_as_a_typed_sql_literal() {
        let input = r#"
type Status = Pending | Completed | Cancelled

type Task = {
    ID: Int,
    STATUS: Status
}

let tasks = table<Task>("TASKS")

tasks
|> filter(.STATUS == Completed)
"#;
        let ast = parse_file(input).expect("parse");
        let plans = lower_file(&ast).expect("lower");
        let ir::Relation::Filter {
            predicate, schema, ..
        } = &plans[0]
        else {
            panic!("expected filter plan");
        };
        assert_eq!(schema[1].name, "STATUS_TAG");
        assert_eq!(schema[1].ty, ir::Type::Enum("Status".to_string()));
        assert!(matches!(
            predicate,
            ir::Expr::Binary { right, .. }
                if matches!(right.as_ref(), ir::Expr::Literal(ir::Literal::Enum { ty, variant }) if ty == "Status" && variant == "Completed")
        ));
    }

    #[test]
    fn lowers_exhaustive_enum_match_to_case() {
        let input = r#"
type Status = Pending | Completed

type Task = {
    STATUS: Status
}

let tasks = table<Task>("TASKS")

tasks
|> select {
    LABEL = match .STATUS {
        Pending -> "open",
        Completed -> "done"
    }
}
"#;
        let plans = lower_file(&parse_file(input).expect("parse")).expect("lower");
        let sql = crate::sql::emit_sql(&plans[0]).expect("sql");
        assert!(sql.contains(
            "CASE t0.STATUS_TAG WHEN 'Pending' THEN 'open' WHEN 'Completed' THEN 'done' END) END AS LABEL"
        ), "{sql}");
    }

    #[test]
    fn rejects_non_exhaustive_enum_match() {
        let input = r#"
type Status = Pending | Completed
type Task = { STATUS: Status }
let tasks = table<Task>("TASKS")
tasks |> filter(match .STATUS { Pending -> true })
"#;
        let err = lower_file(&parse_file(input).expect("parse")).expect_err("must reject match");
        assert!(err.contains("non-exhaustive match"));
    }

    #[test]
    fn lowers_nested_payload_matches_and_constructor_expressions() {
        let input = r#"
type Contact = Email { address: String } | Phone { number: String }
type Payment = Card { billing: Contact } | BankTransfer { reference: String }
type Invoice = { PAYMENT: Payment }
let invoices = table<Invoice>("INVOICES")
invoices |> select {
    CONTACT = match .PAYMENT {
        Card { billing } -> match billing {
            Email { address } -> address,
            Phone { number } -> number
        },
        BankTransfer { reference } -> reference
    },
    CREATED = Card { billing = Email { address = "new@example.com" } }
}
"#;
        let plans = lower_file(&parse_file(input).expect("parse")).expect("lower");
        let sql = crate::sql::emit_sql(&plans[0]).expect("SQL emission");
        assert!(sql.contains("PAYMENT_CARD_BILLING_TAG"));
        assert!(sql.contains("PAYMENT_CARD_BILLING_EMAIL_ADDRESS"));
        assert!(sql.contains("struct_pack(tag := 'Card'"));
        assert!(sql.contains("struct_pack(tag := 'Email'"));
    }

    #[test]
    fn match_payload_bindings_work_inside_expressions() {
        let input = r#"
type Outcome = Success { amount: Int } | Failure { code: Int }
type Row = { RESULT: Outcome }
let rows = table<Row>("ROWS")
rows |> select {
    VALUE = match .RESULT {
        Success { amount } -> amount + 1,
        Failure { code } -> code + 0
    }
}
"#;
        let plans = lower_file(&parse_file(input).expect("parse")).expect("lower");
        let sql = crate::sql::emit_sql(&plans[0]).expect("SQL emission");
        assert!(sql.contains("RESULT_SUCCESS_AMOUNT + 1"));
        assert!(sql.contains("RESULT_FAILURE_CODE + 0"));
    }

    #[test]
    fn supports_match_guards_and_wildcards() {
        let input = r#"
type Outcome = Success { amount: Int } | Failure { code: Int }
type Row = { RESULT: Outcome }
let rows = table<Row>("ROWS")
rows |> select {
    VALUE = match .RESULT {
        Success { amount } if amount > 0 -> amount,
        _ -> 0
    }
}
"#;
        let plans = lower_file(&parse_file(input).expect("parse")).expect("lower");
        let sql = crate::sql::emit_sql(&plans[0]).expect("SQL emission");
        assert!(
            sql.contains("WHEN (t0.RESULT_TAG = 'Success') AND ((t0.RESULT_SUCCESS_AMOUNT > 0))"),
            "{sql}"
        );
        assert!(sql.contains("WHEN TRUE THEN 0"));
    }

    #[test]
    fn guarded_variant_does_not_count_as_exhaustive() {
        let input = r#"
type Outcome = Success { amount: Int } | Failure { code: Int }
type Row = { RESULT: Outcome }
let rows = table<Row>("ROWS")
rows |> select {
    VALUE = match .RESULT {
        Success { amount } if amount > 0 -> amount,
        Failure { code } -> code
    }
}
"#;
        let error = lower_file(&parse_file(input).expect("parse")).expect_err("must be partial");
        assert!(error.contains("non-exhaustive match"));
    }

    #[test]
    fn matches_constructor_expressions_and_nested_values() {
        let input = r#"
type Contact = Email { address: String } | Phone { number: String }
type Payment = Card { billing: Contact } | BankTransfer { reference: String }
type Invoice = { ID: Int }
let invoices = table<Invoice>("INVOICES")
invoices |> select {
    VALUE = match Card { billing = Email { address = "x@example.com" } } {
        Card { billing } -> match billing {
            Email { address } -> address,
            Phone { number } -> number
        },
        BankTransfer { reference } -> reference
    }
}
"#;
        let plans = lower_file(&parse_file(input).expect("parse")).expect("lower");
        let sql = crate::sql::emit_sql(&plans[0]).expect("SQL emission");
        assert!(sql.contains("'Card'"));
        assert!(sql.contains("'Email'"));
        assert!(sql.contains("payload"));
    }
}
