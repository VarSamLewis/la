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

/// A stable, machine-readable reason a target cannot preserve La semantics.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContractCode {
    DecimalUnavailable,
    DecimalPrecision,
    DecimalScale,
    DecimalRounding,
    DivisionSemantics,
    AverageSemantics,
    IntegerSemantics,
    AggregateSemantics,
    FloatSemantics,
    DecimalCatalog,
    IntegerRange,
}

impl ContractCode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::DecimalUnavailable => "E_BACKEND_DECIMAL",
            Self::DecimalPrecision => "E_DECIMAL_PRECISION",
            Self::DecimalScale => "E_DECIMAL_SCALE",
            Self::DecimalRounding => "E_DECIMAL_ROUNDING",
            Self::DivisionSemantics => "E_DIVISION_SEMANTICS",
            Self::AverageSemantics => "E_AVERAGE_SEMANTICS",
            Self::IntegerSemantics => "E_INTEGER_SEMANTICS",
            Self::AggregateSemantics => "E_AGGREGATE_SEMANTICS",
            Self::FloatSemantics => "E_FLOAT_SEMANTICS",
            Self::DecimalCatalog => "E_DECIMAL_CATALOG",
            Self::IntegerRange => "E_INTEGER_RANGE",
        }
    }
}

/// Backend contract failures carry logical query locations, not guessed source
/// spans. AST/IR expressions do not yet retain source spans through inlining.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContractDiagnostic {
    pub code: ContractCode,
    pub backend: &'static str,
    pub context: String,
    pub expression: String,
    pub required: String,
    pub limitation: String,
    pub help: String,
}

impl std::fmt::Display for ContractDiagnostic {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "error[{}]: backend cannot preserve La's contract\n  target: {}\n  at: {}\n  expression: {}\n  required: {}\n  limitation: {}\n  help: {}",
            self.code.as_str(),
            self.backend,
            self.context,
            self.expression,
            self.required,
            self.limitation,
            self.help
        )
    }
}

impl std::error::Error for ContractDiagnostic {}
