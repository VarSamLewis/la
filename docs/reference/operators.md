# Relational operators

La pipelines use `|>` to apply relational transformations in sequence. The
compiler checks column references against the current input schema and emits a
SQL query plan for DuckDB, with separate assertion preflights when requested.

## Canonical spellings and aliases

| Recommended form | Accepted aliases |
| --- | --- |
| `filter(predicate)` | `where`, `having` |
| `assert(predicate, "message")` | — |
| `select { name = expression }` | `project { name = expression }` |
| `inner_join(right, (l, r) -> predicate)` | `join` |
| `left_join(right, (l, r) -> predicate)` | — |
| `order_by(keys...)` | `sort` |

Aliases remain supported without warnings or deprecation. Documentation uses the
recommended spellings; `la fmt` canonicalizes pipeline aliases unless user-defined
functions could change their resolution. `having` is just a filter at its
pipeline position, not a special placement directive for SQL HAVING. To filter
aggregate results, put `filter` after `aggregate`.

`map(row -> { ... })` is retained as a distinct row-lambda projection form; it
does not need a separate relational meaning from `select`.

## Table sources and bindings

Use `table<Type>("TABLE_NAME")` to associate a declared record schema with a
database table. Bind a source or pipeline with `let`:

```la
let customers = table<Customer>("CUSTOMER")
let sales = table<Sale>("SALES")
```

Bindings are immutable and currently intended for relations. Top-level query
expressions produce output plans in source order.

## Column references

- `.COLUMN` refers to a column in the current pipeline scope.
- `alias.COLUMN` refers to a column qualified by a join/lambda binding.

If multiple inputs have a column with the same name, an unqualified reference
is ambiguous and rejected; qualify it explicitly.

## Filter

`filter(predicate)` and `where(predicate)` retain rows for which the predicate
is true. The predicate must be `Bool` or `Bool?`; false and NULL are discarded.

```la
table<Sale>("SALES")
|> filter(.AMOUNT > 0 and .STATUS != null)
```

`having(predicate)` is also accepted as an alias at the same pipeline position.
SQL three-valued logic applies to nullable values.

## Assertions

`assert(predicate, "message")` validates every row at that pipeline position.
Unlike `filter`, it preserves every row on success and raises a database error
on failure. The predicate must have type `Bool` or `Bool?`; only true passes,
so both false and NULL fail. The message must be a literal string.

```la
type Sale = { SALE_ID: Int, AMOUNT: Decimal }

let sales = table<Sale>("SALES")
|> assert(.AMOUNT >= 0, "Sale amount must be non-negative")

sales |> order_by(.SALE_ID) |> limit(10)
```

The check applies to all rows in the assertion's input, not just the ten rows
returned. Downstream filters, projections, aggregates, or empty results cannot
hide failures. A filter or limit **before** the assertion restricts its input.
Use a fully specified ordering when an upstream limit needs deterministic rows.

An empty input passes: a row predicate does not require any rows to exist. To
check a count or total, aggregate first, then assert on the resulting columns.
Aggregate calls directly inside an assertion predicate are rejected.

Assertions do not change the schema, refine types/nullability, install database
constraints, or validate schema declarations automatically. A `let` binding is
still deferred: checks run only when a query consuming it executes, and unused
bindings are not scanned. Reusing an asserted binding in another query rechecks
it against that query's snapshot; this is not cached validation.

For DuckDB, La emits separate SQL preflights before the consuming SELECT, in one
transaction. This prevents optimizer pruning in the consumer from bypassing a
check. Multiple assertions run in input-dependency order, stopping at the first
failure. Validation can scan the data separately from the result query. `parse`
and `compile` check assertions but do not scan data; `run` and REPL queries execute
them. Assertions are not part of backend-independent `test` blocks.

See [Validate query data](../how-to/validate-query-data.md) for usage and the SQL
translation.

## Projection

`select { OUTPUT = expression, ... }` and `project` produce a named projection:

```la
|> select {
    SALE_ID = .ID,
    TOTAL = .AMOUNT + .TAX
}
```

`map(row -> { ... })` is projection syntax with explicit row qualification:

```la
|> map(sale -> {
        SALE_ID = sale.ID,
        TOTAL = sale.AMOUNT + sale.TAX
    })
```

Projection output consists of the fields listed in its body; it does not
implicitly retain omitted columns. Outputs must be named: use
`select { value = 1 }`, not `select(1)`. Positional `select(...)` and `project(...)`
are rejected with a named-projection suggestion. The `project` alias still works
with a named body.

## Joins

`left_join` and `inner_join` (also `join` for inner join) take a right relation
and a two-parameter predicate lambda:

