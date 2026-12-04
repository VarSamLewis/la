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
    /// A function call, such as `avg(...)`.
    Call { function: String, args: Vec<Expr> },
    /// A binary operation, such as equality in a join condition.
    Binary {
        op: BinaryOp,
        left: Box<Expr>,
        right: Box<Expr>,
    },
}

/// Supported binary operators in the v0 IR.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BinaryOp {
    Eq,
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
}

impl Relation {
    /// Return the output schema of this relation node.
    pub fn schema(&self) -> &[Field] {
        match self {
            Relation::Scan { schema, .. } => schema,
            Relation::Join { schema, .. } => schema,
            Relation::Aggregate { schema, .. } => schema,
        }
    }
}
