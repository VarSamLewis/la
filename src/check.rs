//! Semantic checking for La files.
//!
//! This module defines the backend-independent "parse/check" pipeline used by
//! `la parse`. It can run in CI without DuckDB.
//!
//! Stages:
//! 1. Formatting/style checks - enforce strict, consistent La formatting.
//! 2. Syntax parsing - parse `.la` source into an AST.
//! 3. Name/schema resolution - resolve types, bindings, columns, and build a
//!    typed relational plan.
//! 4. Type/shape checks - validate expression types and relational operator shapes.

use crate::{ast, fmt, ir, lower, parse_file, validate};

/// Status of a check step.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StepStatus {
    /// Step is currently running.
    Running,
    /// Step completed successfully.
    Ok,
    /// Step failed with an error message.
    Failed(String),
}

/// A progress event emitted during checking.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckEvent {
    /// Stable step key.
    pub step: &'static str,
    /// Human-readable step label.
    pub label: &'static str,
    /// Current status.
    pub status: StepStatus,
}

/// Result of checking a La source file.
#[derive(Debug)]
pub struct CheckResult {
    pub ast: ast::File,
    pub plans: Vec<ir::Relation>,
}

/// Parse and semantically check a La source string.
///
/// Emits progress events for each stage. This is backend-independent and
/// intended for `la parse`.
pub fn check_source<F>(source: &str, mut report: F) -> Result<CheckResult, String>
where
    F: FnMut(CheckEvent),
{
    log::debug!("checking La source ({} bytes)", source.len());
    // Stage 1: formatting/style checks.
    report(step("format", "Formatting checks", StepStatus::Running));
    if let Err(err) = fmt::check_format(source) {
        report(step(
            "format",
            "Formatting checks",
            StepStatus::Failed(err.clone()),
        ));
        return Err(format!("[format] {err}"));
    }
    log::debug!("source formatting is valid");
    report(step("format", "Formatting checks", StepStatus::Ok));

    // Stage 2: syntax parsing.
    report(step("syntax", "Syntax parsing", StepStatus::Running));
    let ast = match parse_file(source) {
        Ok(ast) => {
            log::debug!("parsed AST: {ast:#?}");
            report(step("syntax", "Syntax parsing", StepStatus::Ok));
            ast
        }
        Err(err) => {
            report(step(
                "syntax",
                "Syntax parsing",
                StepStatus::Failed(err.clone()),
            ));
            return Err(format!("[syntax] {err}"));
        }
    };

    // Stage 3: name/schema resolution (lowering builds typed plans).
    report(step(
        "resolve",
        "Name/schema resolution",
        StepStatus::Running,
    ));
    let plans = match lower::lower_file(&ast) {
        Ok(plans) => {
            log::debug!("lowered to {} relational plan(s): {plans:#?}", plans.len());
            report(step("resolve", "Name/schema resolution", StepStatus::Ok));
            plans
        }
        Err(err) => {
            report(step(
                "resolve",
                "Name/schema resolution",
                StepStatus::Failed(err.clone()),
            ));
            return Err(format_semantic_error(
                source,
                "name/schema resolution",
                &err,
            ));
        }
    };

    // Stage 4: type/shape checks on resolved plans.
    report(step("typecheck", "Type/shape checks", StepStatus::Running));
    for (idx, plan) in plans.iter().enumerate() {
        if let Err(err) = validate::validate_plan(plan) {
            let msg = if plans.len() > 1 {
                format!("query {}: {err}", idx + 1)
            } else {
                err
            };
            report(step(
                "typecheck",
                "Type/shape checks",
                StepStatus::Failed(msg.clone()),
            ));
            return Err(format_semantic_error(source, "type/shape", &msg));
        }
        log::debug!("validated relational plan {}", idx + 1);
    }
    report(step("typecheck", "Type/shape checks", StepStatus::Ok));

    Ok(CheckResult { ast, plans })
}

/// Attach a source location to semantic diagnostics when their referenced name
/// occurs in the source. Syntax diagnostics already carry exact parser offsets;
/// this provides the same practical context for lowering/type errors until the
/// AST's source-span representation expands beyond v0.
fn format_semantic_error(source: &str, stage: &str, message: &str) -> String {
    let Some(start) = message.find('`') else {
        return format!("[{stage}] {message}");
    };
    let Some(end) = message[start + 1..].find('`') else {
        return format!("[{stage}] {message}");
    };
    let subject = &message[start + 1..start + 1 + end];
    let subject = subject.strip_prefix('.').unwrap_or(subject);
    let Some(offset) = source.find(subject) else {
        return format!("[{stage}] {message}");
    };
    let line = source[..offset]
        .bytes()
        .filter(|byte| *byte == b'\n')
        .count()
        + 1;
    let column = offset - source[..offset].rfind('\n').map_or(0, |i| i + 1) + 1;
    format!("[{stage}] {message}\n  at line {line}, column {column}")
}

/// Convenience helper for callers that don't need progress reporting.
pub fn check_source_quiet(source: &str) -> Result<CheckResult, String> {
    check_source(source, |_| {})
}

/// Build a CheckEvent.
fn step(step: &'static str, label: &'static str, status: StepStatus) -> CheckEvent {
    CheckEvent {
        step,
        label,
        status,
    }
}
