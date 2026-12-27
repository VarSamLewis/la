"""SQLite-style, query-only access to La. Each execute call is independent."""

from decimal import Decimal
from os import fspath
from threading import current_thread

from ._native import (
    DatabaseError,
    Error,
    NativeConnection,
    NotSupportedError,
    OperationalError,
    ProgrammingError,
    available_backends,
)

__all__ = [
    "connect", "Connection", "Cursor", "Error", "DatabaseError",
    "ProgrammingError", "OperationalError", "NotSupportedError",
    "available_backends",
]

paramstyle = "named"
threadsafety = 1
__version__ = "0.0.1"


def connect(database=":memory:", *, backend="sqlite"):
    """Open a database. The backend is explicit, never inferred from its suffix."""
    return Connection(database, backend=backend)


class Connection:
    def __init__(self, database=":memory:", *, backend="sqlite"):
        self._thread = current_thread()
        self._native = NativeConnection(fspath(database), backend)

    def _check_thread(self):
        if current_thread() is not self._thread:
            raise ProgrammingError("connections must be used in their creating thread")

    def _check(self):
        self._check_thread()
        if self._native is None:
            raise ProgrammingError("connection is closed")

    def cursor(self):
        self._check()
        return Cursor(self)

    def execute(self, query, parameters=None):
        return self.cursor().execute(query, parameters)

    def close(self):
        self._check_thread()
        if self._native is not None:
            self._native.close()
            self._native = None

    def commit(self):
        self._check()
        raise NotSupportedError("La is query-only; explicit transactions are not supported")

    rollback = commit

    def __enter__(self):
        self._check()
        return self

    def __exit__(self, exc_type, exc, traceback):
        # Resource context, not sqlite3's transaction context.
        self.close()


class Cursor:
    def __init__(self, connection):
        connection._check()
        self.connection = connection
        self._closed = False
        self._rows = None
        self._position = 0
        self._description = None
        self._arraysize = 1

    def _check(self):
        self.connection._check()
        if self._closed:
            raise ProgrammingError("cursor is closed")

    def _check_result(self):
        self._check()
        if self._rows is None:
            raise ProgrammingError("execute() must be called before fetching rows")

    @property
    def description(self):
        self._check()
        return self._description

    @property
    def rowcount(self):
        self._check()
        return -1  # SELECT row counts are unspecified, matching sqlite3.

    @property
    def arraysize(self):
        self._check()
        return self._arraysize

    @arraysize.setter
    def arraysize(self, size):
        self._check()
        self._validate_size(size)
        self._arraysize = size

    @staticmethod
    def _validate_size(size):
        if type(size) is not int or size < 0:
            raise ProgrammingError("fetch size must be a non-negative integer")

    def execute(self, query, parameters=None):
        self._check()
        self._rows = None
        self._description = None
        self._position = 0
        if not isinstance(query, str):
            raise ProgrammingError("query must be a La source string")
        if parameters is None:
            parameters = {}
        if not isinstance(parameters, dict):
            raise ProgrammingError("parameters must be a dictionary of named values")
        metadata, rows = self.connection._native.execute(query, parameters)
        types = {"Int": int, "Float": float, "Bool": bool, "String": str, "Decimal": Decimal}
        self._description = tuple(
            (name, types.get(type_name, str), None, None, None, None, nullable)
            for name, type_name, nullable in metadata
        )
        self._rows = rows
        return self

    def fetchone(self):
        self._check_result()
        if self._position == len(self._rows):
            return None
        row = self._rows[self._position]
        self._position += 1
        return row

    def fetchmany(self, size=None):
        self._check_result()
        size = self._arraysize if size is None else size
        self._validate_size(size)
        end = min(self._position + size, len(self._rows))
        rows = self._rows[self._position:end]
        self._position = end
        return rows

    def fetchall(self):
        self._check_result()
        rows = self._rows[self._position:]
        self._position = len(self._rows)
        return rows

    def close(self):
        self.connection._check_thread()
        self._closed = True
        self._rows = None
        self._description = None

    def __iter__(self):
        self._check()
        return self

    def __next__(self):
        row = self.fetchone()
        if row is None:
            raise StopIteration
        return row

    def __enter__(self):
        self._check()
        return self

    def __exit__(self, exc_type, exc, traceback):
        self.close()
