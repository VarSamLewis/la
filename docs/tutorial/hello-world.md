# From an empty file to `SELECT 1`

In this tutorial, we will write a tiny La query and see the SQL it describes:
a query that returns `1`.

For the tutorial, you need:

- The [installed La command](../how-to/install-la.md), available from your terminal.
- A text editor for creating `hello.la`.
- If you want to execute the query, a DuckDB database containing a `CUSTOMER`
  table with `CUSTOMER_ID` and `NAME` columns. You can create one by following
  [Prepare the tutorial database](prepare-sample-database.md).

Create `hello.la` and describe the shape of its source table:

```la
type Customer = {
    CUSTOMER_ID: Int,
    NAME: String
}
```

Now add a source, select the constant `1`, and limit the result to one row:

```la
table<Customer>("CUSTOMER")
|> select { value = 1 }
|> limit(1)
```

Together, those declarations form the complete `hello.la` file. The SQL it
describes is:

```sql
SELECT
    CAST('1' AS BIGINT) AS value
FROM CUSTOMER t0
LIMIT 1;
```

Notice how each pipeline step appears in the query: `table<Customer>` names the
source and its shape, `select { value = 1 }` names the output column, and `limit(1)`
keeps one row. For the syntax used here, see the
[language reference](../reference/syntax.md).

`value` is your chosen output name, not an automatically generated alias. The
compiler uses `t0` as an internal SQL table alias; it is not a La name to use in
later pipeline steps.

## Check, compile, and run

Save the type declaration and pipeline together in `hello.la`. With
`tutorial.duckdb` from the database-preparation tutorial, run:

```sh
la parse hello.la
la fmt --check hello.la
la compile --db tutorial.duckdb hello.la
la run --db tutorial.duckdb hello.la
```

`parse` needs no database; compilation checks the existing catalog, and `run`
executes the query. The query result is:

```text
value
1
```

The CLI also prints progress and generated SQL; compilation/execution writes
`target/hello.sql`. From a source checkout, replace `la` with `cargo run --`;
for example, `cargo run -- parse hello.la`.
