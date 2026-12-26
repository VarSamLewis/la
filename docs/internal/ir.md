# La typed relational IR

This document describes the compiler's current typed relational IR as
implemented in `src/ir.rs`. The surface syntax is defined in
[syntax reference](../reference/syntax.md).

The IR is **planning-oriented**: it represents resolved, typed relational operations. SQL query shaping/rendering is a separate phase (`src/sql.rs`) that converts IR into a SQL query model and then renders SQL.

Numeric lowering (`src/numeric.rs`) inserts null-preserving `NumericCast`
expressions targeting `Int64` or `Float64`, without changing logical schemas.
`CheckedIntSum` encodes signed-128 accumulation with a checked signed-64 nullable
result. This makes widths and aggregate policy explicit before dialect rendering;
backends cannot silently inherit source-column arithmetic widths. See
[backend contracts](backend-contracts.md) for capability checks and diagnostics.
`TypeAnnotation` preserves resolved non-numeric column types through physical
path rewriting; unlike `PatternBinding`, it cannot refine nullability. It emits
only its underlying expression and prevents repeated lowering from guessing the
type of a native STRUCT field from an already-rewritten scan schema.

Ordering is a property of the relational tree: `Sort` establishes it;
`Filter`, `Assert`, `Project` (including lowered maps), and `Limit` preserve it;
`Join`, `Aggregate`, and `Distinct` clear it. Another `Sort` replaces it.
SQL lowering tracks the effective keys in `SqlQuery.order_by`. At preserving
subquery boundaries, it projects collision-safe hidden key columns and emits
an outer `ORDER BY` referencing them. Logical output projections exclude these
columns, including before DISTINCT so they cannot affect row equality. Inner
ordered limits remain in place. Every key renders explicit `NULLS LAST`, in
either direction; no stability or implicit tie-breaking is promised.

Join input aliasing renames scans directly, but wraps derived relations in an
identity `Project` with a rebound output schema. Its expressions still reference
the original input scope. SQL FROM shaping emits the projection as a subquery
under the join lambda alias, so internal names, filters, aggregates, and ordered
limits are not rewritten or moved across the join. Derived inputs must expose
unique output names (case-insensitively for SQL), otherwise users must project
distinct names first. This boundary preserves types and numeric catalog facts;
left-join null extension still happens only in the join's output schema.

## 1. Type system

```rust
pub enum Type {
    Int,
    Decimal,
    Float,
    Nullable(Box<Type>),
    Bool,
    String,
    Enum(String),
    Adt(String),
}

pub struct Field {
    pub relation: String, // scan alias or synthetic output relation name (e.g. "agg", "sel")
    pub name: String,
    pub ty: Type,
}
```

Notes:
- `Field.relation` makes column references explicit after joins/projections.
- Nullability is explicit through `Nullable`; general Option/List types, dates,
  and timestamps remain deferred. Float, enum, and payload ADT types are implemented.

## 2. Scalar expression IR

The expression outline below shows the core subset, not the complete enum. The
implementation additionally includes typed parameters, unary operators,
null checks, CASE/if expressions, ADT construction and field access, pattern
bindings, type annotations, and the numeric nodes described above. See
`src/ir.rs` for the complete representation.

```rust
pub enum Expr {
    Column { relation: String, name: String },
    Literal(Literal),
    Call { function: String, args: Vec<Expr> },
    Binary { op: BinaryOp, left: Box<Expr>, right: Box<Expr> },
}

pub enum Literal {
    Int(i64),
    Decimal(String),
    Float(String),
    String(String),
    Bool(bool),
    Null,
    Enum { ty: String, variant: String },
}

pub enum BinaryOp {
    Eq, NotEq, Lt, Lte, Gt, Gte,
    And, Or,
    Add, Sub, Mul, Div,
}
```

## 3. Relational IR

Each relation node carries an explicit output `schema` so later stages (validation, SQL shaping) know the output shape.

