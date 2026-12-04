//! La compiler library.
//!
//! This crate currently provides the v0 frontend for the La language:
//! - `ast`: data structures representing parsed La source code
//! - `parser`: Winnow-based parser that turns `.la` source text into an AST
//! - `ir`: typed relational intermediate representation
//! - `lower`: lowering pass from AST to IR
//! - `sql`: SQL code generation from IR
//! - `exec`: DuckDB execution helpers
//!
//! The public `parse_file` function is the main entry point for parsing.

/// AST types produced by the parser.
pub mod ast;
/// Typed relational intermediate representation.
pub mod ir;
/// AST -> IR lowering pass.
pub mod lower;
/// Parser implementation for the v0 La surface syntax.
pub mod parser;
/// DuckDB execution helpers.
pub mod exec;
/// SQL code generation.
pub mod sql;

// Re-export the top-level parse function so callers can use `la::parse_file(...)`.
pub use parser::parse_file;
