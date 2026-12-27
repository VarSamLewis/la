//! La compiler library.
//!
//! v0 compiler pipeline:
//! - `parse`/`ast`: syntax parsing
//! - `check`/`lower`/`ir`: name resolution, type/shape checks, typed plan
//! - `sql`: SQL code generation
//! - `backend`: backend-specific execution/catalog checks
//!
//! CLI contract (target):
//! - `la parse`: syntax + semantic checks, no backend required
//! - `la compile`: parse/check + SQL emission (+ backend catalog checks when applicable)
//! - `la run`: compile + execute

/// AST types produced by the parser.
pub mod ast;
/// Backend integrations (DuckDB, etc.).
pub mod backend;
/// Backend-independent semantic checks.
pub mod check;
/// Diagnostic/error types.
pub mod error;
/// Backend-independent, bounded scalar evaluation.
pub mod eval;
/// Embeddable compilation and typed query execution.
pub mod execution;
/// Source formatting and explicit style checks.
pub mod fmt;
/// Typed relational intermediate representation.
pub mod ir;
/// AST -> IR lowering pass.
pub mod lower;
/// Canonical numeric conversions and checked aggregate lowering.
pub mod numeric;
/// Typed external values and compiled-query binding manifests.
pub mod parameters;
/// Parser implementation for the v0 La surface syntax.
pub mod parser;
/// Backend-independent logical-to-physical schema lowering.
pub mod physical;
/// Interactive command-line REPL.
pub mod repl;
mod source;
/// SQL code generation.
pub mod sql;
/// Source string decoding.
pub mod strings;
/// Native scalar example tests.
pub mod testing;
/// Shared scalar typing and built-in signatures.
pub mod typing;
/// Type and shape validation.
pub mod validate;

// Re-export the top-level parse function for convenience.
pub use parser::parse_file;
