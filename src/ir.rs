//! Typed relational intermediate representation (IR).
//!
//! This is a small v0 subset of the IR described in `ir.md`. It represents a
//! query after name/type resolution, making schemas and column references
//! explicit so SQL generation can be straightforward.

/// A scalar type in the v0 IR.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Type {
    Int,
    Decimal,
    Bool,
    String,
}

impl Type {
    /// Parse a type name from a La type declaration into an IR type.
    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "Int" => Some(Self::Int),
            "Decimal" => Some(Self::Decimal),
            "Bool" => Some(Self::Bool),
            "String" => Some(Self::String),
            _ => None,
        }
    }

    /// Render the type as a SQL/DuckDB-friendly name for display/debugging.
    pub fn as_str(&self) -> &'static str {
        match self {
            Type::Int => "Int",
            Type::Decimal => "Decimal",
            Type::Bool => "Bool",
            Type::String => "String",
        }
    }
}

/// A named, typed field in a relation schema.
///
/// `relation` identifies where the field comes from (scan alias, or a synthetic
/// name for computed outputs). This makes post-join column resolution explicit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Field {
    /// Relation/alias that owns this field, e.g. `c`, `s`, or `agg`.
    pub relation: String,
    /// Column/field name.
    pub name: String,
    /// Scalar type of the field.
    pub ty: Type,
}

/// A scalar expression in a query plan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Expr {
    /// A column reference qualified by relation alias/name.
    Column { relation: String, name: String },
    /// A literal value.
    Literal(Literal),
    /// A function call, such as `avg(...)`.
    Call { function: String, args: Vec<Expr> },
    /// A unary operation, such as `not`.
    Unary { op: UnaryOp, expr: Box<Expr> },
    /// A binary operation, such as equality in a join condition.
    Binary {
        op: BinaryOp,
        left: Box<Expr>,
        right: Box<Expr>,
    },
}

/// Supported unary operators.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UnaryOp {
    Not,
}

/// Literal scalar values in the v0 IR.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Literal {
    Int(i64),
    String(String),
    Bool(bool),
}

/// Supported binary operators in the v0 IR.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BinaryOp {
    Eq,
    NotEq,
    Lt,
    Lte,
    Gt,
    Gte,
    And,
    Or,
    Add,
    Sub,
    Mul,
    Div,
}

/// A named expression, used for aggregate keys/outputs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NamedExpr {
    /// Output name.
    pub name: String,
    /// Expression producing the value.
    pub expr: Expr,
}

/// Join kinds supported by the v0 IR.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JoinKind {
    Inner,
    Left,
}

/// A relational query plan.
///
/// Each variant represents a relational operation. Schemas are carried explicitly
/// so later stages know the output shape at every node.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Relation {
    /// Scan a physical table with a known schema and alias.
    Scan {
        table: String,
        alias: String,
        schema: Vec<Field>,
    },
    /// Filter rows by a predicate.
    Filter {
        input: Box<Relation>,
        predicate: Expr,
        schema: Vec<Field>,
    },
    /// Project/select named output columns.
    Project {
        input: Box<Relation>,
        columns: Vec<NamedExpr>,
        schema: Vec<Field>,
    },
    /// Join two relations.
    Join {
        left: Box<Relation>,
        right: Box<Relation>,
        kind: JoinKind,
        condition: Expr,
        schema: Vec<Field>,
    },
    /// Group and aggregate a relation.
    Aggregate {
        input: Box<Relation>,
        keys: Vec<NamedExpr>,
        aggregates: Vec<NamedExpr>,
        schema: Vec<Field>,
    },
    /// Sort rows.
    Sort {
        input: Box<Relation>,
        keys: Vec<SortKey>,
        schema: Vec<Field>,
    },
    /// Limit rows.
    Limit {
        input: Box<Relation>,
        count: usize,
        schema: Vec<Field>,
    },
    /// Remove duplicate rows.
    Distinct {
        input: Box<Relation>,
        schema: Vec<Field>,
    },
}

/// A sort key with direction.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SortKey {
    pub expr: Expr,
    pub direction: SortDirection,
}

/// Sort direction.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SortDirection {
    Asc,
    Desc,
}

impl Relation {
    /// Return the output schema of this relation node.
    pub fn schema(&self) -> &[Field] {
        match self {
            Relation::Scan { schema, .. } => schema,
            Relation::Filter { schema, .. } => schema,
            Relation::Project { schema, .. } => schema,
            Relation::Join { schema, .. } => schema,
            Relation::Aggregate { schema, .. } => schema,
            Relation::Sort { schema, .. } => schema,
            Relation::Limit { schema, .. } => schema,
            Relation::Distinct { schema, .. } => schema,
        }
    }

    /// Return child relations for recursive traversal.
    pub fn inputs(&self) -> Vec<&Relation> {
        match self {
            Relation::Scan { .. } => vec![],
            Relation::Filter { input, .. } => vec![input],
            Relation::Project { input, .. } => vec![input],
            Relation::Join { left, right, .. } => vec![left, right],
            Relation::Aggregate { input, .. } => vec![input],
            Relation::Sort { input, .. } => vec![input],
            Relation::Limit { input, .. } => vec![input],
            Relation::Distinct { input, .. } => vec![input],
        }
    }
}
