# Bind application values safely

Use typed `param` declarations for values supplied by an application. Bind values
through the language binding instead of generating La source or interpolating SQL.
This guide assumes an open connection to the SQLite sample and uses the
single-sale query from the [Python](../tutorial/query-from-python.md) and
[Node](../tutorial/query-from-node.md) tutorials.

## Declare the parameter in a complete query

Save as `sale-by-id.la`:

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

The name in the parameter dictionary/object is `sale_id`, without a `$`, `:`,
or SQL placeholder prefix. The compiler chooses backend SQL placeholders.

## Bind Python values

With an open Python `connection`:

```python
from pathlib import Path

source = Path("sale-by-id.la").read_text()
cursor = connection.execute(source, {"sale_id": 10})
sale = cursor.fetchone()
```

Reuse the same source with different bindings; do not rewrite the source:

```python
for sale_id in (9, 10, 11):
    sale = connection.execute(source, {"sale_id": sale_id}).fetchone()
    print(sale)
```

Each call still compiles and executes independently. Reusing a source string
does not currently imply a prepared-query cache.

## Bind JavaScript or TypeScript values

With an open Node `connection`:

```javascript
import { readFile } from 'node:fs/promises';

const source = await readFile('sale-by-id.la', 'utf8');
const result = await connection.execute(source, { sale_id: 10n });
const sale = result.rows[0];
```

For independent repeated calls, keep the query source unchanged:

```javascript
for (const saleId of [9n, 10n, 11n]) {
  const { rows } = await connection.execute(source, { sale_id: saleId });
  console.log(rows[0]);
}
```

Use BigInt for La Int, including small values. A JavaScript `10` is a Float and
is not implicitly converted to Int. BigInt inputs are checked against the signed
64-bit range, not JavaScript's safe-Number range.

## Choose matching native value types

| La declaration | Python input | JavaScript/TypeScript input |
| --- | --- | --- |
| `Int` | `10` | `10n` |
| `Float` | `10.0` | `10.0` |
| `Bool` | `True` / `False` | `true` / `false` |
| `String` | `"Ada"` | `'Ada'` |
| Nullable scalar, such as `String?` | `None` | `null` |
| `Decimal` with a supporting backend | `decimal.Decimal("12.30")` | `decimal('12.30')` from `la-query` |

Python Bool is not accepted as an Int parameter even though Python makes `bool`
a subclass of `int`. A missing parameter is not the same as a supplied NULL:
required parameters must be present, and NULL is accepted only by nullable types.
Declared but unused parameters may be omitted. Unknown names are errors.

The Node `decimal()` marker distinguishes Decimal from an ordinary String input.
Exact Decimal queries require DuckDB support; the SQLite sample's REAL amounts
are Float and cannot be made exact by changing their La declaration. See the
[Python](../reference/python.md#values) and
[Node](../reference/javascript.md#results-and-exact-values) value references.

## Keep values out of source text

Do not construct a query with Python f-strings or JavaScript template substitution
for user values. Pass strings containing quotes, SQL-looking text, or Unicode
directly as bound String parameters; they remain data.

Parameters are scalar values, not table names, column names, La declarations, or
pipeline fragments. Choose query structure in trusted application code. Never
work around an unsupported structural parameter by inserting untrusted text.

Missing values, mismatched types, unknown names, and out-of-range Int/Decimal
values raise or reject with `ProgrammingError`. The bindings omit supplied values
from parameter-validation diagnostics; applications should avoid logging the
parameter objects themselves when they contain sensitive data.

For lookup misses, query failures, and cleanup, see
[fetch results and handle errors](handle-binding-results.md).
