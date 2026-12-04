# Rust IR

This document sketches the compiler's internal Rust representation. The La surface syntax is defined in `syntax.md`.

## 1. Type system

```rust
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Type {
    Int,
    Float,
    Decimal,
    Bool,
    String,
    Date,
    Timestamp,
    Option(Box<Type>),
    List(Box<Type>),
    Record(Vec<Field>),
    Table(Box<Type>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Field {
    pub name: String,
    pub ty: Type,
}
```

## 2. Scalar expression IR

Represents computations performed on individual values.

```rust
#[derive(Debug, Clone)]
pub enum Expr {
    Column {
        relation: String,
        name: String,
    },
    Literal(Value),
    Binary {
        op: BinaryOp,
        left: Box<Expr>,
        right: Box<Expr>,
    },
    Call {
        function: String,
        args: Vec<Expr>,
    },
    Case {
        branches: Vec<(Expr, Expr)>,
        default: Box<Expr>,
    },
    Cast {
        expr: Box<Expr>,
        ty: Type,
    },
}

#[derive(Debug, Clone)]
pub enum BinaryOp {
    Eq,
    NotEq,
    GreaterThan,
    LessThan,
    Add,
    Subtract,
    Multiply,
    Divide,
    And,
    Or,
}

#[derive(Debug, Clone)]
pub enum Value {
    Int(i64),
    Float(f64),
    String(String),
    Bool(bool),
    Null,
}
```

## 3. Relational IR

Represents operations performed on tables.

```rust
#[derive(Debug, Clone)]
pub enum Relation {
    Scan {
        table: String,
        alias: String,
        schema: Vec<Field>,
    },
    Filter {
        input: Box<Relation>,
        predicate: Expr,
    },
    Project {
        input: Box<Relation>,
        columns: Vec<NamedExpr>,
    },
    Join {
        left: Box<Relation>,
        right: Box<Relation>,
        kind: JoinKind,
        condition: Expr,
    },
    Aggregate {
        input: Box<Relation>,
        keys: Vec<NamedExpr>,
        aggregates: Vec<NamedExpr>,
    },
    Limit {
        input: Box<Relation>,
        count: usize,
    },
}

#[derive(Debug, Clone)]
pub struct NamedExpr {
    pub name: String,
    pub expr: Expr,
}

#[derive(Debug, Clone)]
pub enum JoinKind {
    Inner,
    Left,
    Right,
    Full,
    Cross,
}
```

## 4. Example IR

Given the v0 La source in `syntax.md`, the compiler would construct the following IR:

```rust
let customers = Relation::Scan {
    table: "CUSTOMER".into(),
    alias: "c".into(),
    schema: vec![
        Field {
            name: "CUSTOMER_ID".into(),
            ty: Type::Int,
        },
        Field {
            name: "NAME".into(),
            ty: Type::String,
        },
    ],
};

let sales = Relation::Scan {
    table: "SALES".into(),
    alias: "s".into(),
    schema: vec![
        Field {
            name: "SALE_ID".into(),
            ty: Type::Int,
        },
        Field {
            name: "CUSTOMER_ID".into(),
            ty: Type::Int,
        },
        Field {
            name: "AMOUNT".into(),
            ty: Type::Decimal,
        },
    ],
};

let joined = Relation::Join {
    left: Box::new(customers),
    right: Box::new(sales),
    kind: JoinKind::Left,
    condition: Expr::Binary {
        op: BinaryOp::Eq,
        left: Box::new(Expr::Column {
            relation: "c".into(),
            name: "CUSTOMER_ID".into(),
        }),
        right: Box::new(Expr::Column {
            relation: "s".into(),
            name: "CUSTOMER_ID".into(),
        }),
    },
};

let query = Relation::Aggregate {
    input: Box::new(joined),
    keys: vec![NamedExpr {
        name: "CUSTOMER_ID".into(),
        expr: Expr::Column {
            relation: "c".into(),
            name: "CUSTOMER_ID".into(),
        },
    }],
    aggregates: vec![NamedExpr {
        name: "AVG_AMOUNT".into(),
        expr: Expr::Call {
            function: "avg".into(),
            args: vec![Expr::Column {
                relation: "s".into(),
                name: "AMOUNT".into(),
            }],
        },
    }],
};
```

Conceptually:

```text
Aggregate
├── keys
│   └── CUSTOMER_ID = c.CUSTOMER_ID
├── aggregates
│   └── AVG_AMOUNT = avg(s.AMOUNT)
└── LeftJoin
    ├── condition: c.CUSTOMER_ID == s.CUSTOMER_ID
    ├── Scan(CUSTOMER AS c)
    └── Scan(SALES AS s)
```

## 5. Typed IR

Rather than repeatedly inferring types, the compiler can attach types directly to each node.

```rust
pub struct TypedExpr {
    pub kind: Expr,
    pub ty: Type,
}

pub struct TypedRelation {
    pub kind: Relation,
    pub schema: Vec<Field>,
}
```

In a fully typed IR, child nodes would also use `TypedExpr` and `TypedRelation`. This allows the compiler to know the output schema at every stage, including nullability introduced by joins and aggregations.

## 6. Database backend interface

Rust traits provide a natural way to implement interchangeable compilation targets.

```rust
pub trait Backend {
    fn compile(&self, relation: &TypedRelation) -> Result<CompiledQuery, CompileError>;
}

pub struct CompiledQuery {
    pub sql: String,
    pub parameters: Vec<Value>,
    pub schema: Vec<Field>,
}
```

Example backends:

```rust
pub struct DuckDB;
pub struct SQLite;
pub struct PostgreSQL;

impl Backend for DuckDB {
    fn compile(&self, relation: &TypedRelation) -> Result<CompiledQuery, CompileError> {
        // Generate DuckDB-compatible SQL.
        todo!()
    }
}
```

## 7. IO / command IR

Because La supports loading, writing, and other effectful operations, a separate command IR can represent execution boundaries.

```rust
pub enum Command {
    Query(Relation),

    WriteParquet {
        input: Relation,
        path: String,
    },

    CreateTable {
        name: String,
        input: Relation,
    },

    LoadExtension {
        name: String,
    },

    Transaction {
        commands: Vec<Command>,
    },
}

pub struct Program {
    pub commands: Vec<Command>,
}
```
