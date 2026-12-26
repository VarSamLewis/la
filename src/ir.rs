//! Typed relational intermediate representation (IR).
//!
//! This is a small v0 subset of the IR described in `ir.md`. It represents a
//! query after name/type resolution, making schemas and column references
//! explicit so SQL generation can be straightforward.

/// A scalar type in the v0 IR.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Type {
    /// Signed 64-bit integer; scalar arithmetic is checked at this width.
    Int,
    Decimal,
    /// Binary64 arithmetic, including widened binary32 source values.
    Float,
    Nullable(Box<Type>),
    Bool,
    String,
    /// A closed enum represented as its declared type name.
    Enum(String),
    /// A logical ADT type; backend storage is chosen during physical lowering.
    Adt(String),
}

impl Type {
    /// Parse a type name from a La type declaration into an IR type.
    pub fn from_name(name: &str) -> Option<Self> {
        if let Some(inner) = name.strip_suffix('?') {
            return Self::from_name(inner).map(Self::nullable);
        }
        match name {
            "Int" => Some(Self::Int),
            "Decimal" => Some(Self::Decimal),
            "Float" => Some(Self::Float),
            "Bool" => Some(Self::Bool),
            "String" => Some(Self::String),
            _ => None,
        }
    }

    pub fn base(&self) -> &Self {
        match self {
            Self::Nullable(inner) => inner.base(),
            other => other,
        }
    }

    pub fn is_nullable(&self) -> bool {
        matches!(self, Self::Nullable(_))
    }

    pub fn nullable(self) -> Self {
        if self.is_nullable() {
            self
        } else {
            Self::Nullable(Box::new(self))
        }
    }

    pub fn accepts(&self, actual: &Self) -> bool {
        self.base() == actual.base() && (self.is_nullable() || !actual.is_nullable())
    }

    /// Render the type as a SQL/DuckDB-friendly name for display/debugging.
    pub fn as_str(&self) -> &str {
        match self {
            Type::Int => "Int",
            Type::Decimal => "Decimal",
            Type::Float => "Float",
            Type::Nullable(inner) => inner.as_str(),
            Type::Bool => "Bool",
            Type::String => "String",
            Type::Enum(name) => name,
            Type::Adt(name) => name,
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

/// Backend-independent logical algebraic data type definition.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdtDefinition {
    pub name: String,
    pub variants: Vec<AdtVariant>,
}

/// One logical ADT variant and its named payload fields.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdtVariant {
    pub name: String,
    pub fields: Vec<Field>,
}

/// Mapping from one logical field to the columns in a physical schema.
///
/// Keeping this mapping explicit lets SQL generation and a backend optimizer
/// refer to the same logical field without reconstructing physical names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PhysicalFieldMapping {
    pub logical_name: String,
    pub columns: Vec<Field>,
    pub representation: PhysicalRepresentation,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PhysicalRepresentation {
    PortableFlattened,
    BackendNative,
}

/// A scalar expression in a query plan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Expr {
    /// A typed external value, bound by the database driver at execution.
    Parameter(crate::parameters::Parameter),
    /// Preserve a resolved logical type across physical column-path rewriting.
    /// This is metadata only: it neither converts values nor refines nullability.
    TypeAnnotation {
        expr: Box<Expr>,
        ty: Type,
    },
    /// Explicit, null-preserving canonical numeric representation.
    NumericCast {
        expr: Box<Expr>,
        target: NumericType,
        nullable: bool,
    },
    /// Signed-128 checked accumulation, followed by a checked signed-64 result.
    CheckedIntSum {
        expr: Box<Expr>,
    },
    /// A column reference qualified by relation alias/name.
    Column {
        relation: String,
        name: String,
    },
    /// A literal value.
    Literal(Literal),
    /// A function call, such as `avg(...)`.
    Call {
        function: String,
        args: Vec<Expr>,
    },
    /// A unary operation, such as `not`.
    Unary {
        op: UnaryOp,
        expr: Box<Expr>,
    },
    /// A binary operation, such as equality in a join condition.
    Binary {
        op: BinaryOp,
        left: Box<Expr>,
        right: Box<Expr>,
    },
    /// A typed enum match, rendered as SQL `CASE`.
    Case {
        subject: Box<Expr>,
        arms: Vec<CaseArm>,
        invalid: Option<Box<Expr>>,
    },
    /// Searched SQL CASE expression for source-level if/then/else.
    IfCase {
        arms: Vec<(Expr, Expr)>,
        else_expr: Box<Expr>,
    },
    Construct {
        ty: String,
        variant: String,
        fields: Vec<(String, Expr)>,
        adt_variants: Vec<AdtVariant>,
    },
    IsNull {
        expr: Box<Expr>,
        negated: bool,
    },
    FieldAccess {
        expr: Box<Expr>,
        field: String,
        ty: Type,
    },
    /// A payload bound under a validated variant arm. Removes only the
    /// nullability introduced by an enclosing nullable ADT or outer join.
    PatternBinding {
        expr: Box<Expr>,
        ty: Type,
    },
}

