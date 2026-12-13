# Write a scalar function

Define a pure scalar function and use it inside a query projection. Scalar
functions are expanded into SQL expressions at compile time — they are not
registered as database UDFs.

## Example

Categorize each sale by amount:

```la
fn classify(amount: Decimal) -> String =
    if amount >= 1000 then "high"
    else if amount >= 100 then "medium"
    else "low"

type Sale = {
    SALE_ID: Int,
    CUSTOMER_ID: Int,
    AMOUNT: Decimal
}

table<Sale>("SALES")
    |> select {
        SALE_ID = .SALE_ID,
        AMOUNT = .AMOUNT,
        CATEGORY = classify(.AMOUNT)
    }
```

`classify` has a single expression body (`if ... else if ... else`), which
lowers to a SQL `CASE` expression. Branch expressions must have compatible
result types — here all three branches are `String`.

## Rules

- A user-defined scalar function takes scalar parameters and returns a scalar
  result; its body is a single expression.
- Function calls are expanded at compile time. Recursion is allowed only when
  every argument is a compile-time constant; row-data-dependent recursion is
  rejected.
- Function values cannot be stored as runtime SQL data, and functions are not
  database UDFs — they cannot escape the query as a value.

## Complete runnable example

See [`examples/scalar_functions.la`](../../examples/scalar_functions.la) for a
complete file you can compile and run:

```sh
la run examples/scalar_functions.la examples/v0.duckdb
```

For relational (pipeline-level) functions, see
[Filter rows with a reusable function](filter-with-a-function.md). For the
underlying syntax, see
[language reference: calls and functions](../reference/syntax.md#calls-and-functions).
