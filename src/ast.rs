//! Abstract Syntax Tree (AST) for the v0 La surface syntax.
//!
//! These types represent the structure of parsed `.la` source files. They are
//! intentionally parse-oriented and lightweight: they preserve what was written
//! in source, but do not yet perform type checking or lower into the relational
//! IR described in `ir.md`.

/// A parsed La source file.
///
/// A file is a sequence of top-level items in source order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct File {
    /// Top-level declarations and expressions in the file.
    pub items: Vec<Item>,
}

/// A top-level item in a La file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Item {
    /// A backend-independent scalar example test.
    Test(TestDecl),
    /// An externally supplied scalar value; never a source-level constant.
    Parameter(ParameterDecl),
    /// A schema/type declaration, e.g. `type Customer = { ... }`.
    TypeDecl(TypeDecl),
    /// A name binding, e.g. `let customers = table<Customer>("CUSTOMER")`.
    Let(LetBinding),
    /// A pure scalar function declaration.
    Function(FunctionDecl),
    /// A bare expression, e.g. the final pipeline query in the v0 example.
    Expr(Expr),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TestDecl {
    pub name: String,
    pub statements: Vec<TestStatement>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TestStatement {
    pub kind: TestStatementKind,
    /// Byte offset into the complete source file.
    pub offset: usize,
    /// Original statement text, for failure diagnostics.
    pub source: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TestStatementKind {
    Let(LetBinding),
    Expect(Expr),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParameterDecl {
    pub name: String,
    pub ty: TypeRef,
    pub decimal: Option<(u8, u8)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FunctionDecl {
    pub name: String,
    pub params: Vec<FunctionParam>,
    pub return_type: Option<TypeRef>,
    pub body: Expr,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FunctionParam {
    pub name: String,
    pub ty: TypeRef,
}

/// A type declaration defining either a row/schema shape or an enum ADT.
///
/// Example:
/// ```la
/// type Customer = {
///     CUSTOMER_ID: Int,
///     NAME: String
/// }
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TypeDecl {
    /// The declared type name, such as `Customer`.
    pub name: String,
    /// The declared type body.
    pub body: TypeDeclBody,
}

/// The supported v0.1 type declaration forms.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TypeDeclBody {
    /// A row/schema declaration: `{ FIELD: Type, ... }`.
    Record(Vec<Field>),
    /// A transparent alias such as `type SaleId = Int`.
    Alias(TypeRef),
    /// An algebraic data type: `Pending | Card { last4: String }`.
    Enum(Vec<VariantDecl>),
}

/// A single ADT variant, optionally carrying a named record payload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VariantDecl {
    pub name: String,
    pub fields: Vec<Field>,
}

/// A single field inside a type declaration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Field {
    /// The field/column name, such as `CUSTOMER_ID`.
    pub name: String,
    /// The field's declared type reference, such as `Int`.
    pub ty: TypeRef,
}

/// A reference to a named type.
///
/// For v0 this is just an identifier like `Int`, `String`, or `Decimal`.
/// More complex type forms (Option, List, generics, etc.) can be added later.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TypeRef {
    /// The referenced type name.
    pub name: String,
}

/// A `let` binding that assigns a name to an expression.
///
/// Example:
/// ```la
/// let customers = table<Customer>("CUSTOMER")
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LetBinding {
    /// The bound variable name.
    pub name: String,
    /// The expression whose value is bound to `name`.
    pub value: Expr,
}

/// An expression in the v0 La syntax.
///
/// This enum mixes scalar expressions, relation-producing expressions, and a few
/// syntax-specific forms (like pipeline steps' aggregate bodies/lambdas) to keep
/// the v0 parser simple.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Expr {
    /// Resolved external parameter, inserted during name resolution only.
    Parameter(crate::parameters::Parameter),
    /// A plain identifier, e.g. `customers` or `sales`.
    Ident(String),

    /// A string literal, e.g. `"CUSTOMER"`.
    String(String),

    /// An integer literal, e.g. `42`.
    Int(i64),
    /// Exact decimal source text, never parsed through binary floating point.
    Decimal(String),
    /// Approximate floating-point source text (without its `f` suffix).
    Float(String),

    /// A boolean literal, e.g. `true` or `false`.
    Bool(bool),
    Null,

    /// An unqualified column reference in pipeline context, e.g. `.AMOUNT`.
    ColumnRef(String),

    /// A qualified column reference, e.g. `c.CUSTOMER_ID`.
    QualifiedColumn {
        /// The relation/alias qualifier, such as `c` or `s`.
        relation: String,
        /// The column name, such as `CUSTOMER_ID`.
        name: String,
    },

    /// A table source expression, e.g. `table<Customer>("CUSTOMER")`.
    ///
    /// The type argument supplies the La-declared schema; the string names the
    /// physical table/catalog object.
    Table {
        /// The declared row type for this table.
        ty: TypeRef,
        /// The physical table name.
        name: String,
    },

    /// A function/call expression, e.g. `avg(.AMOUNT)`.
    Call {
        /// The called function name.
        name: String,
        /// Argument expressions passed to the function.
        args: Vec<Expr>,
    },

    /// Internal lowering wrapper retaining call-site argument type checks.
    FunctionInline {
        body: Box<Expr>,
        checks: Vec<(Expr, TypeRef)>,
    },

    /// A unary operator expression, e.g. `not .ACTIVE`.
    Unary {
        op: UnaryOp,
        expr: Box<Expr>,
    },

    /// A binary operator expression, e.g. `c.CUSTOMER_ID == s.CUSTOMER_ID`.
    Binary {
        /// Left-hand operand.
        left: Box<Expr>,
        /// Operator to apply.
        op: BinaryOp,
        /// Right-hand operand.
        right: Box<Expr>,
    },

    /// Pattern-match an enum-only ADT value.
    Match {
        subject: Box<Expr>,
        arms: Vec<MatchArm>,
    },
    If {
        condition: Box<Expr>,
        then_branch: Box<Expr>,
        else_branch: Box<Expr>,
    },
    Constructor {
        variant: String,
        fields: Vec<(String, Expr)>,
    },

    /// A pipeline expression.
    ///
    /// Example:
    /// ```la
    /// customers
    /// |> left_join(...)
    /// |> group_by(.CUSTOMER_ID)
    /// ```
    Pipeline {
        /// The initial/head expression that feeds the pipeline.
        head: Box<Expr>,
        /// Pipeline steps applied in order.
        steps: Vec<PipelineStep>,
    },

    /// An aggregate body used by the `aggregate { ... }` step.
    ///
    /// This is represented as an expression so it can be passed as a pipeline
    /// step argument in the current simple AST.
    AggregateBody {
        /// Named aggregate output fields.
        fields: Vec<AggregateField>,
    },

    /// A lambda expression, used by joins in v0.
    ///
    /// Example: `(c, s) -> c.CUSTOMER_ID == s.CUSTOMER_ID`
    Lambda {
        /// Parameter names in declaration order.
        params: Vec<String>,
        /// Lambda body expression.
        body: Box<Expr>,
    },
}

/// One `Variant -> expression` branch in a match expression.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MatchArm {
    pub pattern: MatchPattern,
    pub guard: Option<Box<Expr>>,
    pub value: Expr,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MatchPattern {
    Null,
    Variant {
        name: String,
        fields: Vec<(String, String)>,
    },
    Wildcard,
}

/// Supported unary operators.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UnaryOp {
    Not,
    Plus,
    Minus,
}

/// Supported binary operators in v0.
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

/// One step in a pipeline.
///
/// v0 keeps steps generic (`name` + `args`) so parsing is straightforward.
/// Semantic validation/lowering can later interpret known steps like
/// `left_join`, `group_by`, and `aggregate`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PipelineStep {
    /// The step name, e.g. `left_join`.
    pub name: String,
    /// Arguments passed to the step.
    pub args: Vec<Expr>,
}

/// A named field inside an `aggregate { ... }` body.
///
/// Example: `AVG_AMOUNT = avg(.AMOUNT)`
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AggregateField {
    /// Output field name for this aggregate.
    pub name: String,
    /// Expression used to compute the aggregate value.
    pub expr: Expr,
}
