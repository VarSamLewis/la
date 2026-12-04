# La Surface Syntax (v0)

This document defines the initial La surface syntax. The compiler's internal Rust representation is sketched in `ir.md`.

## v0 goal

Compile a simple `.la` file with declared schemas into DuckDB-executable SQL.

La declares schemas. DuckDB can be used to validate/test the compiled query against real data.

## v0 example

### La source

```la
type Customer = {
    CUSTOMER_ID: Int,
    NAME: String
}

type Sale = {
    SALE_ID: Int,
    CUSTOMER_ID: Int,
    AMOUNT: Decimal
}

let customers = table<Customer>("CUSTOMER")
let sales = table<Sale>("SALES")

customers
|> left_join(sales, (c, s) -> c.CUSTOMER_ID == s.CUSTOMER_ID)
|> group_by(.CUSTOMER_ID)
|> aggregate {
    AVG_AMOUNT = avg(.AMOUNT)
}
```

### Expected SQL

```sql
SELECT
    c.CUSTOMER_ID,
    AVG(s.AMOUNT) AS AVG_AMOUNT
FROM CUSTOMER c
LEFT JOIN SALES s
    ON c.CUSTOMER_ID = s.CUSTOMER_ID
GROUP BY c.CUSTOMER_ID;
```

## v0 constructs

| Construct | Purpose | Example |
| --- | --- | --- |
| `type Name = { ... }` | Declare a row/schema type in La | `type Customer = { CUSTOMER_ID: Int, NAME: String }` |
| `let name = ...` | Bind a relation/value to a name | `let customers = table<Customer>("CUSTOMER")` |
| `table<T>("NAME")` | Reference a database table with a declared La schema | `table<Customer>("CUSTOMER")` |
| `left_join(right, (l, r) -> ...)` | Join two relations with explicit left/right bindings | `left_join(sales, (c, s) -> c.CUSTOMER_ID == s.CUSTOMER_ID)` |
| `group_by(.COLUMN)` | Group rows by a column | `group_by(.CUSTOMER_ID)` |
| `aggregate { NAME = expr }` | Compute named aggregates over groups | `aggregate { AVG_AMOUNT = avg(.AMOUNT) }` |
| `.COLUMN` | Reference a column on the current pipeline row | `.AMOUNT` |
| `alias.COLUMN` | Reference a qualified column, primarily in join predicates | `c.CUSTOMER_ID` |

## Notes

- **Schemas are declared in La**. The compiler uses these declarations for type checking and SQL generation.
- **DuckDB is the v0 validation target**. Compiled SQL should be executable by DuckDB against matching tables.
- **Deferred query execution**. Query pipelines compile to SQL and execute only at explicit run/materialization boundaries.
- **Ambiguity is currently leftmost-first in v0**. After joins, an unqualified column reference like `.CUSTOMER_ID` resolves to the first matching field in schema order. This keeps the v0 example ergonomic; a future version should make ambiguity explicit/configurable.
- **v0 is intentionally small**. ADTs, pattern matching, row polymorphism, modules/imports, general user-defined functions, and non-DuckDB backends are deferred.
