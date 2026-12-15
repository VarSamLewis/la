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
/// Formatting checks.
pub mod fmt;
/// Typed relational intermediate representation.
pub mod ir;
/// AST -> IR lowering pass.
pub mod lower;
/// Parser implementation for the v0 La surface syntax.
pub mod parser;
/// Interactive command-line REPL.
pub mod repl;
/// Backend-independent logical-to-physical schema lowering.
pub mod physical;
/// Stateful interactive query sessions and submission framing.
pub mod repl;
/// SQL code generation.
pub mod sql;
/// Type and shape validation.
pub mod validate;

// Re-export the top-level parse function for convenience.
pub use parser::parse_file;
