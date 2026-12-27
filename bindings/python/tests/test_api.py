"""Run with: python -m unittest discover -s bindings/python/tests -v."""

from decimal import Decimal
from pathlib import Path
import sqlite3
import tempfile
import threading
import unittest

import la


SCHEMA = "type Entry = { id: Int, amount: Float, active: Bool, note: String? }\n"
QUERY = SCHEMA + 'table<Entry>("entries") |> order_by(.id)'
FILTERED = 'param minimum: Int\n' + SCHEMA + 'table<Entry>("entries") |> filter(.id >= minimum) |> order_by(.id)'
ROWS = [(1, 2.5, True, "O'Brien\x00雪"), (2, 0.0, False, None), (3, -4.5, True, "NULL")]


class SQLiteTests(unittest.TestCase):
    backend = "sqlite"

    def setUp(self):
        if self.backend not in la.available_backends:
            self.skipTest(f"{self.backend} backend not built")
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.path = Path(self.temp.name) / "data.db"
        if self.backend == "sqlite":
            setup = sqlite3.connect(self.path)
        else:
            try:
                import duckdb
            except ImportError:
                self.skipTest("install duckdb to create DuckDB test fixtures")
            setup = duckdb.connect(str(self.path))
        try:
            setup.execute("CREATE TABLE entries (id BIGINT, amount DOUBLE, active BOOLEAN, note VARCHAR)")
            setup.executemany("INSERT INTO entries VALUES (?, ?, ?, ?)", ROWS)
            setup.commit()
        finally:
            setup.close()
        self.conn = la.connect(self.path, backend=self.backend)
        self.addCleanup(self.conn.close)

    def test_typed_rows_and_metadata(self):
        cur = self.conn.cursor()
        self.assertIsNone(cur.description)
        self.assertIs(cur.execute(QUERY), cur)
        self.assertEqual(cur.fetchall(), ROWS)
        self.assertEqual([c[0] for c in cur.description], ["id", "amount", "active", "note"])
        self.assertEqual([c[1] for c in cur.description], [int, float, bool, str])
        self.assertEqual([c[6] for c in cur.description], [False, False, False, True])
        self.assertTrue(all(len(c) == 7 for c in cur.description))
        self.assertEqual(cur.rowcount, -1)
        cur.execute(QUERY)
        row = cur.fetchone()
        self.assertIs(type(row), tuple)
        self.assertIs(type(row[0]), int)
        self.assertIs(type(row[2]), bool)

    def test_fetching_and_iteration(self):
        cur = self.conn.execute(QUERY)
        self.assertEqual(cur.fetchone(), ROWS[0])
        cur.arraysize = 2
        self.assertEqual(cur.fetchmany(), ROWS[1:])
        self.assertIsNone(cur.fetchone())
        self.assertEqual(cur.fetchmany(), [])
        self.assertEqual(cur.fetchall(), [])
        cur.execute(QUERY)
        self.assertEqual(cur.fetchmany(0), [])
        self.assertEqual(list(cur), ROWS)
        for size in [-1, 1.5, True, "2"]:
            with self.assertRaises(la.ProgrammingError):
                cur.fetchmany(size)
            with self.assertRaises(la.ProgrammingError):
                cur.arraysize = size

    def test_empty_results_have_metadata(self):
        cur = self.conn.execute(FILTERED, {"minimum": 10})
        self.assertEqual(cur.fetchall(), [])
        self.assertEqual(cur.description[0][0], "id")

    def test_parameters_are_typed_and_bound(self):
        self.assertEqual(self.conn.execute(FILTERED, {"minimum": 2}).fetchall(), ROWS[1:])
        needle_query = 'param needle: String\n' + SCHEMA + 'table<Entry>("entries") |> filter(.note == needle)'
        self.assertEqual(self.conn.execute(needle_query, {"needle": ROWS[0][3]}).fetchall(), ROWS[:1])
        self.assertEqual(self.conn.execute(needle_query, {"needle": "x'); DROP TABLE entries; --"}).fetchall(), [])
        self.assertEqual(len(self.conn.execute(QUERY).fetchall()), 3)
        for params in [{}, {"minimum": True}, {"minimum": 1.0}, {"minimum": None}, {"minimum": 2**70},
                       {"minimum": object()}, {"unknown": 1}, {1: 1}]:
            with self.subTest(params_type=[type(v).__name__ for v in params.values()]):
                with self.assertRaises(la.ProgrammingError):
                    self.conn.execute(FILTERED, params)
        projection = 'param value: Int\n' + SCHEMA + 'table<Entry>("entries") |> select { value = value } |> limit(1)'
        for value in [-(2**63), 2**63 - 1]:
            self.assertEqual(self.conn.execute(projection, {"value": value}).fetchone(), (value,))

    def test_native_scalar_parameter_types(self):
        for type_name, value in [("Bool", True), ("Float", 1.25), ("String", "NULL"), ("String?", None)]:
            source = f'param value: {type_name}\n' + SCHEMA + 'table<Entry>("entries") |> select { value = value } |> limit(1)'
            self.assertEqual(self.conn.execute(source, {"value": value}).fetchone(), (value,))

    def test_errors_and_reexecution_clear_results(self):
        cur = self.conn.execute(QUERY)
        for source in ["not valid La !", "type X = { id: Int }", QUERY + "\n" + QUERY,
                       'table<Entry>("entries")', SCHEMA + 'table<Entry>("missing")']:
            with self.assertRaises(la.ProgrammingError):
                cur.execute(source)
            self.assertIsNone(cur.description)
            with self.assertRaises(la.ProgrammingError):
                cur.fetchone()
        for source, params in [(123, None), (QUERY, [1])]:
            with self.assertRaises(la.ProgrammingError):
                cur.execute(source, params)
        self.assertEqual(cur.execute(QUERY).fetchall(), ROWS)

    def test_assertions_cannot_be_bypassed(self):
        source = 'param minimum: Int\n' + SCHEMA + 'table<Entry>("entries") |> assert(.id >= minimum, "minimum") |> filter(false)'
        with self.assertRaisesRegex(la.OperationalError, "assertion failed: minimum"):
            self.conn.execute(source, {"minimum": 2})
        self.assertEqual(self.conn.execute(source, {"minimum": 1}).fetchall(), [])
        self.assertEqual(self.conn.execute(QUERY).fetchall(), ROWS)

    def test_multiple_cursors_and_cleanup(self):
        first = self.conn.execute(QUERY)
        second = self.conn.execute(FILTERED, {"minimum": 3})
        self.assertEqual(first.fetchone(), ROWS[0])
        self.assertEqual(second.fetchall(), ROWS[2:])
        self.assertEqual(first.fetchall(), ROWS[1:])
        with self.conn.cursor() as cur:
            with self.assertRaises(la.ProgrammingError):
                cur.fetchone()
        cur.close()
        with self.assertRaises(la.ProgrammingError):
            cur.execute(QUERY)
        self.conn.close()
        self.conn.close()
        for operation in [self.conn.cursor, first.fetchone, lambda: self.conn.execute(QUERY)]:
            with self.assertRaises(la.ProgrammingError):
                operation()
        first.close()

    def test_context_closes_connection(self):
        with la.connect(self.path, backend=self.backend) as connection:
            self.assertEqual(connection.execute(QUERY).fetchall(), ROWS)
        with self.assertRaises(la.ProgrammingError):
            connection.cursor()

    def test_thread_affinity(self):
        cursor = self.conn.execute(QUERY)
        errors = []
        def use_from_other_thread():
            for operation in [self.conn.cursor, cursor.fetchone, self.conn.close, cursor.close]:
                try:
                    operation()
                except la.ProgrammingError:
                    errors.append(True)
        thread = threading.Thread(target=use_from_other_thread)
        thread.start()
        thread.join()
        self.assertEqual(errors, [True] * 4)
        self.assertEqual(cursor.fetchall(), ROWS)

    def test_transactions_are_explicitly_unsupported(self):
        for operation in [self.conn.commit, self.conn.rollback]:
            with self.assertRaises(la.NotSupportedError):
                operation()

    def test_backend_errors(self):
        with self.assertRaises(la.NotSupportedError):
            la.connect(backend="unknown")
        with self.assertRaises(la.OperationalError):
            la.connect(self.path / "missing" / "data.db", backend=self.backend)
        self.assertTrue(issubclass(la.ProgrammingError, la.DatabaseError))
        self.assertTrue(issubclass(la.DatabaseError, la.Error))

    def test_invalid_sqlite_storage_is_not_silently_coerced(self):
        if self.backend != "sqlite":
            self.skipTest("SQLite storage-class checks")
        with sqlite3.connect(self.path) as setup:
            setup.execute("UPDATE entries SET active = 7 WHERE id = 1")
        with self.assertRaises(la.OperationalError):
            self.conn.execute(QUERY)
        with sqlite3.connect(self.path) as setup:
            setup.execute("UPDATE entries SET active = 1, note = CAST(X'FF' AS TEXT) WHERE id = 1")
        with self.assertRaises(la.OperationalError):
            self.conn.execute(QUERY)


class DuckDBTests(SQLiteTests):
    backend = "duckdb"

    def test_exact_decimals(self):
        source = 'param value: Decimal\n' + SCHEMA + 'table<Entry>("entries") |> select { value = value } |> limit(1)'
        value = Decimal("1234567890123456.12")
        result = self.conn.execute(source, {"value": value})
        self.assertEqual(result.fetchone(), (value,))
        self.assertIs(result.description[0][1], Decimal)
        self.assertEqual(self.conn.execute(source, {"value": Decimal("1E+2")}).fetchone(), (Decimal("100"),))
        for invalid in [1.2, Decimal("NaN"), Decimal("Infinity")]:
            with self.assertRaises(la.ProgrammingError):
                self.conn.execute(source, {"value": invalid})
        wide = source.replace("param value: Decimal", "param value: Decimal(38,18)")
        value = Decimal("12345678901234567890.123456789012345678")
        self.assertEqual(self.conn.execute(wide, {"value": value}).fetchone(), (value,))
        whole = source.replace("param value: Decimal", "param value: Decimal(38,0)")
        value = Decimal("99999999999999999999999999999999999999")
        self.assertEqual(self.conn.execute(whole, {"value": value}).fetchone(), (value,))


if __name__ == "__main__":
    unittest.main()
