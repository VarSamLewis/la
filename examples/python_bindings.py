#!/usr/bin/env python3
# Run these commands from the repository root:
#   python3 -m venv bindings/python/.venv
#   source bindings/python/.venv/bin/activate
#   python -m pip install ./bindings/python
#   python examples/python_bindings.py
#
# Requires Rust/Cargo and a C toolchain; only SQLite is built.
# Uses examples/v0.sqlite, created by examples/setup_example_dbs.py --sqlite-only.
# Does not create or populate tables. SQLite AMOUNT values are approximate Float.

from pathlib import Path

import la


QUERY = """
param minimum_id: Int
type Sale = { SALE_ID: Int, CUSTOMER_ID: Int, AMOUNT: Float }

table<Sale>("SALES")
|> filter(.SALE_ID >= minimum_id)
|> order_by(.SALE_ID)
"""

LOOKUP_QUERY = """
param sale_id: Int
type Sale = { SALE_ID: Int, CUSTOMER_ID: Int, AMOUNT: Float }

table<Sale>("SALES")
|> filter(.SALE_ID == sale_id)
|> limit(1)
"""


def format_row(row):
    sale_id, customer_id, amount = row
    # Format amounts for display only; the library still returns float.
    return f"{sale_id} | {customer_id} | {amount:.2f}"


def main():
    database = Path(__file__).resolve().with_name("v0.sqlite")
    if not database.is_file():
        raise FileNotFoundError(f"Expected the existing example database: {database}")

    with la.connect(database, backend="sqlite") as connection:
        cursor = connection.cursor()
        cursor.execute(QUERY, {"minimum_id": 9})

        print(" | ".join(column[0] for column in cursor.description))
        for row in cursor.fetchall():
            print(format_row(row))

        # Each execute is independent, so the lookup declares its schema again.
        lookup_id = 10
        cursor.execute(LOOKUP_QUERY, {"sale_id": lookup_id})
        row = cursor.fetchone()
        print()
        print(f"Sale with ID {lookup_id}:", format_row(row) if row is not None else "not found")


if __name__ == "__main__":
    main()

# Expected output:
# SALE_ID | CUSTOMER_ID | AMOUNT
# 9 | 2 | 31.00
# 10 | 1 | 3.50
# 11 | 5 | 12.00
#
# Sale with ID 10: 10 | 1 | 3.50
