# Use native DuckDB `STRUCT` columns for ADTs

By default, La represents payload ADTs in the portable flattened form: one tag
column plus one nullable payload column per variant/payload path. DuckDB can
instead store the same logical type as a native `STRUCT`. Use `--native-adts`
to require that native representation when compiling or running.

## Flattened (default)

Given this schema:

```la
type Payment =
    Card { last4: String }
    | BankTransfer { reference: String }

type Invoice = {
    ID: Int,
    PAYMENT: Payment
}

table<Invoice>("INVOICES")
```

The default portable physical columns are:

```sql
PAYMENT_TAG       VARCHAR NOT NULL,
PAYMENT_CARD_LAST4   VARCHAR NULL,
PAYMENT_BANK_TRANSFER_REFERENCE VARCHAR NULL
```

For a present ADT the tag is non-null; payload columns for inactive variants
are null. A nullable `Payment?` may be missing, with its tag and every payload
column null. Native storage may also represent absence as a NULL `STRUCT`.
Use a `null -> ...` or wildcard match arm to handle absence; see
[nullable ADT matching](../reference/types.md#matching-nullable-adts).

## Native STRUCT (`--native-adts`)

With `--native-adts`, La rewrites compatible flattened plan references to
nested field paths under a native DuckDB `STRUCT` column. A compatible column
resembles:

```sql
PAYMENT STRUCT(
    tag VARCHAR,
    card_last4 VARCHAR,
    bank_transfer_reference VARCHAR
)
```

La selects the native representation automatically when the catalog already has
a compatible `STRUCT`; otherwise it keeps the portable flattened plan.
`--native-adts` makes the native layout mandatory and fails if that schema is
unavailable — it never silently migrates stored data.

## Usage

```sh
# Require native STRUCT columns when compiling
la compile --native-adts --db examples/v0.duckdb examples/payload_adt.la

# Require native STRUCT columns when running
la run --native-adts examples/payload_adt.la examples/v0.duckdb
```

`--native-adts` is only supported by `la compile` and `la run`; `la parse` is
backend-independent and rejects the flag.

## When to use it

- Use the default flattened form for portability and when you do not control
  the physical schema.
- Use `--native-adts` in CI or deployments where the database is expected to
  store ADTs as native `STRUCT` columns and you want the compiler to fail fast
  if that representation is unavailable.

For implementation details, see
[internal: lowering — native backend representations](../internal/lowering.md#native-backend-representations-explicit-opt-in).
A complete example is in
[`examples/payload_adt_native.la`](../../examples/payload_adt_native.la).
