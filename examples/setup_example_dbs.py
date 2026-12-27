#!/usr/bin/env python3
# Run from the repository root:
#   python examples/setup_example_dbs.py
# Or prepare only SQLite:
#   python examples/setup_example_dbs.py --sqlite-only
# Replaces the disposable example databases; DuckDB setup requires its CLI.

"""Create disposable DuckDB and SQLite databases for the La examples.

Usage:
    python examples/setup_example_dbs.py [output.duckdb] [output.sqlite]
    python examples/setup_example_dbs.py --sqlite-only [output.sqlite]

Defaults: examples/v0.duckdb and examples/v0.sqlite, beside this script.
Existing output files are replaced only after successful database creation.
DuckDB uses the installed CLI (e.g. from the Nix flake); SQLite uses Python's
standard library. SQLite SALES.AMOUNT is approximate REAL, not exact Decimal.
"""

from __future__ import annotations

import argparse
from contextlib import closing
import shutil
import sqlite3
import subprocess
import sys
import tempfile
from pathlib import Path


PORTABLE_SETUP_SQL = """
CREATE TABLE CUSTOMER (
    CUSTOMER_ID INTEGER,
    NAME VARCHAR
);

CREATE TABLE SALES (
    SALE_ID INTEGER,
    CUSTOMER_ID INTEGER,
    AMOUNT {amount_type}
);

INSERT INTO CUSTOMER (CUSTOMER_ID, NAME) VALUES
    (1, 'Alice'),
    (2, 'Bob'),
    (3, 'Carol'),
    (4, 'Darius'),
    (5, 'Eve'),
    (6, 'No Sales');

INSERT INTO SALES (SALE_ID, CUSTOMER_ID, AMOUNT) VALUES
    (1, 1, 10.00),
    (2, 1, 20.00),
    (3, 2, 5.00),
    (4, 3, 7.50),
    (5, 3, 12.50),
    (6, 4, 42.00),
    (7, 4, 18.25),
    (8, 5, 99.99),
    (9, 2, 31.00),
    (10, 1, 3.50),
    (11, 5, 12.00);

-- Portable flattened representation of examples/payload_adt.la.
CREATE TABLE INVOICES (
    ID INTEGER,
    PAYMENT_TAG VARCHAR,
    PAYMENT_CARD_LAST4 VARCHAR,
    PAYMENT_CARD_BILLING_TAG VARCHAR,
    PAYMENT_CARD_BILLING_EMAIL_ADDRESS VARCHAR,
    PAYMENT_CARD_BILLING_PHONE_NUMBER VARCHAR,
    PAYMENT_BANK_TRANSFER_REFERENCE VARCHAR
);

INSERT INTO INVOICES VALUES
    (1, 'Card', '1234', 'Email', 'billing@example.com', NULL, NULL),
    (2, 'BankTransfer', NULL, NULL, NULL, NULL, 'wire-789'),
    (3, 'Card', '5555', 'Phone', NULL, '+1-555-0103', NULL),
    (4, 'BankTransfer', NULL, NULL, NULL, NULL, 'wire-456'),
    (5, 'Card', '9999', 'Email', 'eve@example.com', NULL, NULL),
    (6, 'Card', '0000', 'Phone', NULL, '+1-555-0106', NULL);
"""

