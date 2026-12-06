#!/usr/bin/env python3
"""Create and populate a DuckDB database for the La v0 example.

Usage:
    python examples/setup_duckdb.py [output.duckdb]

This script uses the `duckdb` CLI so the database format matches the DuckDB
version installed in your environment (e.g. from the Nix flake).
"""

from __future__ import annotations

import shutil
import subprocess
import sys
from pathlib import Path


SETUP_SQL = """
CREATE TABLE CUSTOMER (
    CUSTOMER_ID INTEGER,
    NAME VARCHAR
);

CREATE TABLE SALES (
    SALE_ID INTEGER,
    CUSTOMER_ID INTEGER,
    AMOUNT DECIMAL
);

INSERT INTO CUSTOMER (CUSTOMER_ID, NAME) VALUES
    (1, 'Alice'),
    (2, 'Bob'),
    (3, 'Carol');

INSERT INTO SALES (SALE_ID, CUSTOMER_ID, AMOUNT) VALUES
    (1, 1, 10.00),
    (2, 1, 20.00),
    (3, 2, 5.00),
    (4, 3, 7.50),
    (5, 3, 12.50);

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
    (2, 'BankTransfer', NULL, NULL, NULL, NULL, 'wire-789');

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
    (2, struct_pack(tag := 'BankTransfer', card_last4 := NULL, card_billing_tag := NULL, card_billing_email_address := NULL, card_billing_phone_number := NULL, bank_transfer_reference := 'wire-789'));
"""


def main() -> int:
    # Default output path is examples/v0.duckdb next to this script.
    default_path = Path(__file__).with_name("v0.duckdb")
    db_path = Path(sys.argv[1]) if len(sys.argv) > 1 else default_path

    # Ensure the DuckDB CLI is available.
    if shutil.which("duckdb") is None:
        print(
            "error: `duckdb` CLI not found in PATH.\n"
            "Enter the dev shell with: nix develop",
            file=sys.stderr,
        )
        return 1

    # Remove existing file so the script creates a fresh database.
    if db_path.exists():
        db_path.unlink()

    # Create tables and insert sample data using the DuckDB CLI.
    result = subprocess.run(
        ["duckdb", str(db_path), "-c", SETUP_SQL],
        capture_output=True,
        text=True,
        check=False,
    )
    if result.returncode != 0:
        print("error: duckdb CLI failed", file=sys.stderr)
        if result.stdout:
            print(result.stdout, file=sys.stderr)
        if result.stderr:
            print(result.stderr, file=sys.stderr)
        return result.returncode

    # Print a small confirmation and sample rows.
    print(f"created {db_path}")
    for table in ("CUSTOMER", "SALES", "INVOICES", "INVOICES_NATIVE"):
        print(f"\n{table}:")
        show = subprocess.run(
            ["duckdb", str(db_path), "-c", f"SELECT * FROM {table} ORDER BY 1;"],
            capture_output=True,
            text=True,
            check=False,
        )
        if show.returncode == 0:
            print(show.stdout.rstrip())
        else:
            print(show.stderr.rstrip(), file=sys.stderr)
            return show.returncode

    return 0


if __name__ == "__main__":
    raise SystemExit(main())
