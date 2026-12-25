# Joins and per-customer revenue

Join customers to their sales, aggregate revenue, and keep customers with no
sales. You need the [installed La command](../how-to/install-la.md), a text
editor, and `tutorial.duckdb` from [database preparation](prepare-sample-database.md).

## 1. Inspect the example data

| CUSTOMER_ID | NAME |
| --- | --- |
| 1 | Ada |
| 2 | Linus |
| 3 | Mina |

| SALE_ID | CUSTOMER_ID | AMOUNT |
| --- | --- | --- |
| 1 | 1 | 18.50 |
| 2 | 1 | 42.00 |
| 3 | 2 | 23.00 |

Mina has no sales. A left join will keep her and make the sale-side columns NULL.

## 2. Declare and join the sources

Create `revenue.la`:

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
|> left_join(sales, (customer, sale) ->
    customer.CUSTOMER_ID == sale.CUSTOMER_ID)
```

`customer` and `sale` qualify the two input schemas, including in later steps.
They are not persistent bindings outside this pipeline. Qualify shared names
such as `CUSTOMER_ID` to avoid ambiguity.

## 3. Group, aggregate, and order

Append these steps to the pipeline:

```la
|> group_by(customer.CUSTOMER_ID, customer.NAME)
|> aggregate {
    SALE_COUNT = count(sale.SALE_ID),
    TOTAL_REVENUE = sum(sale.AMOUNT)
}
|> order_by(desc(.TOTAL_REVENUE), .CUSTOMER_ID)
|> limit(10)
```

`count(sale.SALE_ID)` counts non-null sale IDs. For Mina that is zero, whereas
`count()` would count the left join's single null-extended row. The sum is NULL
because there are no non-null amounts. Use `coalesce(sum(sale.AMOUNT), 0)` when
your business meaning calls for zero instead.

The aggregate exposes the group keys and named aggregate outputs. Use their
unqualified output names after aggregation, rather than the old join aliases.
NULL revenue sorts last, even descending; the customer key breaks revenue ties.

## 4. Complete file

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
|> left_join(sales, (customer, sale) ->
    customer.CUSTOMER_ID == sale.CUSTOMER_ID)
|> group_by(customer.CUSTOMER_ID, customer.NAME)
|> aggregate {
    SALE_COUNT = count(sale.SALE_ID),
    TOTAL_REVENUE = sum(sale.AMOUNT)
}
|> order_by(desc(.TOTAL_REVENUE), .CUSTOMER_ID)
|> limit(10)
```

## 5. Check, compile, and run

```sh
la parse revenue.la
la fmt --check revenue.la
la compile --db tutorial.duckdb revenue.la
la run --db tutorial.duckdb revenue.la
```

From a source checkout, replace `la` with `cargo run --`; for example,
`cargo run -- run --db tutorial.duckdb revenue.la`.

The CLI prints progress and SQL, writes `target/revenue.sql`, and returns these
three result rows (table spacing here is illustrative):

```text
CUSTOMER_ID | NAME  | SALE_COUNT | TOTAL_REVENUE
1           | Ada   | 2          | 60.50
2           | Linus | 1          | 23.00
3           | Mina  | 0          | NULL
```

The limit selects the first rows in the requested ordering. Without ordering,
which rows a limit selects is unspecified. See [ordering rules](../reference/operators.md#sort-key-precedence).
The repository's [`examples/v0.la`](../../examples/v0.la) uses the same pipeline
shape with a different sample dataset.