`Assert { input, predicate, message, schema }` is an identity on successful
validation, not a filter. Its predicate is Bool/Bool? and cannot contain aggregate
calls. SQL compilation extracts assertions in dependency order before shaping
the consuming SELECT. Each becomes a separate EXISTS/CASE/error preflight that
rejects false and NULL. `CompiledQuery.assertions` carries their SQL and binding
manifests; `result_sql()` exposes the final SELECT, while `sql` includes the
entire BEGIN/checks/result/COMMIT script. The DuckDB runner executes the parts
in one transaction and rolls back on error. Generic adapters must opt into this
execution contract rather than silently omitting checks.

```rust
pub enum Relation {
    Scan {
        table: String,
        alias: String,
        schema: Vec<Field>,
    },
    Filter {
        input: Box<Relation>,
        predicate: Expr,
        schema: Vec<Field>,
    },
    Assert {
        input: Box<Relation>,
        predicate: Expr,
        message: String,
        schema: Vec<Field>,
    },
    Project {
        input: Box<Relation>,
        columns: Vec<NamedExpr>,
        schema: Vec<Field>,
    },
    Join {
        left: Box<Relation>,
        right: Box<Relation>,
        kind: JoinKind,
        condition: Expr,
        schema: Vec<Field>,
    },
    Aggregate {
        input: Box<Relation>,
        keys: Vec<NamedExpr>,
        aggregates: Vec<NamedExpr>,
        schema: Vec<Field>,
    },
    Sort {
        input: Box<Relation>,
        keys: Vec<SortKey>,
        schema: Vec<Field>,
    },
    Limit {
        input: Box<Relation>,
        count: usize,
        schema: Vec<Field>,
    },
    Distinct {
        input: Box<Relation>,
        schema: Vec<Field>,
    },
}

pub struct NamedExpr {
    pub name: String,
    pub expr: Expr,
}

pub struct SortKey {
    pub expr: Expr,
    pub direction: SortDirection,
}

pub enum SortDirection { Asc, Desc }

pub enum JoinKind { Inner, Left }
```

`Relation` also provides helpers:
- `schema()` - output schema for the node.
- `inputs()` - child relations for recursive traversal.
- `visit_exprs()` - visit scalar expressions, including assertion predicates.
- `has_assertions()` - determine whether the plan needs validation preflights.

## 4. Example IR (v0 aggregate query)

The join and average in [`examples/v0.la`](../../examples/v0.la) produce a
plan with this structure (other outputs and numeric normalization are omitted):

```rust
let joined = Relation::Join {
    left: Box::new(Relation::Scan { /* CUSTOMER as c */ }),
    right: Box::new(Relation::Scan { /* SALES as s */ }),
    kind: JoinKind::Left,
    condition: Expr::Binary {
        op: BinaryOp::Eq,
        left: Box::new(Expr::Column { relation: "c".into(), name: "CUSTOMER_ID".into() }),
        right: Box::new(Expr::Column { relation: "s".into(), name: "CUSTOMER_ID".into() }),
    },
    schema: /* c.* + s.* */,
};

let query = Relation::Aggregate {
    input: Box::new(joined),
    keys: vec![NamedExpr {
        name: "CUSTOMER_ID".into(),
        expr: Expr::Column { relation: "c".into(), name: "CUSTOMER_ID".into() },
    }],
    aggregates: vec![NamedExpr {
        name: "AVG_AMOUNT".into(),
        expr: Expr::Call {
            function: "avg".into(),
            args: vec![Expr::Column { relation: "s".into(), name: "AMOUNT".into() }],
        },
    }],
    schema: /* agg.CUSTOMER_ID, agg.AVG_AMOUNT */,
};
```

## 5. Planning vs SQL shaping

- **IR/lowering/validation** decide relational meaning and type/shape correctness.
- **SQL shaping** (`src/sql.rs`) converts IR to a `SqlQuery` shape (SELECT/FROM/WHERE/GROUP BY/ORDER BY/LIMIT) and renders it.
- SQL shaping performs conservative clause merging and inserts subqueries where
  needed without changing relational planning semantics. Assertions are extracted
  into preflights before the consuming SELECT is shaped.