DUCKDB_NATIVE_SQL = """
-- Explicit native DuckDB STRUCT variant. Run with `la run --native-adts`.
CREATE TABLE INVOICES_NATIVE (
    ID INTEGER,
    PAYMENT STRUCT(
        tag ENUM('Card', 'BankTransfer'),
        card_last4 VARCHAR,
        card_billing_tag ENUM('Email', 'Phone'),
        card_billing_email_address VARCHAR,
        card_billing_phone_number VARCHAR,
        bank_transfer_reference VARCHAR
    )
);

INSERT INTO INVOICES_NATIVE VALUES
    (1, struct_pack(tag := 'Card', card_last4 := '1234', card_billing_tag := 'Email', card_billing_email_address := 'billing@example.com', card_billing_phone_number := NULL, bank_transfer_reference := NULL)),
    (2, struct_pack(tag := 'BankTransfer', card_last4 := NULL, card_billing_tag := NULL, card_billing_email_address := NULL, card_billing_phone_number := NULL, bank_transfer_reference := 'wire-789')),
    (3, struct_pack(tag := 'Card', card_last4 := '5555', card_billing_tag := 'Phone', card_billing_email_address := NULL, card_billing_phone_number := '+1-555-0103', bank_transfer_reference := NULL)),
    (4, struct_pack(tag := 'BankTransfer', card_last4 := NULL, card_billing_tag := NULL, card_billing_email_address := NULL, card_billing_phone_number := NULL, bank_transfer_reference := 'wire-456')),
    (5, struct_pack(tag := 'Card', card_last4 := '9999', card_billing_tag := 'Email', card_billing_email_address := 'eve@example.com', card_billing_phone_number := NULL, bank_transfer_reference := NULL)),
    (6, struct_pack(tag := 'Card', card_last4 := '0000', card_billing_tag := 'Phone', card_billing_email_address := NULL, card_billing_phone_number := '+1-555-0106', bank_transfer_reference := NULL));
"""


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("outputs", nargs="*", type=Path)
    parser.add_argument("--sqlite-only", action="store_true", help="create SQLite only; no DuckDB CLI needed")
    args = parser.parse_args()
    max_outputs = 1 if args.sqlite_only else 2
    if len(args.outputs) > max_outputs:
        parser.error("expected [output.sqlite] with --sqlite-only, otherwise [output.duckdb] [output.sqlite]")
    examples = Path(__file__).resolve().parent
    duckdb_path = examples / "v0.duckdb"
    sqlite_path = examples / "v0.sqlite"
    if args.sqlite_only:
        if args.outputs:
            sqlite_path = args.outputs[0]
    else:
        if args.outputs:
            duckdb_path = args.outputs[0]
        if len(args.outputs) == 2:
            sqlite_path = args.outputs[1]
        if duckdb_path.resolve() == sqlite_path.resolve():
            parser.error("DuckDB and SQLite output paths must be different")

    if not args.sqlite_only and shutil.which("duckdb") is None:
        print(
            "error: `duckdb` CLI not found in PATH.\n"
            "Enter the dev shell with: nix develop\n"
            "Or create only SQLite with: python examples/setup_example_dbs.py --sqlite-only",
            file=sys.stderr,
        )
        return 1

    try:
        if not args.sqlite_only:
            create_duckdb(duckdb_path)
        create_sqlite(sqlite_path)
    except (OSError, sqlite3.Error, RuntimeError) as error:
        print(f"error: {error}", file=sys.stderr)
        return 1
    return 0


def create_duckdb(path: Path) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    # Build beside the destination so replacement is atomic and setup failure
    # does not delete an existing sample database.
    with tempfile.TemporaryDirectory(prefix="la-example-", dir=path.parent) as directory:
        temporary = Path(directory) / "sample.duckdb"
        sql = PORTABLE_SETUP_SQL.format(amount_type="DECIMAL") + DUCKDB_NATIVE_SQL
        result = subprocess.run(
            ["duckdb", str(temporary), "-c", sql],
            capture_output=True, text=True, check=False,
        )
        if result.returncode != 0:
            raise RuntimeError(f"DuckDB setup failed: {result.stderr or result.stdout}")
        temporary.replace(path)
    print(f"created {path} (CUSTOMER: 6, SALES: 11, INVOICES: 6, INVOICES_NATIVE: 6)")


def create_sqlite(path: Path) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix="la-example-", dir=path.parent) as directory:
        temporary = Path(directory) / "sample.sqlite"
        with closing(sqlite3.connect(temporary)) as connection:
            # Explicitly approximate: SQLite NUMERIC affinity is not Decimal.
            connection.executescript(PORTABLE_SETUP_SQL.format(amount_type="REAL"))
            connection.commit()
        temporary.replace(path)
    print(f"created {path} (CUSTOMER: 6, SALES: 11, INVOICES: 6; SALES.AMOUNT is REAL)")


if __name__ == "__main__":
    raise SystemExit(main())
