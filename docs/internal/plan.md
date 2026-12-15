# La — a functional query language

**La is a small, statically typed, functional programming language designed for querying, transforming and moving data.** Named after the Ocean Spirit from _Avatar: The Last Airbender_, it treats data as something that flows through composable transformations.

> **Implementation status:** this document describes the direction of La. See
> [status](status.md) for the v0.0.1 feature set.
> The backend mapping contract is in [lowering](lowering.md).

La aims to bring the desirable features of modern functional programming languages to relational computation, without inheriting the complexity of a general-purpose programming language.

## **Core principles**

- **Functional** — immutable values, pure functions, higher-order functions and composition.
- **Type-safe** — static typing, type inference, algebraic data types, pattern matching and explicit nullability.
- **Relational** — tables, records and relational transformations are first-class constructs.
- **Declarative** — describe what should happen to data, rather than how it should be executed.
- **Portable** — compile to multiple database engines through interchangeable backends.
- **Embeddable** — expose query functions to applications written in other programming languages.
- **Minimal** — a small language specification, delegating execution complexity to existing database engines.

## **Example syntax**

```
module Orders

type Status = Pending | Completed | Cancelled

type Order = {
    id: Int,
    customer_id: Int,
    amount: Decimal,
    status: Status
}

fn completed(order: Order) -> Bool =
    order.status == Completed

pub fn revenue(orders: Table<Order>) =
    orders
    |> filter(completed)
    |> group_by(.customer_id)
    |> aggregate {
        total = sum(.amount),
        count = count()
    }

let orders = read_parquet<Order>("orders.parquet")

orders
|> revenue
|> write_parquet("revenue.parquet")
```

## **Language features**

| Feature                    | Purpose                                              |
| -------------------------- | ---------------------------------------------------- |
| Algebraic data types       | Model domain-specific values                         |
| Pattern matching           | Safely destructure and transform data                |
| Type inference             | Reduce explicit type annotations                     |
| Row polymorphism           | Reusable transformations across schemas              |
| First-class functions      | Pass and compose query logic                         |
| Higher-order functions     | Abstract common transformations                      |
| Pipeline operators         | Express data flow naturally                          |
| Option and Result types    | Explicit absence and failure handling                |
| IO and effects             | Distinguish transformations from external operations |
| Modules and exports        | Organise and share query functions                   |
| Foreign functions          | Integrate externally implemented functionality       |
| Deferred query execution    | Build typed relational plans and compile to backend queries; execute only at explicit materialization or run boundaries |

## **Architecture**

La does not implement its own database engine, virtual machine or query optimiser. Instead, it compiles into queries and executable database commands.

Database engines provide execution, optimisation, storage, parallelism and IO. La provides the programming model.

Backend-specific capabilities would be tracked by the compiler, allowing portable functions to work across databases while still exposing specialised functionality.

## Type constraints and SQL enforcement roadmap

A type definition is more than a database constraint: it gives a domain value
its shape and meaning, and should be usable throughout La's type system. Domain
constraints (for example, a boxing round score is at most 10) should therefore
be expressed as ordinary La query logic, not as a second constraint language.
The intended direction is for a type constraint's predicate to use the same
expressions and semantics as a `select`/query expression, so functions,
conditionals, field access, and composition can be reused rather than inventing
SQL-specific syntax.

This does not require a La runtime. La can compile constraint predicates to SQL
and rely on database enforcement where the backend supports it (for example,
`CHECK` constraints in generated DDL). Query compilation against existing tables
must not imply that constraints have been installed or that historical rows
were validated. A future design should specify how these predicates attach to
domain types, how they are checked when creating or loading data, how violations
are reported, and how unsupported backend capabilities are handled. Keep this
distinct from the current query-only implementation until those semantics are
defined.

## REPL

`la repl` uses `rustyline` for line editing, arrow-key navigation, and in-memory
submission history. Enter without a terminating `;` accumulates input at a
continuation prompt. A final semicolon outside strings/comments submits the
buffer and is removed before parsing; trailing whitespace/comments are allowed.
Ctrl-C clears pending input and Ctrl-D exits, discarding incomplete input.

The session keeps one DuckDB connection and successful `type`, `fn`, and `let`
declarations. Submissions are parsed, checked, physically optimized, catalog
checked, compiled, and executed through the existing compiler/backend. Binding
plans are checked but stay deferred; only bare query expressions in the current
submission execute. Errors preserve previously accepted declarations, and
duplicate declarations are rejected rather than shadowed. Declaration state is
committed only after the complete submission succeeds; this is not a database
transaction and does not roll back database effects from an earlier query.

Completion, persistent on-disk history, inspection commands, and standalone
scalar evaluation remain future work. See the [CLI reference](../reference/cli.md#la-repl).

## **Primary use cases**

**Data engineering**

Writing standalone, type-safe data pipelines for ingestion, transformation, aggregation, validation and publication.

**Application development**

Providing an alternative to raw SQL and traditional ORMs. Applications import `.la` modules and invoke exported, typed query functions.

```
defmodule MyApp.Orders do
  use La.Module, source: "queries/orders.la"
end

MyApp.Orders.by_customer(42)
```

**Reusable query libraries**

Sharing functional data transformations across projects, databases and host programming languages.

## **Implementation**

| Component                   | Proposed technology                     |
| --------------------------- | --------------------------------------- |
| Compiler                    | Rust                                    |
| Initial database backend    | DuckDB                                  |
| Subsequent backends         | SQLite, PostgreSQL                      |
| Type system                 | Hindley–Milner-inspired                 |
| Intermediate representation | Typed relational algebra                |
| Compilation target          | Parameterised SQL and database commands |
| Source extension            | `.la`                                   |

These are proposed implementation choices rather than fixed requirements. The exact syntax, type semantics and backend interface remain to be designed.

## **Command-line interface**

```
la run pipeline.la
la check pipeline.la
la compile pipeline.la --target duckdb
la compile pipeline.la --target postgres
la explain pipeline.la
la repl
```

## **Non-goals**

La is not intended to be a general-purpose programming language, a new database engine, an ORM or a distributed execution framework. It does not require LLVM, native code generation or its own general-purpose runtime.

Functional constructs exist to make relational computation safer, more expressive and more composable.

## **Vision**

SQL provides a powerful model of relational computation but lacks many of the abstractions expected of modern functional languages. La aims to address that gap while retaining the performance, portability and maturity of existing database engines.

**La is to SQL what a modern functional programming language is to assembly: a richer, safer abstraction over an established execution model.**

_La — let data flow._
