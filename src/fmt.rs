//! Conservative, comment-preserving source formatting, separate from validation.
//!
//! Compact inline layouts are retained. Multiline delimiter nesting uses four
//! spaces; trivia is normalized and pipeline aliases use canonical spellings.

use std::collections::HashSet;

use crate::{
    ast,
    source::{self, Kind},
};

pub fn format_source(source: &str) -> Result<String, String> {
    let file = crate::parse_file(source)?;
    // User functions may shadow pipeline built-ins. Never rename either side
    // of an alias pair when doing so could change function resolution.
    let mut declared = HashSet::new();
    for item in &file.items {
        match item {
            ast::Item::Test(test) => {
                for statement in &test.statements {
                    match &statement.kind {
                        ast::TestStatementKind::Let(binding) => {
                            declared.insert(binding.name.as_str());
                            collect_lambda_names(&binding.value, &mut declared);
                        }
                        ast::TestStatementKind::Expect(expr) => {
                            collect_lambda_names(expr, &mut declared)
                        }
                    }
                }
            }
            ast::Item::Parameter(parameter) => {
                declared.insert(parameter.name.as_str());
            }
            ast::Item::Function(function) => {
                declared.insert(function.name.as_str());
                declared.extend(function.params.iter().map(|param| param.name.as_str()));
                collect_lambda_names(&function.body, &mut declared);
            }
            ast::Item::Let(binding) => {
                declared.insert(binding.name.as_str());
                collect_lambda_names(&binding.value, &mut declared);
            }
            ast::Item::Expr(expr) => collect_lambda_names(expr, &mut declared),
            _ => {}
        }
    }
    let mut output = String::new();
    let mut depth = 0usize;
    let mut whitespace = "";
    let mut pipeline_name = false;
    for token in source::tokens(source)? {
        if token.kind == Kind::Space {
            whitespace = token.text;
            continue;
        }
        if matches!(token.text, ")" | "}" | "]") && token.kind == Kind::Symbol {
            depth = depth.saturating_sub(1);
        }
        let newlines = whitespace.bytes().filter(|byte| *byte == b'\n').count();
        if newlines > 0 && !output.is_empty() {
            if !output.ends_with('\n') {
                output.push('\n');
            }
            if newlines > 1 && !output.ends_with("\n\n") {
                output.push('\n');
            }
        } else if !whitespace.is_empty() && !output.is_empty() && !output.ends_with('\n') {
            output.push(' ');
        }
        if output.is_empty() || output.ends_with('\n') {
            output.push_str(&"    ".repeat(depth));
        }
        let mut text = token.text;
        if pipeline_name && token.kind == Kind::Word {
            let canonical = match text {
                "where" | "having" => "filter",
                "project" => "select",
                "join" => "inner_join",
                "sort" => "order_by",
                _ => text,
            };
            if !declared.contains(text) && !declared.contains(canonical) {
                text = canonical;
            }
        }
        output.push_str(text);
        if token.kind != Kind::Comment {
            pipeline_name = token.text == "|>";
        }
        if matches!(token.text, "(" | "{" | "[") && token.kind == Kind::Symbol {
            depth += 1;
        }
        whitespace = "";
    }
    if !output.is_empty() && !output.ends_with('\n') {
        output.push('\n');
    }
    // Refuse to write if formatting ever produces invalid syntax.
    crate::parse_file(&output)?;
    Ok(output)
}

fn collect_lambda_names<'a>(expr: &'a ast::Expr, names: &mut HashSet<&'a str>) {
    use ast::Expr;
    match expr {
        Expr::Parameter(_) => {}
        Expr::Lambda { params, body } => {
            names.extend(params.iter().map(String::as_str));
            collect_lambda_names(body, names);
        }
        Expr::Pipeline { head, steps } => {
            collect_lambda_names(head, names);
            for step in steps {
                for arg in &step.args {
                    collect_lambda_names(arg, names);
                }
            }
        }
        Expr::Call { args, .. } => {
            for arg in args {
                collect_lambda_names(arg, names);
            }
        }
        Expr::Unary { expr, .. } => collect_lambda_names(expr, names),
        Expr::Binary { left, right, .. } => {
            collect_lambda_names(left, names);
            collect_lambda_names(right, names);
        }
        Expr::If {
            condition,
            then_branch,
            else_branch,
        } => {
            for expr in [condition, then_branch, else_branch] {
                collect_lambda_names(expr, names);
            }
        }
        Expr::Match { subject, arms } => {
            collect_lambda_names(subject, names);
            for arm in arms {
                if let Some(guard) = &arm.guard {
                    collect_lambda_names(guard, names);
                }
                collect_lambda_names(&arm.value, names);
            }
        }
        Expr::Constructor { fields, .. } => {
            for (_, expr) in fields {
                collect_lambda_names(expr, names);
            }
        }
        Expr::AggregateBody { fields } => {
            for field in fields {
                collect_lambda_names(&field.expr, names);
            }
        }
        Expr::FunctionInline { body, checks } => {
            collect_lambda_names(body, names);
            for (expr, _) in checks {
                collect_lambda_names(expr, names);
            }
        }
        Expr::Ident(_)
        | Expr::String(_)
        | Expr::Int(_)
        | Expr::Decimal(_)
        | Expr::Float(_)
        | Expr::Bool(_)
        | Expr::Null
        | Expr::ColumnRef(_)
        | Expr::QualifiedColumn { .. }
        | Expr::Table { .. } => {}
    }
}

/// Explicit style check, used only by `la fmt --check` (not normal compilation).
pub fn check_format(source: &str) -> Result<(), String> {
    if format_source(source)? == source {
        Ok(())
    } else {
        Err("source is not formatted; run `la fmt <file.la>`".into())
    }
}
