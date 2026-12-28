# Python API

The `la` Python module provides a SQLite-style, query-only interface to La.
It compiles La through the same Rust compiler and backend checks as the CLI.
It is not a complete Python DB-API implementation and does not accept raw SQL.

Start with [query sales from Python](../tutorial/query-from-python.md) for a
step-by-step lesson. For task-focused recipes, see
[bind application values](../how-to/bind-query-parameters.md) and
[fetch results and handle errors](../how-to/handle-binding-results.md).

## Example

Query the existing `SALES` table in the SQLite sample database, then fetch one
sale by ID. The runnable version is
[`examples/python_bindings.py`](../../examples/python_bindings.py). See
[run the binding examples](../internal/binding-examples.md) for local installation
and sample-database preparation.

```python
import la

query = '''
param minimum_id: Int
type Sale = { SALE_ID: Int, CUSTOMER_ID: Int, AMOUNT: Float }

table<Sale>("SALES")
|> filter(.SALE_ID >= minimum_id)
|> order_by(.SALE_ID)
'''

lookup_query = '''
param sale_id: Int
type Sale = { SALE_ID: Int, CUSTOMER_ID: Int, AMOUNT: Float }

table<Sale>("SALES")
|> filter(.SALE_ID == sale_id)
|> limit(1)
'''

def format_row(row):
    sale_id, customer_id, amount = row
    return f"{sale_id} | {customer_id} | {amount:.2f}"

with la.connect("examples/v0.sqlite", backend="sqlite") as connection:
    cursor = connection.cursor()
    cursor.execute(query, {"minimum_id": 9})
    print(" | ".join(column[0] for column in cursor.description))
    for row in cursor.fetchall():
        print(format_row(row))

    cursor.execute(lookup_query, {"sale_id": 10})
    row = cursor.fetchone()
    print()
    print("Sale with ID 10:", format_row(row) if row is not None else "not found")
```

Output with the sample data, identical to the JavaScript/TypeScript examples:

```text
SALE_ID | CUSTOMER_ID | AMOUNT
9 | 2 | 31.00
10 | 1 | 3.50
11 | 5 | 12.00

Sale with ID 10: 10 | 1 | 3.50
```

The lookup binds `sale_id` separately from the La source; it does not interpolate
the ID. `fetchone()` returns `None` if there is no matching row. Each execution
is independent, so each query includes its own schema declaration.

The sample SQLite amounts are approximate REAL values, declared as La `Float`.
Formatting them to two decimal places is only presentation, not exact Decimal
conversion. Filtering uses Int sale IDs because the SQLite adapter currently
rejects Float comparisons whose full La semantics it cannot preserve.

Database creation and loading remain external to La. A La schema describes an
existing table; it does not create one.

## Connections

`la.connect(database=":memory:", *, backend="sqlite")` returns a `Connection`.
The database accepts a string or a string-valued path-like object. Backend
selection is explicit, never inferred from the filename. The default is SQLite,
unlike the CLI's DuckDB default. `la.available_backends` lists the backends
included in the installed extension. Requesting an unavailable or unknown backend
raises `NotSupportedError`.

An in-memory connection starts empty. There is currently no API for wrapping an
existing Python `sqlite3` or DuckDB connection or sharing its in-memory database.

| Method | Behavior |
| --- | --- |
| `cursor()` | Create an independent cursor. |
| `execute(query, parameters=None)` | Create a cursor, execute the query, and return it. |
| `close()` | Release the database connection; repeated calls are harmless. |
| `commit()`, `rollback()` | Raise `NotSupportedError`; explicit transactions are not exposed. |

A connection context manager **closes the connection on exit**, including on
exceptions. Unlike `sqlite3`, it is a resource context, not a transaction context.
Closing the connection invalidates all its cursors, including buffered results.

## Cursors

`execute(query, parameters=None)` accepts La source with declarations and exactly
one result-producing expression. It returns the same cursor. Each call is
independent: declarations and parameter values do not persist between calls.
No terminal REPL submission terminator is required.

Parameters must be a dictionary keyed by declared La parameter names, without
SQL placeholder prefixes. Required parameters must be present; unknown names
and incompatible values fail before execution. Declared but unused parameters
may be omitted. Values are bound separately from generated SQL, never interpolated.

| Member | Behavior |
| --- | --- |
| `fetchone()` | Return the next tuple, or `None` when exhausted. |
| `fetchmany(size=None)` | Return a list of up to `size` tuples; default is `arraysize`. |
| `fetchall()` | Return all remaining tuples as a list. |
| Iteration | Yield remaining tuple rows. |
| `arraysize` | Non-negative integer, initially `1`; a fetch size of zero returns `[]`. |
| `rowcount` | Always `-1`, matching SQLite's SELECT convention. |
| `description` | Column description tuples, or `None` before successful execution. |
| `close()` | Discard results and close this cursor; repeated calls are harmless. |

Each description entry has seven fields:
`(name, type_code, display_size, internal_size, precision, scale, null_ok)`.
`type_code` is the corresponding Python type below, and `null_ok` is the La
schema's nullability. The four size/precision fields are currently `None`.
Metadata is available even for empty results.

Fetching before execution or after closing a cursor/connection raises
`ProgrammingError`. A new execution discards the previous results, even if the
new query fails. Cursor context managers close the cursor on exit.

## Values

| La type | Python value |
| --- | --- |
| `Int` | `int`, checked against the signed 64-bit range |
| `Float` | `float` |
| `Bool` | `bool`, not implicitly interchangeable with `int` |
| `String` | `str` |
| `Decimal` | `decimal.Decimal`, transported exactly rather than through float |
| Nullable value | `None` |
| Enum result | `str` containing the enum constructor name |

Input values must match the declared La type; integers are not implicitly
converted to Float or Decimal. Decimal support remains backend-dependent:
SQLite rejects exact Decimal queries/bindings. DuckDB uses La's checked decimal
precision and scale. See [types and schemas](types.md).

ADT result values and arbitrary nested/temporal/blob values are not supported;
project supported scalar fields instead. Invalid stored scalar representations,
such as SQLite Boolean values other than zero or one, cause execution errors
instead of silent coercion.

## Errors and execution guarantees

All library exceptions inherit from `la.Error`. `DatabaseError` is its database
exception subclass, with:

- `ProgrammingError`: invalid La, schema/catalog/contract failures, incorrect
  parameters, lifecycle errors, or use from the wrong thread.
- `OperationalError`: database opening or execution failures, including failed
  data assertions.
- `NotSupportedError`: unavailable backends or unsupported API/result features.

Compiler diagnostic text is retained. Parameter values are omitted from binding
errors and parameterized execution diagnostics.

Assertion preflights and the result query execute in one backend-managed
transaction/snapshot. A failed assertion exposes no result rows and leaves the
connection usable. See [data assertions](../how-to/validate-query-data.md).

Connections and their cursors must be used and closed in their creating thread.
The API is synchronous, currently holds the Python GIL during queries, and fully
buffers results during `execute()`. Fetch methods consume the buffer; they are
not database streaming operations. Use separate connections for independent
threads. `threadsafety = 1` and `paramstyle = "named"` describe these conventions;
they do not imply full DB-API compliance.

There is no DDL/DML, `executemany`, async execution, caller-managed transaction,
persistent declaration session, or configurable row factory in this first version.

For local builds, test commands, and optional DuckDB packaging, see
[Python binding development](../internal/python-bindings.md).