impl Expr {
    /// Visit this expression and all children, including guards and ADT checks.
    pub fn visit(&self, visitor: &mut impl FnMut(&Expr)) {
        visitor(self);
        match self {
            Self::Unary { expr, .. }
            | Self::NumericCast { expr, .. }
            | Self::CheckedIntSum { expr }
            | Self::IsNull { expr, .. }
            | Self::FieldAccess { expr, .. }
            | Self::PatternBinding { expr, .. } => expr.visit(visitor),
            Self::TypeAnnotation { expr, .. } => expr.visit(visitor),
            Self::Binary { left, right, .. } => {
                left.visit(visitor);
                right.visit(visitor);
            }
            Self::Call { args, .. } => {
                for arg in args {
                    arg.visit(visitor);
                }
            }
            Self::Case {
                subject,
                arms,
                invalid,
            } => {
                subject.visit(visitor);
                for arm in arms {
                    if let Some(guard) = &arm.guard {
                        guard.visit(visitor);
                    }
                    arm.value.visit(visitor);
                }
                if let Some(invalid) = invalid {
                    invalid.visit(visitor);
                }
            }
            Self::IfCase { arms, else_expr } => {
                for (condition, value) in arms {
                    condition.visit(visitor);
                    value.visit(visitor);
                }
                else_expr.visit(visitor);
            }
            Self::Construct { fields, .. } => {
                for (_, value) in fields {
                    value.visit(visitor);
                }
            }
            Self::Column { .. } | Self::Literal(_) | Self::Parameter(_) => {}
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NumericType {
    Int64,
    Float64,
}

impl NumericType {
    pub fn ty(self, nullable: bool) -> Type {
        let ty = match self {
            Self::Int64 => Type::Int,
            Self::Float64 => Type::Float,
        };
        if nullable { ty.nullable() } else { ty }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CaseArm {
    pub variant: Option<String>,
    pub is_null: bool,
    pub fields: Vec<(String, String)>,
    pub guard: Option<Expr>,
    pub value: Expr,
}

/// Supported unary operators.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UnaryOp {
    Not,
    Plus,
    Minus,
}

/// Literal scalar values in the v0 IR.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Literal {
    Int(i64),
    Decimal(String),
    Float(String),
    String(String),
    Bool(bool),
    Null,
    Enum { ty: String, variant: String },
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
/// Ordering is established by Sort and preserved by Filter, Assert, Project, and Limit,
/// including when Project drops/changes a sort key. Join, Aggregate, and Distinct
/// clear ordering. SQL shaping carries hidden keys across scopes as needed;
/// these are not logical schema fields. A later Sort replaces earlier ordering.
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
    /// Validate every input row before consuming this relation. Identity on success.
    Assert {
        input: Box<Relation>,
        predicate: Expr,
        message: String,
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
    /// Sort rows, NULLs last in either direction; ties have unspecified order.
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
    /// Visit all scalar expressions in this plan and its inputs.
    pub fn visit_exprs(&self, visitor: &mut impl FnMut(&Expr)) {
        match self {
            Self::Filter { predicate, .. } | Self::Assert { predicate, .. } => {
                predicate.visit(visitor)
            }
            Self::Project { columns, .. } => {
                for column in columns {
                    column.expr.visit(visitor);
                }
            }
            Self::Join { condition, .. } => condition.visit(visitor),
            Self::Aggregate {
                keys, aggregates, ..
            } => {
                for column in keys.iter().chain(aggregates) {
                    column.expr.visit(visitor);
                }
            }
            Self::Sort { keys, .. } => {
                for key in keys {
                    key.expr.visit(visitor);
                }
            }
            Self::Scan { .. } | Self::Limit { .. } | Self::Distinct { .. } => {}
        }
        for input in self.inputs() {
            input.visit_exprs(visitor);
        }
    }

    /// Return the output schema of this relation node.
    pub fn schema(&self) -> &[Field] {
        match self {
            Relation::Scan { schema, .. } => schema,
            Relation::Filter { schema, .. } => schema,
            Relation::Assert { schema, .. } => schema,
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
            Relation::Assert { input, .. } => vec![input],
            Relation::Project { input, .. } => vec![input],
            Relation::Join { left, right, .. } => vec![left, right],
            Relation::Aggregate { input, .. } => vec![input],
            Relation::Sort { input, .. } => vec![input],
            Relation::Limit { input, .. } => vec![input],
            Relation::Distinct { input, .. } => vec![input],
        }
    }

    pub fn has_assertions(&self) -> bool {
        matches!(self, Self::Assert { .. })
            || self.inputs().iter().any(|input| input.has_assertions())
    }
}
