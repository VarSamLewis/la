//! Thin PyO3 adapter. Query semantics live in the language-neutral `la` crate.

use la::{backend::BackendKind, execution, parameters::Value};
use pyo3::{
    exceptions::PyException,
    prelude::*,
    types::{PyBool, PyDict, PyFloat, PyInt, PyString, PyTuple},
};

pyo3::create_exception!(_native, Error, PyException);
pyo3::create_exception!(_native, DatabaseError, Error);
pyo3::create_exception!(_native, ProgrammingError, DatabaseError);
pyo3::create_exception!(_native, OperationalError, DatabaseError);
pyo3::create_exception!(_native, NotSupportedError, DatabaseError);

type Metadata = Vec<(String, String, bool)>;
type Rows = Vec<Py<PyTuple>>;

#[pyclass(unsendable)]
struct NativeConnection {
    backend: Option<Box<dyn la::backend::Backend>>,
}

#[pymethods]
impl NativeConnection {
    #[new]
    fn new(database: &str, backend: &str) -> PyResult<Self> {
        let kind: BackendKind = backend.parse().map_err(NotSupportedError::new_err)?;
        match kind {
            BackendKind::Sqlite if !cfg!(feature = "sqlite-backend") => {
                return Err(NotSupportedError::new_err(
                    "SQLite support is not enabled in this build",
                ));
            }
            BackendKind::DuckDb
                if !cfg!(any(feature = "duckdb-system", feature = "duckdb-bundled")) =>
            {
                return Err(NotSupportedError::new_err(
                    "DuckDB support is not enabled in this build",
                ));
            }
            _ => {}
        }
        Ok(Self {
            backend: Some(
                kind.open(database, false)
                    .map_err(OperationalError::new_err)?,
            ),
        })
    }

    fn close(&mut self) {
        self.backend = None;
    }

    fn execute(
        &self,
        py: Python<'_>,
        source: &str,
        parameters: &Bound<'_, PyDict>,
    ) -> PyResult<(Metadata, Rows)> {
        let backend = self
            .backend
            .as_ref()
            .ok_or_else(|| ProgrammingError::new_err("connection is closed"))?;
        let decimal = py.import("decimal")?.getattr("Decimal")?;
        let mut values = Vec::new();
        for (key, value) in parameters.iter() {
            let name = key
                .extract::<String>()
                .map_err(|_| ProgrammingError::new_err("parameter names must be strings"))?;
            let invalid = || {
                ProgrammingError::new_err(format!(
                    "unsupported or out-of-range value for parameter `{name}` (value omitted)"
                ))
            };
            let value = if value.is_none() {
                Value::Null
            } else if value.is_instance_of::<PyBool>() {
                Value::Bool(value.extract()?)
            } else if value.is_instance_of::<PyInt>() {
                Value::Int(value.extract().map_err(|_| invalid())?)
            } else if value.is_instance_of::<PyFloat>() {
                Value::Float(value.extract()?)
            } else if value.is_instance_of::<PyString>() {
                Value::String(value.extract()?)
            } else if value.is_instance(&decimal)? {
                Value::Decimal(value.call_method1("__format__", ("f",))?.extract()?)
            } else {
                return Err(invalid());
            };
            values.push((name, value));
        }
        let result = execution::execute(backend.as_ref(), source, values).map_err(|error| {
            match error.kind {
                execution::ErrorKind::Programming => ProgrammingError::new_err(error.message),
                execution::ErrorKind::Operational => OperationalError::new_err(error.message),
                execution::ErrorKind::NotSupported => NotSupportedError::new_err(error.message),
            }
        })?;
        let metadata = result
            .columns
            .into_iter()
            .map(|column| {
                (
                    column.name,
                    column.ty.as_str().to_owned(),
                    column.ty.is_nullable(),
                )
            })
            .collect();
        let rows = result
            .rows
            .into_iter()
            .map(|row| {
                let values = row
                    .into_iter()
                    .map(|value| -> PyResult<Py<PyAny>> {
                        Ok(match value {
                            Value::Null => py.None(),
                            Value::Int(v) => v.into_pyobject(py)?.into_any().unbind(),
                            Value::Float(v) => v.into_pyobject(py)?.into_any().unbind(),
                            Value::Bool(v) => v.into_pyobject(py)?.to_owned().into_any().unbind(),
                            Value::String(v) => v.into_pyobject(py)?.into_any().unbind(),
                            Value::Decimal(v) => decimal.call1((v,))?.unbind(),
                        })
                    })
                    .collect::<PyResult<Vec<_>>>()?;
                Ok(PyTuple::new(py, values)?.unbind())
            })
            .collect::<PyResult<Vec<_>>>()?;
        Ok((metadata, rows))
    }
}

#[pymodule]
fn _native(module: &Bound<'_, PyModule>) -> PyResult<()> {
    module.add_class::<NativeConnection>()?;
    let py = module.py();
    module.add("Error", py.get_type::<Error>())?;
    module.add("DatabaseError", py.get_type::<DatabaseError>())?;
    module.add("ProgrammingError", py.get_type::<ProgrammingError>())?;
    module.add("OperationalError", py.get_type::<OperationalError>())?;
    module.add("NotSupportedError", py.get_type::<NotSupportedError>())?;
    let mut backends = Vec::new();
    if cfg!(feature = "sqlite-backend") {
        backends.push("sqlite");
    }
    if cfg!(any(feature = "duckdb-system", feature = "duckdb-bundled")) {
        backends.push("duckdb");
    }
    module.add("available_backends", PyTuple::new(py, backends)?)?;
    Ok(())
}
