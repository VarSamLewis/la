# From an empty file to `SELECT 1`

In this tutorial, we will write a tiny La query and see the SQL it describes:
a query that returns `1`.

For the tutorial, you need:

- The La programming language as a downloaded `la` executable, available from
  your terminal.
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
