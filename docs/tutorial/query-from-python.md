# Query sales from Python

In this tutorial, write two La queries and call them from Python: list recent
sales, then look up one sale by ID. You will bind Python values separately from
the query source and read typed tuple rows through a cursor.

You need the `la` Python module and the existing SQLite sample database,
`examples/v0.sqlite`, containing the `SALES` table. If these are not ready, follow
[run the binding examples](../internal/binding-examples.md) first. Use that sample
file, not the separate DuckDB database from the other language tutorials.

## 1. Describe and filter the sales

Save this complete query as `recent-sales.la`:

```la
param minimum_id: Int

type Sale = {
    SALE_ID: Int,
    CUSTOMER_ID: Int,
    AMOUNT: Float
}

table<Sale>("SALES")
|> filter(.SALE_ID >= minimum_id)
|> order_by(.SALE_ID)
```

`type Sale` describes columns in an existing table; it does not create the
table. The sample SQLite database stores amounts as approximate REAL values,
so declare `AMOUNT` as `Float`, not `Decimal`.

`param minimum_id: Int` declares a value the application will provide. The
filter keeps sale IDs at or above that value, and the final step orders the
rows so we can check the result easily. We filter Int IDs rather than Float
amounts because SQLite's current adapter cannot preserve La's full Float
comparison semantics.

## 2. Write a single-sale query

Save another complete query as `sale-by-id.la`:

```la
param sale_id: Int

type Sale = {
    SALE_ID: Int,
    CUSTOMER_ID: Int,
    AMOUNT: Float
}

table<Sale>("SALES")
|> filter(.SALE_ID == sale_id)
|> limit(1)
```

Equality narrows the result to the requested ID. `limit(1)` returns at most one
row; it does not establish that the database enforces unique sale IDs. Repeat
the schema because each execution is independent: declarations from the first
query will not carry over.

## 3. Execute both queries from Python

Save this application as `sales.py`, beside the two query files:

```python
from pathlib import Path
import la

query = Path("recent-sales.la").read_text()
lookup_query = Path("sale-by-id.la").read_text()

def format_row(row):
    sale_id, customer_id, amount = row
    return f"{sale_id} | {customer_id} | {amount:.2f}"

with la.connect("examples/v0.sqlite", backend="sqlite") as connection:
    cursor = connection.cursor()
    cursor.execute(query, {"minimum_id": 9})

    print(" | ".join(column[0] for column in cursor.description))
    for row in cursor.fetchall():
        print(format_row(row))

    lookup_id = 10
    cursor.execute(lookup_query, {"sale_id": lookup_id})
    row = cursor.fetchone()
    print()
    print(f"Sale with ID {lookup_id}:", format_row(row) if row is not None else "not found")
```

The dictionary supplies named parameters. Python `9` and `10` bind as La Int
values; they are not inserted into the La source or generated SQL.

`description` provides column metadata. `fetchall()` returns the remaining rows
as tuples, while `fetchone()` returns one tuple or `None`. The connection context
closes the database when the block ends; unlike `sqlite3`, this is a resource
context, not a transaction context.

## 4. Check the result

Run the application from the directory containing `examples/` and the two query
files:

```sh
python sales.py
```

With the sample data, the output is:

```text
SALE_ID | CUSTOMER_ID | AMOUNT
9 | 2 | 31.00
10 | 1 | 3.50
11 | 5 | 12.00

Sale with ID 10: 10 | 1 | 3.50
```

The two-decimal formatting changes display only. Python still receives `int`
IDs and approximate `float` amounts.

Try changing `lookup_id` from `10` to `999`: no sale matches, so the last line
becomes `Sale with ID 999: not found`.

## Next steps

- [Query sales from JavaScript or TypeScript](query-from-node.md) using the same La files.
- [Bind application values safely](../how-to/bind-query-parameters.md).
- [Fetch results and handle errors](../how-to/handle-binding-results.md).
- [Python API reference](../reference/python.md).
