# From an empty file to `SELECT 1`

In this tutorial, we will write a tiny La query, run it against the bundled
DuckDB database, and see the result `1`.

From the repository root, create an empty `hello.la` file, then replace its
contents with:

```la
type Customer = {
    CUSTOMER_ID: Int,
    NAME: String
}

table<Customer>("CUSTOMER")
    |> select(1)
    |> limit(1)
```

The table declaration gives La the shape of `CUSTOMER`. Now run the query:

```bash
nix develop -c cargo run -- run hello.la examples/v0.duckdb
```

Near the end, the result should look like this:

```text
== Result ==
┌─────┐
│ key │
├─────┤
│ 1   │
└─────┘
```

You have taken a La source file all the way to an executed query. La also wrote
the generated SQL to `target/hello.sql`; it should contain:

```sql
SELECT
    1 AS key
FROM CUSTOMER t0
LIMIT 1;
```

Notice that the query uses the declared table as its source, selects the
constant `1`, and asks for only one row. For the available commands, see the
[CLI reference](../reference/cli.md).
