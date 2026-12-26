"""Standard-library regression tests for example database setup."""

import contextlib
import io
import json
from pathlib import Path
import runpy
import shutil
import sqlite3
import subprocess
import sys
import tempfile
import unittest
from unittest import mock


SCRIPT = Path(__file__).resolve().parents[1] / "examples" / "setup_example_dbs.py"
SETUP = runpy.run_path(str(SCRIPT))


class ExampleDatabaseSetupTests(unittest.TestCase):
    @unittest.skipUnless(shutil.which("duckdb"), "requires the DuckDB CLI")
    def test_combined_cli_builds_both_engines_at_custom_paths(self):
        with tempfile.TemporaryDirectory() as directory:
            duckdb_path = Path(directory) / "sample.duckdb"
            sqlite_path = Path(directory) / "sample.sqlite"
            result = subprocess.run(
                [sys.executable, str(SCRIPT), str(duckdb_path), str(sqlite_path)],
                capture_output=True, text=True, check=False,
            )
            self.assertEqual(result.returncode, 0, result.stderr)
            result = subprocess.run(
                ["duckdb", "-json", str(duckdb_path), "-c",
                 "SELECT (SELECT count(*) FROM CUSTOMER) AS customers, "
                 "(SELECT count(*) FROM SALES) AS sales, "
                 "(SELECT count(*) FROM INVOICES_NATIVE) AS native_invoices;"],
                capture_output=True, text=True, check=False,
            )
            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertEqual(json.loads(result.stdout), [{"customers": 6, "sales": 11, "native_invoices": 6}])
            self.assertTrue(sqlite_path.read_bytes().startswith(b"SQLite format 3\0"))

    def test_sqlite_fixtures_are_recreated_with_real_amounts_and_flattened_adts(self):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "sample.sqlite"
            for _ in range(2):
                with contextlib.redirect_stdout(io.StringIO()):
                    SETUP["create_sqlite"](path)
                with contextlib.closing(sqlite3.connect(path)) as connection:
                    for table, count in [("CUSTOMER", 6), ("SALES", 11), ("INVOICES", 6)]:
                        self.assertEqual(connection.execute(f"SELECT count(*) FROM {table}").fetchone()[0], count)
                    self.assertEqual(connection.execute("SELECT NAME FROM CUSTOMER WHERE CUSTOMER_ID = 6").fetchone()[0], "No Sales")
                    self.assertEqual(connection.execute("SELECT DISTINCT typeof(AMOUNT) FROM SALES").fetchall(), [("real",)])
                    self.assertEqual(connection.execute("SELECT count(*) FROM sqlite_schema WHERE name = 'INVOICES_NATIVE'").fetchone()[0], 0)
                self.assertTrue(path.read_bytes().startswith(b"SQLite format 3\0"))

    def test_sqlite_only_cli_works_without_the_duckdb_cli(self):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "custom.sqlite"
            result = subprocess.run(
                [sys.executable, str(SCRIPT), "--sqlite-only", str(path)],
                capture_output=True, text=True, check=False,
            )
            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertIn(str(path), result.stdout)
            self.assertTrue(path.exists())

    def test_defaults_create_both_databases_beside_the_script(self):
        namespace = SETUP["main"].__globals__
        with mock.patch.object(sys, "argv", [str(SCRIPT)]), \
             mock.patch.object(SETUP["shutil"], "which", return_value="duckdb"), \
             mock.patch.dict(namespace, create_duckdb=mock.Mock(), create_sqlite=mock.Mock()):
            self.assertEqual(SETUP["main"](), 0)
            namespace["create_duckdb"].assert_called_once_with(SCRIPT.with_name("v0.duckdb"))
            namespace["create_sqlite"].assert_called_once_with(SCRIPT.with_name("v0.sqlite"))

    def test_conflicting_outputs_are_rejected_before_modification(self):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "existing.db"
            path.write_bytes(b"keep existing data")
            result = subprocess.run(
                [sys.executable, str(SCRIPT), str(path), str(path)],
                capture_output=True, text=True, check=False,
            )
            self.assertEqual(result.returncode, 2)
            self.assertEqual(path.read_bytes(), b"keep existing data")

    def test_failed_setup_preserves_existing_database_and_removes_temporary_files(self):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "existing.duckdb"
            path.write_bytes(b"keep existing data")
            failure = subprocess.CompletedProcess([], 1, stdout="", stderr="setup failure")
            with mock.patch.object(SETUP["subprocess"], "run", return_value=failure):
                with self.assertRaisesRegex(RuntimeError, "setup failure"):
                    SETUP["create_duckdb"](path)
            self.assertEqual(path.read_bytes(), b"keep existing data")
            self.assertEqual(list(Path(directory).iterdir()), [path])


if __name__ == "__main__":
    unittest.main()
