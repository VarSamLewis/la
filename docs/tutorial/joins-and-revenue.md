# Joins and per-customer revenue

In this tutorial we join the `CUSTOMER` and `SALES` tables, group sales by
customer, aggregate each customer's revenue, and sort the result by revenue.

You need:

- `tutorial.duckdb` containing the `CUSTOMER` and `SALES` tables. Create it by
  following [Prepare the tutorial database](prepare-sample-database.md).
- A text editor for creating `revenue.la`.

The tables look like this:

| CUSTOMER | |
| --- | --- |
| CUSTOMER_ID | NAME |
| 1 | Ada |
| 2 | Linus |

| SALES | | |
| --- | --- | --- |
| SALE_ID | CUSTOMER_ID | AMOUNT |
| 1 | 1 | 18.50 |
| 2 | 1 | 42.00 |
| 3 | 2 | 23.00 |

## 1. Declare the table shapes

Create `revenue.la` and describe the shape of each source table:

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
```

## 2. Join customers to their sales

Bind each table, then left-join customers to sales so customers without sales
are still included:

```la
let customers = table<Customer>("CUSTOMER")
let sales = table<Sale>("SALES")

customers
    |> left_join(sales, (customer, sale) ->
        customer.CUSTOMER_ID == sale.CUSTOMER_ID)
```

The join lambda names qualify fields from the left (`customer`) and right
(`sale`) inputs. Because this is a left join, a customer with no matching sales
produces one row whose sale columns are SQL `NULL`.

## 3. Group by customer and aggregate revenue

Group by the customer key, then aggregate the sale amounts per group:

```la
    |> group_by(customer.CUSTOMER_ID, customer.NAME)
    |> aggregate {
        SALE_COUNT = count(sale.SALE_ID),
        TOTAL_REVENUE = sum(sale.AMOUNT)
    }
```

`group_by` lists the grouping keys. `aggregate` projects the group keys and one
named aggregate per output column. `count(sale.SALE_ID)` counts non-null sale
rows, so a customer without sales gets a count of `0`; `sum(sale.AMOUNT)` is
`NULL` for them.

## 4. Order and limit

Sort by total revenue descending and return the top customers:

```la
    |> order_by(desc(.TOTAL_REVENUE))
    |> limit(10)
```

## 5. Complete file

Together those steps form `revenue.la`:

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
    |> order_by(desc(.TOTAL_REVENUE))
    |> limit(10)
```

## 6. Run it

```sh
la run revenue.la tutorial.duckdb
```

Or build and run from the repository root:

```sh
cargo run -- run revenue.la tutorial.duckdb
```

The generated SQL is printed, written to `target/revenue.sql`, and executed
against DuckDB. The result lists each customer with their sale count and total
revenue, highest revenue first:

```
-- query 1
CUSTOMER_ID | NAME  | SALE_COUNT | TOTAL_REVENUE
1           | Ada   | 2          | 60.50
2           | Linus | 1          | 23.00
```

`order_by(...) |> limit(10)` means the query returns at most 10 rows from the
requested ordering. A limit without an ordering does not specify which rows are
chosen.

For the syntax used here, see the
[language reference](../reference/syntax.md) and
[relational operators](../reference/operators.md). The same pipeline shape
appears in [`examples/v0.la`](../../examples/v0.la).
