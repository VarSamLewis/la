//! Native behavior profiles, not connectors or claims of complete SQL support.
//! Adapters must explicitly provide lowering that preserves La's contracts.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DecimalLimits {
    pub precision: u32,
    pub scale: u32,
    /// For example BigQuery NUMERIC has 29 integer digits, independently of p.
    pub integer_digits: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DecimalArithmetic {
    /// Exact +, -, * within capacity; errors rather than reducing scale.
    ExactOrError,
    /// Native operators can round intermediate results. Needs custom lowering.
    MayRound,
    Unavailable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DivisionBehavior {
    IeeeFloat,
    Error,
    Null,
    SessionDependent,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IntegerArithmetic {
    Checked,
    PromotesToFloat,
    DecimalFamily,
    SessionDependent,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BackendCapabilities {
    pub name: &'static str,
    pub decimal: Option<DecimalLimits>,
    pub decimal_arithmetic: DecimalArithmetic,
    /// Behavior of division after converting operands to the target Float type.
    pub float_division: DivisionBehavior,
    pub integer_arithmetic: IntegerArithmetic,
    /// Native AVG result families; adapters may explicitly cast inputs instead.
    pub float_average_on_int: bool,
    pub float_average_on_decimal: bool,
    pub float_special_values: bool,
    pub nan_equals_itself: bool,
    /// Adapter implements signed-128 checked accumulation and a checked Int64 result.
    pub checked_integer_sum: bool,
}

impl BackendCapabilities {
    pub const DUCKDB: Self = Self {
        name: "DuckDB",
        decimal: Some(DecimalLimits {
            precision: 38,
            scale: 38,
            integer_digits: 38,
        }),
        decimal_arithmetic: DecimalArithmetic::ExactOrError,
        float_division: DivisionBehavior::IeeeFloat,
        integer_arithmetic: IntegerArithmetic::Checked,
        float_average_on_int: true,
        float_average_on_decimal: true,
        float_special_values: true,
        nan_equals_itself: true,
        checked_integer_sum: true,
    };

    pub const POSTGRESQL: Self = Self {
        name: "PostgreSQL",
        // Unconstrained NUMERIC arithmetic, not the 1000-digit typmod limit.
        decimal: Some(DecimalLimits {
            precision: 147455,
            scale: 16383,
            integer_digits: 131072,
        }),
        decimal_arithmetic: DecimalArithmetic::ExactOrError,
        float_division: DivisionBehavior::Error,
        integer_arithmetic: IntegerArithmetic::Checked,
        float_average_on_int: false,
        float_average_on_decimal: false,
        float_special_values: true,
        nan_equals_itself: true,
        checked_integer_sum: false,
    };

    pub const SQLITE: Self = Self {
        name: "SQLite (core)",
        decimal: None,
        decimal_arithmetic: DecimalArithmetic::Unavailable,
        float_division: DivisionBehavior::Null,
        integer_arithmetic: IntegerArithmetic::PromotesToFloat,
        float_average_on_int: true,
        float_average_on_decimal: true,
        float_special_values: false,
        nan_equals_itself: false,
        checked_integer_sum: false,
    };

    pub const MYSQL: Self = Self {
        name: "MySQL 8.4",
        decimal: Some(DecimalLimits {
            precision: 65,
            scale: 30,
            integer_digits: 65,
        }),
        decimal_arithmetic: DecimalArithmetic::MayRound,
        float_division: DivisionBehavior::Null,
        integer_arithmetic: IntegerArithmetic::Checked,
        float_average_on_int: false,
        float_average_on_decimal: false,
        float_special_values: false,
        nan_equals_itself: false,
        checked_integer_sum: false,
    };

    pub const SQL_SERVER: Self = Self {
        name: "SQL Server",
        decimal: Some(DecimalLimits {
            precision: 38,
            scale: 38,
            integer_digits: 38,
        }),
        decimal_arithmetic: DecimalArithmetic::MayRound,
        float_division: DivisionBehavior::SessionDependent,
        // Checked behavior requires ANSI arithmetic settings; see contract docs.
        integer_arithmetic: IntegerArithmetic::SessionDependent,
        float_average_on_int: false,
        float_average_on_decimal: false,
        float_special_values: false,
        nan_equals_itself: false,
        checked_integer_sum: false,
    };

    pub const BIGQUERY: Self = Self {
        name: "BigQuery (BIGNUMERIC)",
        // Conservative parameterized BIGNUMERIC envelope; do not assume all
        // values with the partially supported 77th digit are representable.
        decimal: Some(DecimalLimits {
            precision: 76,
            scale: 38,
            integer_digits: 38,
        }),
        decimal_arithmetic: DecimalArithmetic::MayRound,
        float_division: DivisionBehavior::Error,
        integer_arithmetic: IntegerArithmetic::Checked,
        float_average_on_int: true,
        float_average_on_decimal: false,
        float_special_values: true,
        nan_equals_itself: false,
        checked_integer_sum: false,
    };

    pub const SNOWFLAKE: Self = Self {
        name: "Snowflake (NUMBER)",
        decimal: Some(DecimalLimits {
            precision: 38,
            scale: 37,
            integer_digits: 38,
        }),
        decimal_arithmetic: DecimalArithmetic::MayRound,
        float_division: DivisionBehavior::Error,
        integer_arithmetic: IntegerArithmetic::DecimalFamily,
        float_average_on_int: false,
        float_average_on_decimal: false,
        float_special_values: true,
        nan_equals_itself: true,
        checked_integer_sum: false,
    };
}
