#!/usr/bin/env python3
# Run these commands from the repository root:
#   python3 -m venv bindings/python/.venv
#   source bindings/python/.venv/bin/activate
#   python -m pip install 'maturin>=1.10,<2'
#   maturin develop --manifest-path bindings/python/Cargo.toml --features duckdb-system
#   python examples/python_bindings.py
#
# Requires Rust/Cargo, a C toolchain, and the DuckDB shared-library runtime
# (available in the repository's development shell).
# Queries the existing examples/v0.duckdb; does not create or populate tables.

from decimal import Decimal
from pathlib import Path

import la


QUERY = """
param minimum: Decimal
type Sale = { SALE_ID: Int, CUSTOMER_ID: Int, AMOUNT: Decimal }

table<Sale>("SALES")
|> filter(.AMOUNT >= minimum)
|> order_by(.SALE_ID)
"""


def main():
    database = Path(__file__).resolve().with_name("v0.duckdb")
    if not database.is_file():
        raise FileNotFoundError(f"Expected the existing example database: {database}")

    with la.connect(database, backend="duckdb") as connection:
        cursor = connection.cursor()
        cursor.execute(QUERY, {"minimum": Decimal("30.00")})

        print("Columns:", [column[0] for column in cursor.description])
        print("First row:", cursor.fetchone())
        print("Remaining rows:", cursor.fetchall())


if __name__ == "__main__":
    main()

# Expected output:
# Columns: ['SALE_ID', 'CUSTOMER_ID', 'AMOUNT']
# First row: (6, 4, Decimal('42.000'))
# Remaining rows: [(8, 5, Decimal('99.990')), (9, 2, Decimal('31.000'))]
