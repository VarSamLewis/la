//! Lower parsed AST into a typed relational IR.
//!
//! This is the v0 lowering pass. It resolves names, assigns relation aliases,
//! tracks schemas through pipeline steps, and produces the typed IR used by SQL
//! generation.

use std::collections::HashMap;

use crate::ast;
use crate::ir;
use crate::typing::infer_expr_type;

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
    let plans = lower_submission(file)?;
    if plans.is_empty() {
        return Err("file does not contain a query expression".to_string());
    }
    Ok(plans)
}

/// Lower interactive source, permitting declaration-only submissions.
pub fn lower_submission(file: &ast::File) -> Result<Vec<ir::Relation>, String> {
    let mut types: HashMap<String, Vec<ir::Field>> = HashMap::new();
    let mut enums: HashMap<String, Vec<String>> = HashMap::new();
    let mut variants: HashMap<String, VariantInfo> = HashMap::new();
    let mut aliases: HashMap<String, String> = HashMap::new();
    let mut bindings: HashMap<String, ir::Relation> = HashMap::new();
    let mut plans = Vec::new();
    let mut alias_counter = 0usize;

    for item in &file.items {
        if let ast::Item::TypeDecl(decl) = item {
            if let ast::TypeDeclBody::Alias(target) = &decl.body {
                if aliases
                    .insert(decl.name.clone(), target.name.clone())
                    .is_some()
                {
                    return Err(format!("duplicate type `{}`", decl.name));
                }
            }
        }
    }

    let mut functions: HashMap<String, ast::FunctionDecl> = HashMap::new();
    // Signatures are collected before lowering queries so declarations can be
    // called regardless of their position in the file.
    for item in &file.items {
        if let ast::Item::Function(function) = item {
            if functions
                .insert(function.name.clone(), function.clone())
                .is_some()
            {
                return Err(format!("duplicate function `{}`", function.name));
            }
            let mut names = std::collections::HashSet::new();
            for param in &function.params {
                if !names.insert(&param.name) {
                    return Err(format!(
                        "duplicate parameter `{}` in function `{}`",
                        param.name, function.name
                    ));
                }
                if ir::Type::from_name(&param.ty.name).is_none()
                    && !is_table_type(&param.ty.name)
                    && !is_function_type(&param.ty.name)
                    && !is_row_type(&param.ty.name)
                {
                    return Err(format!(
                        "unsupported scalar parameter type `{}` in function `{}`",
                        param.ty.name, function.name
                    ));
                }
            }
            if let Some(ret) = &function.return_type {
                if ir::Type::from_name(&ret.name).is_none() && !is_table_type(&ret.name) {
                    return Err(format!(
                        "unsupported scalar return type `{}` in function `{}`",
                        ret.name, function.name
                    ));
                }
            }
        }
    }
    for function in functions.values() {
        if is_relational_function(function) {
            let is_named_table = function.params.iter().any(|p| is_table_type(&p.ty.name));
            if is_named_table
                && !function
                    .return_type
                    .as_ref()
                    .is_some_and(|ret| is_table_type(&ret.name))
            {
                return Err(format!(
                    "relational function `{}` must declare a Table<T> return type",
                    function.name
                ));
            }
            let ast::Expr::Pipeline { head, .. } = &function.body else {
                return Err(format!(
                    "relational function `{}` body must be a pipeline",
                    function.name
                ));
            };
            if !matches!(head.as_ref(), ast::Expr::Ident(param) if param == &function.params[0].name)
            {
                return Err(format!(
                    "relational function `{}` must start its pipeline with parameter `{}`",
                    function.name, function.params[0].name
                ));
            }
            continue;
        }
        if function.params.iter().any(|p| is_function_type(&p.ty.name)) {
            continue;
        }
        if function.params.iter().any(|p| is_row_type(&p.ty.name)) {
            return Err(format!(
                "untyped parameter in `{}` is only supported for relational row-polymorphic functions",
                function.name
            ));
        }
        let ty = infer_function_type(function, &functions, &mut Vec::new())?;
        if let Some(expected) = &function.return_type {
            let expected = ir::Type::from_name(&expected.name).unwrap();
            if !expected.accepts(&ty) {
                return Err(format!(
                    "function `{}` declares return type {:?}, but its body returns {:?}",
                    function.name, expected, ty
                ));
            }
        }
    }

    for item in &file.items {
        match item {
            ast::Item::Function(_) => {}
            ast::Item::TypeDecl(decl) => match &decl.body {
                ast::TypeDeclBody::Record(_) => {
                    let schema = lower_type_decl(decl, &enums, &variants, &aliases)?;
                    types.insert(decl.name.clone(), schema);
                }
                ast::TypeDeclBody::Alias(_) => {}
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
                            let nullable = field.ty.name.ends_with('?');
                            let resolved =
                                resolve_type_name(field.ty.name.trim_end_matches('?'), &aliases)?;
                            let nullable = nullable || resolved.ends_with('?');
                            let resolved = resolved.trim_end_matches('?');
                            let ty = ir::Type::from_name(resolved)
                                .or_else(|| {
                                    enums
                                        .contains_key(resolved)
                                        .then(|| ir::Type::Adt(resolved.to_string()))
                                })
                                .ok_or_else(|| {
                                    format!("unknown payload type `{}`", field.ty.name)
                                })?;
                            payload.push(ir::Field {
                                relation: String::new(),
                                name: field.name.clone(),
                                ty: if nullable { ty.nullable() } else { ty },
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
                let value = expand_functions(&binding.value, &functions, &mut Vec::new())?;
                let rel = lower_expr(&value, &types, &bindings, &variants, &mut alias_counter)?;
                bindings.insert(binding.name.clone(), rel);
            }
            ast::Item::Expr(expr) => {
                let expanded = expand_functions(expr, &functions, &mut Vec::new())?;
                let rel = lower_expr(&expanded, &types, &bindings, &variants, &mut alias_counter)?;
                plans.push(rel);
            }
        }
    }

    plans.iter().map(crate::numeric::lower_plan).collect()
}

fn is_table_type(name: &str) -> bool {
    name.starts_with("Table<") && name.ends_with('>')
}

fn lower_unary_op(op: &ast::UnaryOp) -> ir::UnaryOp {
    match op {
        ast::UnaryOp::Not => ir::UnaryOp::Not,
        ast::UnaryOp::Plus => ir::UnaryOp::Plus,
        ast::UnaryOp::Minus => ir::UnaryOp::Minus,
    }
}

fn lower_binary_op(op: &ast::BinaryOp) -> ir::BinaryOp {
    match op {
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
    }
}

fn is_function_type(name: &str) -> bool {
    name == "Function"
}

fn is_row_type(name: &str) -> bool {
    name == "_"
}

fn is_relational_function(function: &ast::FunctionDecl) -> bool {
    let Some(input) = function.params.first() else {
        return false;
    };
    (is_table_type(&input.ty.name)
        || (is_row_type(&input.ty.name) && matches!(function.body, ast::Expr::Pipeline { .. })))
        && function.params.iter().all(|param| {
            is_table_type(&param.ty.name)
                || is_row_type(&param.ty.name)
                || is_function_type(&param.ty.name)
        })
}

fn infer_function_type(
    function: &ast::FunctionDecl,
    functions: &HashMap<String, ast::FunctionDecl>,
    stack: &mut Vec<String>,
) -> Result<ir::Type, String> {
    if stack.contains(&function.name) {
        return Err(format!(
            "recursive function `{}` is not supported",
            function.name
        ));
    }
    stack.push(function.name.clone());
    let params = function
        .params
        .iter()
        .map(|p| {
            (
                p.name.as_str(),
                ir::Type::from_name(&p.ty.name).expect("validated parameter type"),
            )
        })
        .collect::<HashMap<_, _>>();
    let result = infer_function_expr(&function.body, &params, functions, stack);
    stack.pop();
    result
}

fn infer_function_expr(
    expr: &ast::Expr,
    params: &HashMap<&str, ir::Type>,
    functions: &HashMap<String, ast::FunctionDecl>,
    stack: &mut Vec<String>,
) -> Result<ir::Type, String> {
    use ast::Expr as E;
    match expr {
        E::Ident(name) => params
            .get(name.as_str())
            .cloned()
            .ok_or_else(|| format!("unknown scalar parameter `{name}` in function body")),
        E::Int(_) => Ok(ir::Type::Int),
        E::Decimal(_) => Ok(ir::Type::Decimal),
        E::Float(_) => Ok(ir::Type::Float),
        E::String(_) => Ok(ir::Type::String),
        E::Bool(_) => Ok(ir::Type::Bool),
        E::Binary { left, op, right } => {
            if matches!(op, ast::BinaryOp::Eq | ast::BinaryOp::NotEq)
                && (matches!(left.as_ref(), E::Null) || matches!(right.as_ref(), E::Null))
            {
                let value = if matches!(left.as_ref(), E::Null) {
                    right
                } else {
                    left
                };
                infer_function_expr(value, params, functions, stack)?;
                return Ok(ir::Type::Bool);
            }
            let l = infer_function_expr(left, params, functions, stack)?;
            let r = infer_function_expr(right, params, functions, stack)?;
            crate::typing::binary(&lower_binary_op(op), l, r)
        }
        E::Unary { op, expr } => crate::typing::unary(
            &lower_unary_op(op),
            infer_function_expr(expr, params, functions, stack)?,
        ),
        E::If {
            condition,
            then_branch,
            else_branch,
        } => {
            if infer_function_expr(condition, params, functions, stack)?.base() != &ir::Type::Bool {
                return Err("if condition must have type Bool".into());
            }
            let a = infer_function_expr(then_branch, params, functions, stack)?;
            let b = infer_function_expr(else_branch, params, functions, stack)?;
            crate::typing::common(&a, &b)
        }
        E::Call { name, args } if functions.contains_key(name) => {
            let target = &functions[name];
            if is_relational_function(target) {
                return Err(format!(
                    "relational function `{name}` cannot be called from a scalar expression"
                ));
            }
            if args.len() != target.params.len() {
                return Err(format!(
                    "function `{name}` expects {} argument(s), got {}",
                    target.params.len(),
                    args.len()
                ));
            }
            for (arg, param) in args.iter().zip(&target.params) {
                let got = infer_function_expr(arg, params, functions, stack)?;
                let expected = ir::Type::from_name(&param.ty.name).unwrap();
                if !expected.accepts(&got) {
                    return Err(format!(
                        "argument `{}` to `{name}` expects {:?}, got {:?}",
                        param.name, expected, got
                    ));
                }
            }
            if stack.contains(name) {
                return target
                    .return_type
                    .as_ref()
                    .and_then(|ty| ir::Type::from_name(&ty.name))
                    .ok_or_else(|| {
                        format!("recursive function `{name}` must declare a return type")
                    });
            }
            infer_function_type(target, functions, stack)
        }
        E::Call { name, args } => crate::typing::call(
            name,
            &args
                .iter()
                .map(|arg| infer_function_expr(arg, params, functions, stack))
                .collect::<Result<Vec<_>, _>>()?,
        ),
        _ => Err("function body must be a pure scalar expression over its parameters".to_string()),
    }
}

/// Expand pure scalar function calls before relational lowering. This keeps the
/// IR and SQL backend independent of source-level function declarations.
fn expand_functions(
    expr: &ast::Expr,
    functions: &HashMap<String, ast::FunctionDecl>,
    stack: &mut Vec<String>,
) -> Result<ast::Expr, String> {
    fn go(
        expr: &ast::Expr,
        functions: &HashMap<String, ast::FunctionDecl>,
        stack: &mut Vec<String>,
        env: &HashMap<String, ast::Expr>,
    ) -> Result<ast::Expr, String> {
        use ast::Expr as E;
        Ok(match expr {
            E::Ident(name) if env.contains_key(name) => env[name].clone(),
            E::Call { name, args } if env.contains_key(name) => {
                let args = args
                    .iter()
                    .map(|arg| go(arg, functions, stack, env))
                    .collect::<Result<Vec<_>, _>>()?;
                apply_function_value(&env[name], &args, functions, stack, env)?
            }
            E::Call { name, args } if functions.contains_key(name) => {
                let function = &functions[name];
                if is_relational_function(function) {
                    return Err(format!(
                        "relational function `{name}` must be applied in a pipeline"
                    ));
                }
                if args.len() != function.params.len() {
                    return Err(format!(
                        "function `{name}` expects {} argument(s), got {}",
                        function.params.len(),
                        args.len()
                    ));
                }
                let args = args
                    .iter()
                    .map(|arg| go(arg, functions, stack, env))
                    .collect::<Result<Vec<_>, _>>()?;
                let mut fuel = 10_000usize;
                if let Some(value) = eval_const_function(name, &args, functions, &mut fuel)? {
                    return Ok(value);
                }
                if stack.contains(name) {
                    let mut fuel = 10_000usize;
                    return eval_const_function(name, &args, functions, &mut fuel)?.ok_or_else(|| {
                        format!("recursive function `{name}` requires compile-time constant arguments; runtime recursion cannot be represented in SQL")
                    });
                }
                for (param, arg) in function.params.iter().zip(&args) {
                    if is_function_type(&param.ty.name) && !is_function_value(arg, functions) {
                        return Err(format!(
                            "argument `{}` to `{}` must be a statically known function name",
                            param.name, function.name
                        ));
                    }
                }
                let mut checks = function
                    .params
                    .iter()
                    .zip(&args)
                    .filter_map(|(param, arg)| {
                        ir::Type::from_name(&param.ty.name).map(|_| (arg.clone(), param.ty.clone()))
                    })
                    .collect::<Vec<_>>();
                let mut local = HashMap::new();
                for (param, arg) in function.params.iter().zip(args) {
                    local.insert(param.name.clone(), arg);
                }
                stack.push(name.clone());
                let body = go(&function.body, functions, stack, &local)?;
                stack.pop();
                if let Some(ret) = &function.return_type
                    && ir::Type::from_name(&ret.name).is_some()
                {
                    checks.push((body.clone(), ret.clone()));
                }
                E::FunctionInline {
                    body: Box::new(body),
                    checks,
                }
            }
            E::Call { name, args } => E::Call {
                name: name.clone(),
                args: args
                    .iter()
                    .map(|x| go(x, functions, stack, env))
                    .collect::<Result<_, _>>()?,
            },
            E::FunctionInline { body, checks } => E::FunctionInline {
                body: Box::new(go(body, functions, stack, env)?),
                checks: checks
                    .iter()
                    .map(|(expr, ty)| Ok((go(expr, functions, stack, env)?, ty.clone())))
                    .collect::<Result<_, String>>()?,
            },
            E::Binary { left, op, right } => E::Binary {
                left: Box::new(go(left, functions, stack, env)?),
                op: op.clone(),
                right: Box::new(go(right, functions, stack, env)?),
            },
            E::Unary { op, expr } => E::Unary {
                op: op.clone(),
                expr: Box::new(go(expr, functions, stack, env)?),
            },
            E::If {
                condition,
                then_branch,
                else_branch,
            } => E::If {
                condition: Box::new(go(condition, functions, stack, env)?),
                then_branch: Box::new(go(then_branch, functions, stack, env)?),
                else_branch: Box::new(go(else_branch, functions, stack, env)?),
            },
            E::Pipeline { head, steps } => {
                let head = go(head, functions, stack, env)?;
                let mut expanded_steps = Vec::new();
                for step in steps {
                    let relational = functions
                        .get(&step.name)
                        .filter(|function| is_relational_function(function));
                    if let Some(function) = relational {
                        if step.args.len() + 1 != function.params.len() {
                            return Err(format!(
                                "relational function `{}` expects {} additional pipeline argument(s)",
                                function.name,
                                function.params.len() - 1
                            ));
                        }
                        let E::Pipeline {
                            head: function_head,
                            steps: body_steps,
                        } = &function.body
                        else {
                            return Err(format!(
                                "relational function `{}` body must be a pipeline",
                                function.name
                            ));
                        };
                        if !matches!(function_head.as_ref(), E::Ident(param) if param == &function.params[0].name)
                        {
                            return Err(format!(
                                "relational function `{}` must start its pipeline with parameter `{}`",
                                function.name, function.params[0].name
                            ));
                        }
                        if stack.contains(&function.name) {
                            return Err(format!(
                                "recursive function `{}` is not supported",
                                function.name
                            ));
                        }
                        let mut relational_env = env.clone();
                        for (param, arg) in function.params.iter().skip(1).zip(&step.args) {
                            let value = go(arg, functions, stack, env)?;
                            if is_function_type(&param.ty.name)
                                && !is_function_value(&value, functions)
                            {
                                return Err(format!(
                                    "argument `{}` to `{}` must be a statically known function name",
                                    param.name, function.name
                                ));
                            }
                            relational_env.insert(param.name.clone(), value);
                        }
                        stack.push(function.name.clone());
                        if is_table_type(&function.params[0].ty.name) {
                            expanded_steps.push(table_contract_step(&function.params[0].ty));
                        }
                        for body_step in body_steps {
                            let nested_pipeline = E::Pipeline {
                                head: Box::new(E::Ident(function.params[0].name.clone())),
                                steps: vec![body_step.clone()],
                            };
                            let expanded = go(&nested_pipeline, functions, stack, &relational_env)?;
                            let E::Pipeline { steps, .. } = expanded else {
                                unreachable!()
                            };
                            expanded_steps.extend(steps);
                        }
                        if let Some(ret) = &function.return_type
                            && is_table_type(&ret.name)
                        {
                            expanded_steps.push(table_contract_step(ret));
                        }
                        stack.pop();
                    } else {
                        expanded_steps.push(ast::PipelineStep {
                            name: step.name.clone(),
                            args: step
                                .args
                                .iter()
                                .map(|a| go(a, functions, stack, env))
                                .collect::<Result<_, _>>()?,
                        });
                    }
                }
                E::Pipeline {
                    head: Box::new(head),
                    steps: expanded_steps,
                }
            }
            E::AggregateBody { fields } => E::AggregateBody {
                fields: fields
                    .iter()
                    .map(|f| {
                        Ok(ast::AggregateField {
                            name: f.name.clone(),
                            expr: go(&f.expr, functions, stack, env)?,
                        })
                    })
                    .collect::<Result<_, String>>()?,
            },
            E::Lambda { params, body } => {
                let mut captured = env.clone();
                for param in params {
                    captured.remove(param);
                }
                E::Lambda {
                    params: params.clone(),
                    body: Box::new(go(body, functions, stack, &captured)?),
                }
            }
            E::Match { subject, arms } => E::Match {
                subject: Box::new(go(subject, functions, stack, env)?),
                arms: arms
                    .iter()
                    .map(|a| {
                        Ok(ast::MatchArm {
                            pattern: a.pattern.clone(),
                            guard: a
                                .guard
                                .as_ref()
                                .map(|g| go(g, functions, stack, env).map(Box::new))
                                .transpose()?,
                            value: go(&a.value, functions, stack, env)?,
                        })
                    })
                    .collect::<Result<_, String>>()?,
            },
            E::Constructor { variant, fields } => E::Constructor {
                variant: variant.clone(),
                fields: fields
                    .iter()
                    .map(|(n, v)| Ok((n.clone(), go(v, functions, stack, env)?)))
                    .collect::<Result<_, String>>()?,
            },
            E::Ident(_)
            | E::String(_)
            | E::Int(_)
            | E::Decimal(_)
            | E::Float(_)
            | E::Bool(_)
            | E::Null
            | E::ColumnRef(_)
            | E::QualifiedColumn { .. }
            | E::Table { .. } => expr.clone(),
        })
    }

    fn apply_function_value(
        value: &ast::Expr,
        args: &[ast::Expr],
        functions: &HashMap<String, ast::FunctionDecl>,
        stack: &mut Vec<String>,
        env: &HashMap<String, ast::Expr>,
    ) -> Result<ast::Expr, String> {
        use ast::Expr as E;
        match value {
            E::Ident(name) if functions.contains_key(name) => go(
                &E::Call {
                    name: name.clone(),
                    args: args.to_vec(),
                },
                functions,
                stack,
                env,
            ),
            E::Lambda { params, body } => {
                if params.len() != args.len() {
                    return Err(format!(
                        "lambda expects {} argument(s), got {}",
                        params.len(),
                        args.len()
                    ));
                }
                let local = params
                    .iter()
                    .cloned()
                    .zip(args.iter().cloned())
                    .collect::<HashMap<_, _>>();
                go(body, functions, stack, &local)
            }
            E::If {
                condition,
                then_branch,
                else_branch,
            } => Ok(E::If {
                condition: Box::new(go(condition, functions, stack, env)?),
                then_branch: Box::new(apply_function_value(
                    then_branch,
                    args,
                    functions,
                    stack,
                    env,
                )?),
                else_branch: Box::new(apply_function_value(
                    else_branch,
                    args,
                    functions,
                    stack,
                    env,
                )?),
            }),
            _ => Err("function value must resolve to a named function or lambda".to_string()),
        }
    }

    go(expr, functions, stack, &HashMap::new())
}

fn is_function_value(expr: &ast::Expr, functions: &HashMap<String, ast::FunctionDecl>) -> bool {
    match expr {
        ast::Expr::Ident(name) => functions.contains_key(name),
        ast::Expr::Lambda { .. } => true,
        ast::Expr::If {
            then_branch,
            else_branch,
            ..
        } => is_function_value(then_branch, functions) && is_function_value(else_branch, functions),
        _ => false,
    }
}

/// Evaluate recursive scalar calls only when all arguments are compile-time
/// constants. This permits pure recursion without introducing a database UDF.
fn eval_const_function(
    name: &str,
    args: &[ast::Expr],
    functions: &HashMap<String, ast::FunctionDecl>,
    fuel: &mut usize,
) -> Result<Option<ast::Expr>, String> {
    if *fuel == 0 {
        return Err("compile-time recursive evaluation exceeded 10000 calls".to_string());
    }
    *fuel -= 1;
    let Some(function) = functions.get(name) else {
        return Ok(None);
    };
    if args.len() != function.params.len() {
        return Ok(None);
    }
    let mut values = HashMap::new();
    for (param, arg) in function.params.iter().zip(args) {
        let Some(value) = eval_const_expr(arg, &HashMap::new(), functions, fuel)? else {
            return Ok(None);
        };
        if let Some(expected) = ir::Type::from_name(&param.ty.name) {
            let actual = infer_function_expr(&value, &HashMap::new(), functions, &mut Vec::new())?;
            if !expected.accepts(&actual) {
                return Err(format!(
                    "function argument expects {expected:?}, got {actual:?}"
                ));
            }
        }
        values.insert(param.name.clone(), value);
    }
    eval_const_expr(&function.body, &values, functions, fuel)
}

fn eval_const_expr(
    expr: &ast::Expr,
    env: &HashMap<String, ast::Expr>,
    functions: &HashMap<String, ast::FunctionDecl>,
    fuel: &mut usize,
) -> Result<Option<ast::Expr>, String> {
    use ast::{BinaryOp as B, Expr as E};
    let value = match expr {
        E::Int(_) | E::Decimal(_) | E::Float(_) | E::String(_) | E::Bool(_) => expr.clone(),
        E::Ident(name) => match env.get(name) {
            Some(value) => value.clone(),
            None => return Ok(None),
        },
        E::If {
            condition,
            then_branch,
            else_branch,
        } => {
            let Some(condition) = eval_const_expr(condition, env, functions, fuel)? else {
                return Ok(None);
            };
            match condition {
                E::Bool(true) => return eval_const_expr(then_branch, env, functions, fuel),
                E::Bool(false) => return eval_const_expr(else_branch, env, functions, fuel),
                _ => return Ok(None),
            }
        }
        E::Unary {
            op: ast::UnaryOp::Not,
            expr,
        } => {
            let Some(E::Bool(value)) = eval_const_expr(expr, env, functions, fuel)? else {
                return Ok(None);
            };
            E::Bool(!value)
        }
        E::Unary { op, expr } => {
            let Some(E::Int(value)) = eval_const_expr(expr, env, functions, fuel)? else {
                return Ok(None);
            };
            match op {
                ast::UnaryOp::Plus => E::Int(value),
                ast::UnaryOp::Minus => {
                    E::Int(value.checked_neg().ok_or("constant integer overflow")?)
                }
                _ => return Ok(None),
            }
        }
        E::Binary { left, op, right } => {
            let Some(left) = eval_const_expr(left, env, functions, fuel)? else {
                return Ok(None);
            };
            let Some(right) = eval_const_expr(right, env, functions, fuel)? else {
                return Ok(None);
            };
            match (left, right) {
                (E::Int(a), E::Int(b)) => match op {
                    B::Add => E::Int(a.checked_add(b).ok_or("constant integer overflow")?),
                    B::Sub => E::Int(a.checked_sub(b).ok_or("constant integer overflow")?),
                    B::Mul => E::Int(a.checked_mul(b).ok_or("constant integer overflow")?),
                    // Match DuckDB's DOUBLE division, including infinity/NaN.
                    B::Div => E::Float(((a as f64) / (b as f64)).to_string()),
                    B::Eq => E::Bool(a == b),
                    B::NotEq => E::Bool(a != b),
                    B::Lt => E::Bool(a < b),
                    B::Lte => E::Bool(a <= b),
                    B::Gt => E::Bool(a > b),
                    B::Gte => E::Bool(a >= b),
                    _ => return Ok(None),
                },
                (E::Bool(a), E::Bool(b)) => match op {
                    B::And => E::Bool(a && b),
                    B::Or => E::Bool(a || b),
                    B::Eq => E::Bool(a == b),
                    B::NotEq => E::Bool(a != b),
                    _ => return Ok(None),
                },
                (E::String(a), E::String(b)) => match op {
                    B::Eq => E::Bool(a == b),
                    B::NotEq => E::Bool(a != b),
                    _ => return Ok(None),
                },
                _ => return Ok(None),
            }
        }
        E::Call { name, args } if functions.contains_key(name) => {
            let mut values = Vec::new();
            for arg in args {
                let Some(value) = eval_const_expr(arg, env, functions, fuel)? else {
                    return Ok(None);
                };
                values.push(value);
            }
            let Some(value) = eval_const_function(name, &values, functions, fuel)? else {
                return Ok(None);
            };
            value
        }
        _ => return Ok(None),
    };
    Ok(Some(value))
}

fn resolve_type_name(name: &str, aliases: &HashMap<String, String>) -> Result<String, String> {
    let mut nullable = name.ends_with('?');
    let mut current = name.trim_end_matches('?').to_string();
    let mut seen = std::collections::HashSet::new();
    while let Some(next) = aliases.get(&current) {
        if !seen.insert(current.clone()) {
            return Err(format!("cyclic type alias involving `{name}`"));
        }
        nullable |= next.ends_with('?');
        current = next.trim_end_matches('?').to_string();
    }
    Ok(if nullable {
        format!("{current}?")
    } else {
        current
    })
}

/// Lower a type declaration into an IR schema template.
///
/// The `relation` field on each IR field is left empty here; it gets filled in
/// when a scan is created with a concrete alias.
fn lower_type_decl(
    decl: &ast::TypeDecl,
    enums: &HashMap<String, Vec<String>>,
    variants: &HashMap<String, VariantInfo>,
    aliases: &HashMap<String, String>,
) -> Result<Vec<ir::Field>, String> {
    let mut fields = Vec::new();
    let ast::TypeDeclBody::Record(declared_fields) = &decl.body else {
        return Err(format!(
            "enum `{}` cannot be used as a table schema",
            decl.name
        ));
    };
    for field in declared_fields {
        let nullable = field.ty.name.ends_with('?');
        let base_name = field.ty.name.trim_end_matches('?');
        let resolved = resolve_type_name(base_name, aliases)?;
        let nullable = nullable || resolved.ends_with('?');
        let resolved = resolved.trim_end_matches('?');
        if let Some(enum_variants) = enums.get(resolved) {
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
            let definition = make_definition(resolved, enum_variants);
            let mapping =
                crate::physical::flatten_adt_field("", &field.name, &definition, &definitions)?;
            fields.extend(mapping.columns.into_iter().map(|mut field| {
                if nullable {
                    field.ty = field.ty.nullable();
                }
                field
            }));
            continue;
        }
        let ty = ir::Type::from_name(resolved)
            .ok_or_else(|| format!("unknown type `{}` in type `{}`", field.ty.name, decl.name))?;
        let ty = if nullable {
            ir::Type::Nullable(Box::new(ty))
        } else {
            ty
        };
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

/// Retain a named relational signature's contract across inlining.
fn table_contract_step(ty: &ast::TypeRef) -> ast::PipelineStep {
    // `$` cannot start a source identifier; this check never reaches SQL.
    ast::PipelineStep {
        name: "$table_contract".into(),
        args: vec![ast::Expr::Ident(ty.name.clone())],
    }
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
        "$table_contract" => {
            let [ast::Expr::Ident(name)] = step.args.as_slice() else {
                return Err("invalid internal table contract".into());
            };
            let row = name
                .strip_prefix("Table<")
                .and_then(|name| name.strip_suffix('>'))
                .ok_or("invalid internal table contract type")?;
            let expected = types
                .get(row)
                .ok_or_else(|| format!("unknown declared type `{row}`"))?;
            if expected.len() != input.schema().len() {
                return Err(format!(
                    "function expects {name} with {} fields, got {}",
                    expected.len(),
                    input.schema().len()
                ));
            }
            for field in expected {
                let actual = input
                    .schema()
                    .iter()
                    .find(|actual| actual.name == field.name)
                    .ok_or_else(|| format!("function expects field `{}` in {name}", field.name))?;
                if !field.ty.accepts(&actual.ty) {
                    return Err(format!(
                        "function table field `{}` expects {:?}, got {:?}",
                        field.name, field.ty, actual.ty
                    ));
                }
            }
            Ok(input)
        }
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
        "map" => lower_map(input, step, variants),
        "order_by" | "sort" => lower_sort(input, step, variants),
        "limit" => lower_limit(input, step),
        "distinct" => lower_distinct(input, step),
        other => Err(format!("unknown pipeline step `{other}`")),
    }
}

fn lower_map(
    input: ir::Relation,
    step: &ast::PipelineStep,
    variants: &HashMap<String, VariantInfo>,
) -> Result<ir::Relation, String> {
    if step.args.len() != 1 {
        return Err("map expects one row lambda: map(row -> { FIELD = expr, ... })".to_string());
    }
    let ast::Expr::Lambda { params, body } = &step.args[0] else {
        return Err("map argument must be a row lambda".to_string());
    };
    if params.len() != 1 {
        return Err("map lambda must have exactly one parameter".to_string());
    }
    let body = qualify_map_body(body, &params[0], input.schema())?;
    lower_select(
        input,
        &ast::PipelineStep {
            name: "select".to_string(),
            args: vec![body],
        },
        variants,
    )
}

fn qualify_map_body(
    body: &ast::Expr,
    param: &str,
    schema: &[ir::Field],
) -> Result<ast::Expr, String> {
    fn rewrite(expr: &ast::Expr, param: &str, schema: &[ir::Field]) -> Result<ast::Expr, String> {
        use ast::Expr as E;
        Ok(match expr {
            E::QualifiedColumn { relation, name } if relation == param => {
                let owners = schema
                    .iter()
                    .filter(|field| field.name == *name)
                    .map(|field| field.relation.as_str())
                    .collect::<std::collections::HashSet<_>>();
                if owners.is_empty() {
                    return Err(format!("map lambda references unknown field `{name}`"));
                }
                if owners.len() != 1 {
                    return Err(format!(
                        "map lambda field `{name}` is ambiguous after a join"
                    ));
                }
                E::QualifiedColumn {
                    relation: owners.into_iter().next().unwrap().to_string(),
                    name: name.clone(),
                }
            }
            E::Call { name, args } => E::Call {
                name: name.clone(),
                args: args
                    .iter()
                    .map(|x| rewrite(x, param, schema))
                    .collect::<Result<_, _>>()?,
            },
            E::Binary { left, op, right } => E::Binary {
                left: Box::new(rewrite(left, param, schema)?),
                op: op.clone(),
                right: Box::new(rewrite(right, param, schema)?),
            },
            E::Unary { op, expr } => E::Unary {
                op: op.clone(),
                expr: Box::new(rewrite(expr, param, schema)?),
            },
            E::If {
                condition,
                then_branch,
                else_branch,
            } => E::If {
                condition: Box::new(rewrite(condition, param, schema)?),
                then_branch: Box::new(rewrite(then_branch, param, schema)?),
                else_branch: Box::new(rewrite(else_branch, param, schema)?),
            },
            E::AggregateBody { fields } => E::AggregateBody {
                fields: fields
                    .iter()
                    .map(|f| {
                        Ok(ast::AggregateField {
                            name: f.name.clone(),
                            expr: rewrite(&f.expr, param, schema)?,
                        })
                    })
                    .collect::<Result<_, String>>()?,
            },
            E::FunctionInline { body, checks } => E::FunctionInline {
                body: Box::new(rewrite(body, param, schema)?),
                checks: checks
                    .iter()
                    .map(|(expr, ty)| Ok((rewrite(expr, param, schema)?, ty.clone())))
                    .collect::<Result<_, String>>()?,
            },
            other => other.clone(),
        })
    }
    rewrite(body, param, schema)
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
    if left_alias.eq_ignore_ascii_case(right_alias) {
        return Err(
            "join lambda parameters must have distinct aliases (ignoring SQL identifier case)"
                .into(),
        );
    }

    let left = rename_relation_alias(left, left_alias)?;
    let right = rename_relation_alias(right, right_alias)?;

    let mut scope = Vec::new();
    scope.extend(left.schema().iter().cloned());
    scope.extend(right.schema().iter().cloned());

    let condition = lower_scalar_expr(body, &scope, variants)?;

    let mut schema = Vec::new();
    schema.extend(left.schema().iter().cloned());
    schema.extend(right.schema().iter().cloned().map(|mut field| {
        if kind == ir::JoinKind::Left {
            field.ty = field.ty.nullable();
        }
        field
    }));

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
        ast::Expr::FunctionInline { body, checks } => {
            for (argument, expected) in checks {
                let value = lower_scalar_expr_with_bindings(argument, scope, variants, bindings)?;
                let actual = infer_expr_type(&value, scope)?;
                let expected = ir::Type::from_name(&expected.name).ok_or_else(|| {
                    format!("unsupported function parameter type `{}`", expected.name)
                })?;
                if !expected.accepts(&actual) {
                    return Err(format!(
                        "function argument expects {expected:?}, got {actual:?}"
                    ));
                }
            }
            lower_scalar_expr_with_bindings(body, scope, variants, bindings)
        }
        ast::Expr::Unary { op, expr } => {
            let expr = lower_scalar_expr_with_bindings(expr, scope, variants, bindings)?;
            let op = lower_unary_op(op);
            Ok(ir::Expr::Unary {
                op,
                expr: Box::new(expr),
            })
        }
        ast::Expr::Int(v) => Ok(ir::Expr::Literal(ir::Literal::Int(*v))),
        ast::Expr::Decimal(v) => Ok(ir::Expr::Literal(ir::Literal::Decimal(v.clone()))),
        ast::Expr::Float(v) => Ok(ir::Expr::Literal(ir::Literal::Float(v.clone()))),
        ast::Expr::String(s) => Ok(ir::Expr::Literal(ir::Literal::String(s.clone()))),
        ast::Expr::Bool(v) => Ok(ir::Expr::Literal(ir::Literal::Bool(*v))),
        ast::Expr::Null => Ok(ir::Expr::Literal(ir::Literal::Null)),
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
            if matches!(op, ast::BinaryOp::Eq | ast::BinaryOp::NotEq)
                && (matches!(left, ir::Expr::Literal(ir::Literal::Null))
                    || matches!(right, ir::Expr::Literal(ir::Literal::Null)))
            {
                let (value, negated) = if matches!(left, ir::Expr::Literal(ir::Literal::Null)) {
                    (right, matches!(op, ast::BinaryOp::NotEq))
                } else {
                    (left, matches!(op, ast::BinaryOp::NotEq))
                };
                return Ok(is_null(value, negated));
            }
            let op = lower_binary_op(op);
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
                if !expected.ty.accepts(&actual) {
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
            lower_match_expression(subject, arms, scope, variants, bindings)
        }
        ast::Expr::If {
            condition,
            then_branch,
            else_branch,
        } => {
            let condition = lower_scalar_expr_with_bindings(condition, scope, variants, bindings)?;
            if infer_expr_type(&condition, scope)?.base() != &ir::Type::Bool {
                return Err("if condition must have type Bool".to_string());
            }
            let then_branch =
                lower_scalar_expr_with_bindings(then_branch, scope, variants, bindings)?;
            let else_branch =
                lower_scalar_expr_with_bindings(else_branch, scope, variants, bindings)?;
            let then_ty = infer_expr_type(&then_branch, scope)?;
            let else_ty = infer_expr_type(&else_branch, scope)?;
            crate::typing::common(&then_ty, &else_ty)?;
            Ok(ir::Expr::IfCase {
                arms: vec![(condition, then_branch)],
                else_expr: Box::new(else_branch),
            })
        }
        other => Err(format!(
            "unsupported scalar expression in v0 lowering: {other:?}"
        )),
    }
}

/// Recover the physical discriminator underneath arm-local type refinement.
fn pattern_source(expr: &ir::Expr) -> &ir::Expr {
    match expr {
        ir::Expr::PatternBinding { expr, .. } => pattern_source(expr),
        other => other,
    }
}

struct MatchSubject {
    tag: ir::Expr,
    logical_value: Option<ir::Expr>,
    ty: ir::Type,
    enum_name: String,
    known_variant: Option<String>,
    variants: std::collections::HashSet<String>,
}

struct MatchPatternInfo {
    variant: Option<String>,
    is_null: bool,
    fields: Vec<(String, String)>,
    variant_info: Option<VariantInfo>,
}

fn lower_match_expression(
    subject: &ast::Expr,
    arms: &[ast::MatchArm],
    scope: &[ir::Field],
    variants: &HashMap<String, VariantInfo>,
    bindings: &HashMap<String, ir::Expr>,
) -> Result<ir::Expr, String> {
    let subject = lower_match_subject(subject, scope, variants, bindings)?;
    let patterns = validate_match_patterns(arms, &subject, variants)?;
    let mut lowered_arms = Vec::new();
    let mut result_ty: Option<ir::Type> = None;

    for (arm, pattern) in arms.iter().zip(patterns) {
        let Some(pattern) = pattern else {
            continue;
        };
        let arm_bindings = resolve_match_bindings(&pattern, &subject, bindings, scope)?;
        let (value, guard) = lower_match_arm(arm, &arm_bindings, scope, variants)?;
        let ty = infer_expr_type(&value, scope)?;
        result_ty = Some(match result_ty {
            Some(expected) => crate::typing::common(&expected, &ty)?,
            None => ty,
        });
        lowered_arms.push(ir::CaseArm {
            variant: pattern.variant,
            is_null: pattern.is_null,
            fields: pattern.fields,
            guard,
            value,
        });
    }

    let invalid = match (subject.ty.base(), pattern_source(&subject.tag)) {
        (ir::Type::Enum(_), ir::Expr::Column { relation, name }) => {
            let prefix = name.strip_suffix("_TAG").ok_or_else(|| {
                "matched enum column must use the portable `_TAG` mapping".to_string()
            })?;
            Some(Box::new(adt_invariant_violation(
                &subject.enum_name,
                prefix,
                relation,
                scope,
                variants,
                subject.ty.is_nullable(),
            )?))
        }
        _ => None,
    };
    Ok(ir::Expr::Case {
        subject: Box::new(subject.tag),
        arms: lowered_arms,
        invalid,
    })
}

fn lower_match_subject(
    subject: &ast::Expr,
    scope: &[ir::Field],
    variants: &HashMap<String, VariantInfo>,
    bindings: &HashMap<String, ir::Expr>,
) -> Result<MatchSubject, String> {
    let value = lower_scalar_expr_with_bindings(subject, scope, variants, bindings)?;
    let ty = infer_expr_type(&value, scope)?;
    let known_variant = resolved_constructor_value(&value).and_then(|expr| match expr {
        ir::Expr::Construct { variant, .. } => Some(variant.clone()),
        _ => None,
    });
    let (tag, logical_value, enum_name) = match ty.base() {
        ir::Type::Enum(name) => (value, None, name.clone()),
        ir::Type::Adt(name) => (
            ir::Expr::FieldAccess {
                expr: Box::new(value.clone()),
                field: "tag".to_string(),
                ty: ir::Type::Enum(name.clone()),
            },
            Some(value),
            name.clone(),
        ),
        _ => return Err("match subject must have an ADT type".to_string()),
    };
    let variants = variants
        .iter()
        .filter_map(|(variant, info)| {
            (info.enum_name == enum_name
                && known_variant
                    .as_deref()
                    .is_none_or(|known| known == variant))
            .then(|| variant.clone())
        })
        .collect();
    Ok(MatchSubject {
        tag,
        logical_value,
        ty,
        enum_name,
        known_variant,
        variants,
    })
}

/// Validate pattern names and coverage separately from lowering arm expressions.
fn validate_match_patterns(
    arms: &[ast::MatchArm],
    subject: &MatchSubject,
    variants: &HashMap<String, VariantInfo>,
) -> Result<Vec<Option<MatchPatternInfo>>, String> {
    let mut covered = std::collections::HashSet::new();
    let mut null_covered = !subject.ty.is_nullable();
    let mut wildcard_covers_rest = false;
    let mut result = Vec::with_capacity(arms.len());

    for arm in arms {
        if wildcard_covers_rest {
            return Err("unreachable match arm after unguarded wildcard".to_string());
        }
        let pattern = match &arm.pattern {
            ast::MatchPattern::Null => {
                if !subject.ty.is_nullable() {
                    return Err("null pattern requires a nullable ADT subject".into());
                }
                if null_covered {
                    return Err("unreachable duplicate null match arm".into());
                }
                if arm.guard.is_none() {
                    null_covered = true;
                }
                MatchPatternInfo {
                    variant: None,
                    is_null: true,
                    fields: Vec::new(),
                    variant_info: None,
                }
            }
            ast::MatchPattern::Variant { name, fields } => {
                let Some(info) = variants
                    .get(name)
                    .filter(|info| info.enum_name == subject.enum_name)
                else {
                    return Err(format!(
                        "`{name}` is not a variant of enum `{}`",
                        subject.enum_name
                    ));
                };
                let mut field_names = std::collections::HashSet::new();
                let mut binding_names = std::collections::HashSet::new();
                for (field_name, binding_name) in fields {
                    if !field_names.insert(field_name) {
                        return Err(format!(
                            "duplicate payload field `{field_name}` in match pattern"
                        ));
                    }
                    if !binding_names.insert(binding_name) {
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
                if subject
                    .known_variant
                    .as_deref()
                    .is_some_and(|known| known != name)
                {
                    result.push(None);
                    continue;
                }
                if covered.contains(name) {
                    return Err(format!("unreachable duplicate match arm `{name}`"));
                }
                if arm.guard.is_none() {
                    covered.insert(name.clone());
                }
                MatchPatternInfo {
                    variant: Some(name.clone()),
                    is_null: false,
                    fields: fields.clone(),
                    variant_info: Some(info.clone()),
                }
            }
            ast::MatchPattern::Wildcard => {
                if null_covered
                    && subject
                        .variants
                        .iter()
                        .all(|variant| covered.contains(variant))
                {
                    return Err("unreachable wildcard match arm".to_string());
                }
                if arm.guard.is_none() {
                    wildcard_covers_rest = true;
                }
                MatchPatternInfo {
                    variant: None,
                    is_null: false,
                    fields: Vec::new(),
                    variant_info: None,
                }
            }
        };
        result.push(Some(pattern));
    }

    if !wildcard_covers_rest {
        let mut missing = subject
            .variants
            .difference(&covered)
            .cloned()
            .collect::<Vec<_>>();
        if !null_covered {
            missing.push("null".into());
        }
        missing.sort();
        if !missing.is_empty() {
            return Err(format!(
                "non-exhaustive match on `{}`; missing: {}",
                subject.enum_name,
                missing.join(", ")
            ));
        }
    }
    Ok(result)
}

/// Resolve pattern binders to physical flattened columns or native struct fields.
fn resolve_match_bindings(
    pattern: &MatchPatternInfo,
    subject: &MatchSubject,
    bindings: &HashMap<String, ir::Expr>,
    scope: &[ir::Field],
) -> Result<HashMap<String, ir::Expr>, String> {
    let mut result = bindings.clone();
    for (payload_name, binding_name) in &pattern.fields {
        let info = pattern
            .variant_info
            .as_ref()
            .expect("variant patterns contain variant metadata");
        let payload = info
            .fields
            .iter()
            .find(|field| field.name == *payload_name)
            .ok_or_else(|| {
                format!(
                    "variant `{}` has no payload field `{payload_name}`",
                    pattern.variant.as_deref().unwrap_or("_")
                )
            })?;
        let value = if let Some(logical_value) = &subject.logical_value {
            let payload_struct = ir::Expr::FieldAccess {
                expr: Box::new(logical_value.clone()),
                field: "payload".to_string(),
                ty: ir::Type::Adt(subject.enum_name.clone()),
            };
            let variant_payload = ir::Expr::FieldAccess {
                expr: Box::new(payload_struct),
                field: pattern.variant.as_ref().unwrap().clone(),
                ty: ir::Type::Adt(subject.enum_name.clone()),
            };
            ir::Expr::FieldAccess {
                expr: Box::new(variant_payload),
                field: payload_name.clone(),
                ty: payload.ty.clone(),
            }
        } else {
            let (relation, base_name) = match pattern_source(&subject.tag) {
                ir::Expr::Column { relation, name } => {
                    (relation.clone(), name.trim_end_matches("_TAG").to_string())
                }
                _ => return Err("payload match currently requires a column reference".to_string()),
            };
            let mut physical_name = format!(
                "{}_{}_{}",
                base_name,
                upper_snake(pattern.variant.as_deref().unwrap()),
                upper_snake(payload_name)
            );
            if matches!(payload.ty.base(), ir::Type::Adt(_)) {
                physical_name.push_str("_TAG");
            }
            if !scope
                .iter()
                .any(|field| field.relation == relation && field.name == physical_name)
            {
                return Err(format!(
                    "physical payload column `{physical_name}` is missing from the relation schema"
                ));
            }
            ir::Expr::Column {
                relation,
                name: physical_name,
            }
        };
        let ty = if subject.logical_value.is_none() {
            match payload.ty.base() {
                ir::Type::Adt(name) => {
                    let ty = ir::Type::Enum(name.clone());
                    if payload.ty.is_nullable() {
                        ty.nullable()
                    } else {
                        ty
                    }
                }
                _ => payload.ty.clone(),
            }
        } else {
            payload.ty.clone()
        };
        result.insert(
            binding_name.clone(),
            ir::Expr::PatternBinding {
                expr: Box::new(value),
                ty,
            },
        );
    }
    Ok(result)
}

/// Lower an arm's result and optional Boolean guard under its pattern bindings.
fn lower_match_arm(
    arm: &ast::MatchArm,
    bindings: &HashMap<String, ir::Expr>,
    scope: &[ir::Field],
    variants: &HashMap<String, VariantInfo>,
) -> Result<(ir::Expr, Option<ir::Expr>), String> {
    let value = lower_scalar_expr_with_bindings(&arm.value, scope, variants, bindings)?;
    let guard = arm
        .guard
        .as_ref()
        .map(|guard| {
            let guard = lower_scalar_expr_with_bindings(guard, scope, variants, bindings)?;
            if infer_expr_type(&guard, scope)?.base() != &ir::Type::Bool {
                return Err("match guard must have type Bool".to_string());
            }
            Ok(guard)
        })
        .transpose()?;
    Ok((value, guard))
}

/// Enumerate only this ADT's payload columns, not unrelated fields sharing a prefix.
fn adt_payload_columns(
    enum_name: &str,
    prefix: &str,
    variants: &HashMap<String, VariantInfo>,
) -> Vec<String> {
    let mut columns = Vec::new();
    for (variant, info) in variants
        .iter()
        .filter(|(_, info)| info.enum_name == enum_name)
    {
        for field in &info.fields {
            let name = format!(
                "{}_{}_{}",
                prefix,
                upper_snake(variant),
                upper_snake(&field.name)
            );
            if let ir::Type::Adt(nested) = field.ty.base() {
                columns.push(format!("{name}_TAG").to_ascii_uppercase());
                columns.extend(adt_payload_columns(nested, &name, variants));
            } else {
                columns.push(name.to_ascii_uppercase());
            }
        }
    }
    columns
}

fn adt_invariant_violation(
    enum_name: &str,
    prefix: &str,
    relation: &str,
    scope: &[ir::Field],
    variants: &HashMap<String, VariantInfo>,
    nullable: bool,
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
        .map(|(name, _)| tag_equals(&tag, enum_name, name))
        .collect::<Vec<_>>();
    let unknown_tag = combine_bool(
        vec![
            is_null(tag.clone(), false),
            ir::Expr::Unary {
                op: ir::UnaryOp::Not,
                expr: Box::new(combine_bool(known_tags, ir::BinaryOp::Or)),
            },
        ],
        ir::BinaryOp::Or,
    );

    let mut invalid_cases = vec![if nullable {
        let payload_columns = adt_payload_columns(enum_name, prefix, variants);
        let payload_present = combine_bool(
            scope
                .iter()
                .filter(|field| {
                    field.relation == relation
                        && payload_columns.contains(&field.name.to_ascii_uppercase())
                })
                .map(|field| {
                    is_null(
                        ir::Expr::Column {
                            relation: relation.into(),
                            name: field.name.clone(),
                        },
                        true,
                    )
                })
                .collect(),
            ir::BinaryOp::Or,
        );
        combine_bool(
            vec![
                ir::Expr::Binary {
                    op: ir::BinaryOp::And,
                    left: Box::new(is_null(tag.clone(), true)),
                    right: Box::new(unknown_tag),
                },
                ir::Expr::Binary {
                    op: ir::BinaryOp::And,
                    left: Box::new(is_null(tag.clone(), false)),
                    right: Box::new(payload_present),
                },
            ],
            ir::BinaryOp::Or,
        )
    } else {
        unknown_tag
    }];
    for (variant_name, info) in &adt_variants {
        let active_tag = tag_equals(&tag, enum_name, variant_name);
        let mut payload_invalid = Vec::new();
        for payload in &info.fields {
            let payload_prefix = format!(
                "{}_{}_{}",
                prefix,
                upper_snake(variant_name),
                upper_snake(&payload.name)
            );
            if let ir::Type::Adt(nested_name) = payload.ty.base() {
                payload_invalid.push(adt_invariant_violation(
                    nested_name,
                    &payload_prefix,
                    relation,
                    scope,
                    variants,
                    payload.ty.is_nullable(),
                )?);
            } else if !payload.ty.is_nullable() {
                let column = scope
                    .iter()
                    .find(|field| {
                        field.relation == relation
                            && field.name.eq_ignore_ascii_case(&payload_prefix)
                    })
                    .ok_or_else(|| format!("missing payload column `{payload_prefix}`"))?;
                payload_invalid.push(is_null(
                    ir::Expr::Column {
                        relation: relation.to_string(),
                        name: column.name.clone(),
                    },
                    false,
                ));
            }
        }
        for (other_name, _) in &adt_variants {
            if other_name == variant_name {
                continue;
            }
            let other_prefix = format!(
                "{}_{}_",
                prefix.to_ascii_uppercase(),
                upper_snake(other_name)
            );
            payload_invalid.extend(
                scope
                    .iter()
                    .filter(|field| {
                        field.relation == relation
                            && field.name.to_ascii_uppercase().starts_with(&other_prefix)
                    })
                    .map(|field| {
                        is_null(
                            ir::Expr::Column {
                                relation: relation.to_string(),
                                name: field.name.clone(),
                            },
                            true,
                        )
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

fn tag_equals(tag: &ir::Expr, enum_name: &str, variant: &str) -> ir::Expr {
    ir::Expr::Binary {
        op: ir::BinaryOp::Eq,
        left: Box::new(tag.clone()),
        right: Box::new(ir::Expr::Literal(ir::Literal::Enum {
            ty: enum_name.to_string(),
            variant: variant.to_string(),
        })),
    }
}

fn is_null(expr: ir::Expr, negated: bool) -> ir::Expr {
    ir::Expr::IsNull {
        expr: Box::new(expr),
        negated,
    }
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
        ir::Expr::PatternBinding { expr, .. } => resolved_constructor_value(expr),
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

/// Rename the exposed alias of a relation.
///
/// Scans can be renamed directly. Derived inputs get an identity projection:
/// only its output schema is rebound, leaving internal scopes/expressions intact.
/// SQL shaping exposes that projection as a subquery with the requested alias.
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
        input => {
            let mut names = std::collections::HashSet::new();
            for field in input.schema() {
                if !names.insert(field.name.to_ascii_lowercase()) {
                    return Err(format!(
                        "join input `{new_alias}` has duplicate output column `{}`; project distinct column names before joining it as a single relation",
                        field.name
                    ));
                }
            }
            let columns = input
                .schema()
                .iter()
                .map(|field| ir::NamedExpr {
                    name: field.name.clone(),
                    expr: ir::Expr::Column {
                        relation: field.relation.clone(),
                        name: field.name.clone(),
                    },
                })
                .collect();
            let schema = input
                .schema()
                .iter()
                .cloned()
                .map(|mut field| {
                    field.relation = new_alias.to_string();
                    field
                })
                .collect();
            Ok(ir::Relation::Project {
                input: Box::new(input),
                columns,
                schema,
            })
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
    fn inlines_scalar_function_and_if_to_sql_case() {
        let source = r#"fn classify(amount: Decimal) =
    if amount >= 1000 then "high"
    else if amount >= 100 then "medium"
    else "low"

type Sale = { AMOUNT: Decimal }
table<Sale>("SALES") |> select { CATEGORY = classify(.AMOUNT) }
"#;
        let file = parse_file(source).expect("parse function example");
        let plans = lower_file(&file).expect("lower function example");
        let sql = crate::sql::emit_sql(&plans[0]).expect("emit SQL");
        assert!(
            sql.contains("CASE WHEN (t0.AMOUNT >= CAST('1000' AS BIGINT)) THEN 'high'"),
            "{sql}"
        );
        assert!(
            sql.contains("WHEN (t0.AMOUNT >= CAST('100' AS BIGINT)) THEN 'medium'"),
            "{sql}"
        );
        assert!(sql.contains("ELSE 'low' END"), "{sql}");
    }

    #[test]
    fn rejects_recursive_scalar_function() {
        let file = parse_file("fn loop(x: Int) = loop(x)\ntype T = { X: Int }\ntable<T>(\"T\") |> select { X = loop(.X) }").expect("parse");
        let error = lower_file(&file).unwrap_err();
        assert!(error.contains("recursive function `loop`"), "{error}");
    }

    #[test]
    fn validates_function_return_annotations_and_requires_recursive_annotations() {
        let mismatch =
            parse_file("fn wrong(x: Int) -> String = x\ntype T = { X: Int }\ntable<T>(\"T\")")
                .expect("parse");
        assert!(
            lower_file(&mismatch)
                .unwrap_err()
                .contains("declares return type String")
        );
        let recursive =
            parse_file("fn loop(x: Int) = loop(x)\ntype T = { X: Int }\ntable<T>(\"T\")")
                .expect("parse");
        assert!(
            lower_file(&recursive)
                .unwrap_err()
                .contains("recursive function `loop` must declare a return type")
        );
    }

    #[test]
    fn unrolls_recursive_scalar_calls_with_constant_arguments() {
        let source = r#"fn factorial(n: Int) -> Int =
    if n <= 1 then 1 else n * factorial(n - 1)

type Row = { VALUE: Int }
table<Row>("ROWS") |> map(r -> { VALUE = factorial(5) })
"#;
        let file = parse_file(source).expect("parse recursive function");
        let plans = lower_file(&file).expect("unroll constant recursion");
        let sql = crate::sql::emit_sql(&plans[0]).expect("emit recursive SQL");
        assert!(!sql.contains("FACTORIAL"), "{sql}");
        assert!(sql.contains("120"), "{sql}");
    }

    #[test]
    fn rejects_runtime_recursive_calls_that_cannot_be_inlined() {
        let source = r#"fn count_down(n: Int) -> Int =
    if n <= 0 then 0 else count_down(n - 1)

type Row = { VALUE: Int }
table<Row>("ROWS") |> map(r -> { VALUE = count_down(r.VALUE) })
"#;
        let file = parse_file(source).expect("parse recursive query function");
        let error = lower_file(&file).unwrap_err();
        assert!(
            error.contains("runtime recursion cannot be represented in SQL"),
            "{error}"
        );
    }

    #[test]
    fn inlines_relational_function_and_map_lambda() {
        let source = r#"fn positive_amount(rows: Table<Sale>) -> Table<Sale> =
    rows |> filter(.AMOUNT > 0)

type Sale = { SALE_ID: Int, AMOUNT: Decimal }
table<Sale>("SALES")
    |> positive_amount
    |> map(s -> { ID = s.SALE_ID, AMOUNT = s.AMOUNT })
"#;
        let file = parse_file(source).expect("parse relational example");
        let plans = lower_file(&file).expect("lower relational example");
        assert!(matches!(plans[0], ir::Relation::Project { .. }));
        let sql = crate::sql::emit_sql(&plans[0]).expect("emit SQL");
        assert!(
            sql.contains("WHERE (t0.AMOUNT > CAST('0' AS BIGINT))"),
            "{sql}"
        );
        assert!(sql.contains("CAST(t0.SALE_ID AS BIGINT) AS ID"), "{sql}");
    }

    #[test]
    fn statically_resolves_higher_order_function_arguments() {
        let source = r#"fn apply(f: Function, x: Int) = f(x)
fn increment(x: Int) -> Int = x + 1

type Row = { VALUE: Int }
table<Row>("ROWS") |> map(r -> { VALUE = apply(increment, r.VALUE) })
"#;
        let file = parse_file(source).expect("parse higher-order example");
        let plans = lower_file(&file).expect("lower higher-order example");
        let sql = crate::sql::emit_sql(&plans[0]).expect("emit SQL");
        assert!(
            sql.contains(
                "CAST((CAST(t0.VALUE AS BIGINT) + CAST('1' AS BIGINT)) AS BIGINT) AS VALUE"
            ),
            "{sql}"
        );
    }

    #[test]
    fn inlines_closures_and_runtime_function_choice_at_call_sites() {
        let source = r#"fn apply(f: Function, x: Int) = f(x)
fn increment(x: Int) -> Int = x + 1
fn double(x: Int) -> Int = x * 2

type Row = { VALUE: Int, USE_INCREMENT: Bool, OFFSET: Int }
table<Row>("ROWS") |> map(r -> {
    CAPTURED = apply(x -> x + r.OFFSET, r.VALUE),
    CHOSEN = apply(if r.USE_INCREMENT then increment else double, r.VALUE)
})
"#;
        let file = parse_file(source).expect("parse closure example");
        let plans = lower_file(&file).expect("lower closure example");
        let sql = crate::sql::emit_sql(&plans[0]).expect("emit SQL");
        assert!(
            sql.contains("CAST(t0.VALUE AS BIGINT) + CAST(t0.OFFSET AS BIGINT)"),
            "{sql}"
        );
        assert!(
            sql.contains("CASE WHEN t0.USE_INCREMENT THEN CAST((CAST(t0.VALUE AS BIGINT) + CAST('1' AS BIGINT)) AS BIGINT) ELSE CAST((CAST(t0.VALUE AS BIGINT) * CAST('2' AS BIGINT)) AS BIGINT) END"),
            "{sql}"
        );
    }

    #[test]
    fn relational_functions_can_accept_and_inline_closures() {
        let source = r#"fn map_amount(rows, transform: Function) =
    rows |> map(r -> { AMOUNT = transform(r.AMOUNT) })

type Sale = { AMOUNT: Int }
table<Sale>("SALES") |> map_amount(x -> x + 1)
"#;
        let file = parse_file(source).expect("parse relational closure");
        let plans = lower_file(&file).expect("lower relational closure");
        let sql = crate::sql::emit_sql(&plans[0]).expect("emit SQL");
        assert!(
            sql.contains(
                "CAST((CAST(t0.AMOUNT AS BIGINT) + CAST('1' AS BIGINT)) AS BIGINT) AS AMOUNT"
            ),
            "{sql}"
        );
    }

    #[test]
    fn validates_scalar_function_argument_types_at_query_call_sites() {
        let source = r#"fn ignore(value: Int) -> String = "ignored"
type Row = { NAME: String }
table<Row>("ROWS") |> map(r -> { VALUE = ignore(r.NAME) })
"#;
        let file = parse_file(source).expect("parse typed call");
        let error = lower_file(&file).unwrap_err();
        assert!(
            error.contains("function argument expects Int, got String"),
            "{error}"
        );
    }

    #[test]
    fn row_polymorphic_filter_preserves_each_input_schema() {
        let source = r#"fn positive_amount(rows) =
    rows |> filter(.AMOUNT > 0)

type Sale = { ID: Int, AMOUNT: Decimal }
type Refund = { ID: Int, AMOUNT: Decimal, REASON: String }

table<Sale>("SALES") |> positive_amount
table<Refund>("REFUNDS") |> positive_amount
"#;
        let file = parse_file(source).expect("parse generic relational function");
        let plans = lower_file(&file).expect("lower generic relational function");
        assert_eq!(plans.len(), 2);
        assert_eq!(
            plans[0]
                .schema()
                .iter()
                .map(|f| f.name.as_str())
                .collect::<Vec<_>>(),
            ["ID", "AMOUNT"]
        );
        assert_eq!(
            plans[1]
                .schema()
                .iter()
                .map(|f| f.name.as_str())
                .collect::<Vec<_>>(),
            ["ID", "AMOUNT", "REASON"]
        );
    }

    #[test]
    fn row_polymorphic_function_accepts_multiple_differently_shaped_inputs() {
        let source = r#"fn join_by_id(left, right) =
    left |> inner_join(right, (l, r) -> l.ID == r.ID)

type LeftRow = { ID: Int, LEFT_VALUE: String }
type RightRow = { ID: Int, RIGHT_VALUE: Decimal }
table<LeftRow>("LEFT_ROWS") |> join_by_id(table<RightRow>("RIGHT_ROWS"))
"#;
        let file = parse_file(source).expect("parse multi-row generic function");
        let plans = lower_file(&file).expect("lower multi-row generic function");
        assert!(matches!(plans[0], ir::Relation::Join { .. }));
        assert_eq!(plans[0].schema().len(), 4);
    }

    #[test]
    fn rejects_recursive_relational_functions_and_non_pipeline_bodies() {
        let recursive = parse_file(
            "fn loop(rows) = rows |> loop\ntype T = { ID: Int }\ntable<T>(\"T\") |> loop",
        )
        .expect("parse recursive relational function");
        assert!(
            lower_file(&recursive)
                .unwrap_err()
                .contains("recursive function `loop`")
        );

        let malformed = parse_file(
            "fn broken(rows: Table<T>) -> Table<T> = rows\ntype T = { ID: Int }\ntable<T>(\"T\") |> broken",
        )
        .expect("parse malformed relational function");
        assert!(
            lower_file(&malformed)
                .unwrap_err()
                .contains("body must be a pipeline")
        );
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
        assert!(sql.contains("RESULT_SUCCESS_AMOUNT AS BIGINT) + CAST('1' AS BIGINT)"));
        assert!(sql.contains("RESULT_FAILURE_CODE AS BIGINT) + CAST('0' AS BIGINT)"));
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
            sql.contains("WHEN (t0.RESULT_TAG = 'Success') AND ((CAST(t0.RESULT_SUCCESS_AMOUNT AS BIGINT) > CAST('0' AS BIGINT)))"),
            "{sql}"
        );
        assert!(sql.contains("WHEN TRUE THEN CAST('0' AS BIGINT)"));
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
