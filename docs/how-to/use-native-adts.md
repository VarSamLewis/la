# Use native DuckDB STRUCT columns for ADTs

Use this guide to create compatible storage, then run the same logical query
against native or flattened ADT data. You need the [La command](install-la.md)
and DuckDB CLI. La selects compatible native storage automatically;
`--native-adts` makes that layout mandatory rather than migrating stored data.

## Create both physical layouts

Start DuckDB with `duckdb adts.duckdb`. At its SQL prompt, run:

```sql
CREATE TABLE INVOICES_FLAT (
    ID INTEGER,
    PAYMENT_TAG VARCHAR,
    PAYMENT_CARD_LAST4 VARCHAR,
    PAYMENT_BANK_TRANSFER_REFERENCE VARCHAR
);
INSERT INTO INVOICES_FLAT VALUES
    (1, 'Card', '1234', NULL),
    (2, 'BankTransfer', NULL, 'wire-789');

CREATE TABLE INVOICES_NATIVE (
    ID INTEGER,
    PAYMENT STRUCT(
        tag VARCHAR,
        card_last4 VARCHAR,
        bank_transfer_reference VARCHAR
    )
);
INSERT INTO INVOICES_NATIVE VALUES
    (1, {'tag': 'Card', 'card_last4': '1234', 'bank_transfer_reference': NULL}),
    (2, {'tag': 'BankTransfer', 'card_last4': NULL, 'bank_transfer_reference': 'wire-789'});
```

Exit with `.quit` so La can open the file. The structures store identical logical
values: one active variant with required payloads present and inactive payloads
NULL. See [ADT value invariants](../reference/types.md#adt-value-invariants).

## Write the query

Save as `payments.la`:

```la
type Payment = Card { last4: String } | BankTransfer { reference: String }
type Invoice = { ID: Int, PAYMENT: Payment }

table<Invoice>("INVOICES_NATIVE")
|> select {
    ID = .ID,
    REFERENCE = match .PAYMENT {
        Card { last4 } -> last4,
        BankTransfer { reference } -> reference
    }
}
|> order_by(.ID)
```

Check, compile, and run:

```sh
la parse payments.la
la compile --native-adts --db adts.duckdb payments.la
la run --native-adts --db adts.duckdb payments.la
```

The result rows are `(1, "1234")` and `(2, "wire-789")`. To use flattened storage,
change only the table string to `"INVOICES_FLAT"` and omit `--native-adts`.
The same source types and match behavior apply to both layouts.

The flag is accepted by `compile`, `run`, and `repl`; `parse` remains
backend-independent. In a source checkout, replace `la` with `cargo run --`.

## How names map

| Logical role | Flattened column | Native field path |
| --- | --- | --- |
| `PAYMENT` discriminator | `PAYMENT_TAG` | `PAYMENT.tag` |
| `Card.last4` payload | `PAYMENT_CARD_LAST4` | `PAYMENT.card_last4` |
| `BankTransfer.reference` payload | `PAYMENT_BANK_TRANSFER_REFERENCE` | `PAYMENT.bank_transfer_reference` |

Flattened names append uppercase snake-case variant/payload names to the logical
column prefix. Nested ADTs extend that prefix and add their own `_TAG`: for
example, a `billing: Contact` payload in `Card` uses `PAYMENT_CARD_BILLING_TAG`.
In the corresponding native root STRUCT, that tag can be `PAYMENT.card_billing_tag`;
the prefix paths do not imply nested child STRUCT objects. Physical names are
collision-checked ignoring case.

Present tags select a declared variant. For an absent nullable `Payment?`, the
flattened tag and all payloads are NULL; a native NULL STRUCT also represents
absence. See [nullable ADT matching](../reference/types.md#matching-nullable-adts).

`--native-adts` is useful when a deployment requires the native layout and should
fail if it is unavailable. Without it, La uses compatible STRUCT storage when
present and otherwise keeps flattened columns. A larger nested example is
[`examples/payload_adt_native.la`](../../examples/payload_adt_native.la); repository
database setup is documented in the [development guide](../internal/development.md).
