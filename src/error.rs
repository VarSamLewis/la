//! Diagnostic and error types.
//!
//! v0 uses simple string errors in many places; this module provides a small
//! structured diagnostic type so we can evolve toward line/column/span-aware
//! errors without rewriting the whole compiler.

/// Severity of a diagnostic.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Severity {
    Error,
    Warning,
}

/// A compiler diagnostic.
///
/// `span` is optional for now because the parser/AST do not yet carry source
/// locations. Stage 1 (syntax diagnostics) should populate it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diagnostic {
    pub severity: Severity,
    pub message: String,
    pub span: Option<Span>,
}

/// A byte/span range in source text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Span {
    pub start: usize,
    pub end: usize,
}

impl Diagnostic {
    /// Create an error diagnostic without source location.
    pub fn error(message: impl Into<String>) -> Self {
        Self {
            severity: Severity::Error,
            message: message.into(),
            span: None,
        }
    }
}

impl std::fmt::Display for Diagnostic {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match &self.span {
            Some(span) => write!(f, "{}..{}: {}", span.start, span.end, self.message),
            None => write!(f, "{}", self.message),
        }
    }
}
