# Write reusable functions

Use scalar functions to calculate output values and relational functions to
reuse pipeline transformations. Both expand into the caller's query at compile
time. The examples below use the shared
[tutorial database](../tutorial/prepare-sample-database.md).

## Calculate a value with a scalar function

Save as `classify-sales.la`:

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

The function's single expression becomes SQL `CASE`. Each branch returns a
`String`, matching the declared result type. All three tutorial amounts are
below 100, so each result has category `"low"`.

```sh
la parse classify-sales.la
la compile --db tutorial.duckdb classify-sales.la
la run --db tutorial.duckdb classify-sales.la
```

## Reuse a pipeline with a relational function

Save as `positive-sales.la`:

```la
fn positive_amount(rows) =
rows |> filter(.AMOUNT > 0)

type Sale = {
    SALE_ID: Int,
    AMOUNT: Decimal
}

table<Sale>("SALES") |> positive_amount
```

`rows` is an inferred relation input: each call site must provide an `AMOUNT`
field suitable for comparison with zero. Filtering retains the input schema,
so this function can work with different row shapes. All three tutorial sales
are positive and remain in the result.

```sh
la parse positive-sales.la
la compile --db tutorial.duckdb positive-sales.la
la run --db tutorial.duckdb positive-sales.la
```

For a fixed input/output schema, use an explicit `Table<Row>` contract; for
static higher-order arguments, use `Function`. The exact rules are in
[function parameter/result types](../reference/types.md#function-parameter-and-result-types)
and [function syntax](../reference/syntax.md#calls-and-functions).

These commands use the [installed La command](install-la.md). In a checkout,
replace `la` with `cargo run --`. Further complete examples are
[`scalar_functions.la`](../../examples/scalar_functions.la) and
[`generic_rows.la`](../../examples/generic_rows.la).
