# Filter rows with a reusable function

Define a function that accepts a row of any shape containing `AMOUNT`, then
apply it to a table:

```la
fn positive_amount(rows) =
    rows |> filter(.AMOUNT > 0)

type Sale = {
    SALE_ID: Int,
    AMOUNT: Decimal
}

table<Sale>("SALES") |> positive_amount
```

`positive_amount` keeps rows whose amount is greater than zero. Because its
input row is inferred, the same function can be applied to another table type
that also has an `AMOUNT` field. See [generic_rows.la](../../examples/generic_rows.la)
for a complete example with two shapes.