```la
table<Customer>("CUSTOMER")
|> left_join(table<Sale>("SALES"), (customer, sale) ->
    customer.CUSTOMER_ID == sale.CUSTOMER_ID)
```

Either input can be a filtered, projected/mapped, sorted, limited, distinct, or
aggregated relation. Each lambda name aliases the **output** of that input;
its internal aliases remain scoped inside its subquery. Ordered limits select
their input rows before joining, but the join itself clears output ordering.
To join a previous join as one input, first project unique output names if its
columns overlap. Duplicate output names (ignoring SQL identifier case) cannot
be exposed under a single input alias. The two lambda aliases must also differ
ignoring SQL identifier case.

The lambda names qualify fields from the left and right inputs. A left join's
output makes every right-side field nullable, even if its input schema declares
it non-nullable. Inner joins preserve input nullability. Join predicates accept
`Bool` or `Bool?`; only true matches. Predicate checking uses the original input
types, before left-join null extension.

## Grouping and aggregation

`group_by(key, ...)` specifies grouping keys. `aggregate { NAME = expression, ... }`
projects group keys and aggregate results:

```la
table<Sale>("SALES")
|> group_by(.CUSTOMER_ID)
|> aggregate {
    SALE_COUNT = count(),
    TOTAL = sum(.AMOUNT),
    AVERAGE = avg(.AMOUNT)
}
```

Supported aggregate calls are `count()` / `count(expr)`, `sum(expr)`,
`avg(expr)`, `min(expr)`, and `max(expr)`. Except for zero-argument `count()`,
each takes exactly one expression.
Numeric aggregates accept `Int`, `Decimal`, and `Float`, including nullable
arguments. `count` returns non-null `Int`; `sum`, `min`, and `max` retain the
input numeric family and return a nullable type. `avg` returns `Float?`.
Integer `sum` has a signed-128 checked accumulator and a checked signed-64
`Int?` result. Narrow integer and Float32 inputs are widened before aggregation;
`avg` converts its input to binary64 before calculating the average. Floating
aggregates are not promised to be bit-identical across engines/execution orders.
Aggregates ignore NULL inputs: `count(expr)` counts non-null values, while
`count()` counts rows. Other aggregates return NULL for empty/all-null input.
Use `coalesce(sum(.AMOUNT), 0)` to supply a non-null fallback.

## Ordering and limits

`order_by` and `sort` accept expressions, including `asc(expr)` and
`desc(expr)`:

```la
|> order_by(desc(.DATE), asc(.ID))
|> limit(20)
```

### Sort-key precedence

Sort keys are applied in the order they appear. In the example, `.DATE` is the
primary key (descending); `.ID` is the tie-breaker (ascending). Reversing the
arguments reverses their priority. A key not wrapped in `asc(...)` or
`desc(...)` uses ascending order. NULLs sort **last** in both ascending and
descending order, independently of database/session defaults.

La compiles relational transformations to SQL; it does not run each step procedurally.
Explicit assertions add the validation preflights described above.
The pipeline's relational meaning is preserved in the generated query. Thus
`order_by(...) |> limit(20)` means the query returns at most 20 rows from the
requested ordering. A limit without an ordering does not specify which rows are
chosen. The compiler or database may change the physical execution strategy
when that preserves the query's meaning.

Ordering survives `filter`/`where`/`having`, `assert`, `select`/`project`/`map`, and `limit`.
A projection can omit, rename, or transform the sort keys without changing the
established ordering: the compiler carries the original keys internally, without
adding output columns. A subsequent `order_by`/`sort` replaces the earlier order;
it is not a stable sort that uses the previous keys to break ties.

Joins, grouping/aggregation, and `distinct()` clear ordering. Sort again after
these operations if the output order matters. An earlier ordered limit still
selects its rows before a later operation clears or replaces the ordering.

Rows tied on **all** sort keys have unspecified relative order. An ordered limit
may choose any of the tied rows at its cutoff; add a unique tie-breaker such as
`order_by(desc(.score), .id)` for deterministic selection when `.id` is unique.
La does not infer uniqueness or add implicit tie-breakers.

`limit` takes a positive integer literal (zero is rejected). `distinct()` removes duplicate
output rows.

## Composition with functions

Named relational functions can be used as pipeline steps and are expanded into
the caller's plan. Functions with untyped row parameters infer structural field
requirements per call site. See [function parameter/result types](types.md#function-parameter-and-result-types)
for scalar and higher-order contracts.

## SQL behavior

The compiler targets DuckDB. It prioritizes correct query meaning over pretty
SQL; composed pipelines may generate nested subqueries. Execution is delegated
to DuckDB, but the adapter must preserve La's specified semantics or reject the
query with a reason. See [overview and scope](../explanation/overview.md).
