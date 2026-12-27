//! Node adapter. Each backend is created, used and dropped on its own thread.

use std::{
    sync::{Mutex, mpsc},
    thread,
};

use la::{backend::BackendKind, execution, parameters::Value};
use napi::{Env, Error, Result, Status, Task, bindgen_prelude::AsyncTask};
use napi_derive::napi;

type Reply<T> = mpsc::Sender<Result<T>>;

fn failure(kind: &str, message: impl std::fmt::Display) -> Error {
    Error::new(Status::GenericFailure, format!("[{kind}] {message}"))
}

fn disconnected() -> Error {
    failure("LA_OPERATIONAL", "connection worker stopped unexpectedly")
}

fn execution_error(error: execution::Error) -> Error {
    let kind = match error.kind {
        execution::ErrorKind::Programming => "LA_PROGRAMMING",
        execution::ErrorKind::Operational => "LA_OPERATIONAL",
        execution::ErrorKind::NotSupported => "LA_NOT_SUPPORTED",
    };
    failure(kind, error.message)
}

#[napi(object)]
pub struct NativeValue {
    pub kind: String,
    pub text: Option<String>,
    pub number: Option<f64>,
    pub boolean: Option<bool>,
}

#[napi(object)]
pub struct NativeBinding {
    pub name: String,
    pub value: NativeValue,
}

impl NativeBinding {
    fn into_value(self) -> Result<(String, Value)> {
        let invalid = || {
            failure(
                "LA_PROGRAMMING",
                format!(
                    "invalid or out-of-range parameter `{}` (value omitted)",
                    self.name
                ),
            )
        };
        let value = match self.value.kind.as_str() {
            "null" => Value::Null,
            "int" => Value::Int(
                self.value
                    .text
                    .ok_or_else(&invalid)?
                    .parse()
                    .map_err(|_| invalid())?,
            ),
            "float" => Value::Float(self.value.number.ok_or_else(&invalid)?),
            "bool" => Value::Bool(self.value.boolean.ok_or_else(&invalid)?),
            "string" => Value::String(self.value.text.ok_or_else(&invalid)?),
            "decimal" => Value::Decimal(self.value.text.ok_or_else(&invalid)?),
            _ => return Err(invalid()),
        };
        Ok((self.name, value))
    }
}

#[napi(object)]
pub struct NativeColumn {
    pub name: String,
    pub r#type: String,
    pub nullable: bool,
}

#[napi(object)]
pub struct NativeResult {
    pub columns: Vec<NativeColumn>,
    pub rows: Vec<Vec<NativeValue>>,
}

enum Command {
    Execute {
        source: String,
        values: Vec<(String, Value)>,
        reply: Reply<execution::QueryResult>,
    },
    Close(Reply<()>),
}

/// This handle is Send; the backend itself never crosses thread boundaries.
#[napi]
pub struct NativeConnection {
    sender: Mutex<Option<mpsc::Sender<Command>>>,
}

#[napi]
impl NativeConnection {
    #[napi]
    pub fn execute(
        &self,
        source: String,
        bindings: Vec<NativeBinding>,
    ) -> Result<AsyncTask<QueryTask>> {
        let guard = self.sender.lock().map_err(|_| disconnected())?;
        let sender = guard
            .as_ref()
            .ok_or_else(|| failure("LA_PROGRAMMING", "connection is closed"))?;
        let values = bindings
            .into_iter()
            .map(NativeBinding::into_value)
            .collect::<Result<Vec<_>>>()?;
        let (reply, receiver) = mpsc::channel();
        // Enqueue on the JS thread, not inside Task::compute: ordering is the
        // invocation order, independent of libuv's task scheduling.
        sender
            .send(Command::Execute {
                source,
                values,
                reply,
            })
            .map_err(|_| disconnected())?;
        Ok(AsyncTask::new(QueryTask { receiver }))
    }

    #[napi]
    pub fn close(&self) -> Result<AsyncTask<CloseTask>> {
        let (reply, receiver) = mpsc::channel();
        if let Some(sender) = self.sender.lock().map_err(|_| disconnected())?.take() {
            sender
                .send(Command::Close(reply))
                .map_err(|_| disconnected())?;
        } else {
            let _ = reply.send(Ok(()));
        }
        Ok(AsyncTask::new(CloseTask { receiver }))
    }
}

pub struct OpenTask {
    receiver: mpsc::Receiver<Result<()>>,
    connection: Option<NativeConnection>,
}

impl Task for OpenTask {
    type Output = NativeConnection;
    type JsValue = NativeConnection;

    fn compute(&mut self) -> Result<Self::Output> {
        self.receiver.recv().map_err(|_| disconnected())??;
        self.connection.take().ok_or_else(disconnected)
    }

    fn resolve(&mut self, _env: Env, output: Self::Output) -> Result<Self::JsValue> {
        Ok(output)
    }
}

pub struct QueryTask {
    receiver: mpsc::Receiver<Result<execution::QueryResult>>,
}

impl Task for QueryTask {
    type Output = execution::QueryResult;
    type JsValue = NativeResult;

    fn compute(&mut self) -> Result<Self::Output> {
        self.receiver.recv().map_err(|_| disconnected())?
    }

    fn resolve(&mut self, _env: Env, output: Self::Output) -> Result<Self::JsValue> {
        let columns = output
            .columns
            .into_iter()
            .map(|column| NativeColumn {
                name: column.name,
                r#type: column.ty.as_str().into(),
                nullable: column.ty.is_nullable(),
            })
            .collect();
        let rows = output
            .rows
            .into_iter()
            .map(|row| {
                row.into_iter()
                    .map(|value| {
                        let mut result = NativeValue {
                            kind: String::new(),
                            text: None,
                            number: None,
                            boolean: None,
                        };
                        result.kind = match value {
                            Value::Null => "null",
                            Value::Int(v) => {
                                result.text = Some(v.to_string());
                                "int"
                            }
                            Value::Float(v) => {
                                result.number = Some(v);
                                "float"
                            }
                            Value::Bool(v) => {
                                result.boolean = Some(v);
                                "bool"
                            }
                            Value::String(v) => {
                                result.text = Some(v);
                                "string"
                            }
                            Value::Decimal(v) => {
                                result.text = Some(v);
                                "decimal"
                            }
                        }
                        .into();
                        result
                    })
                    .collect()
            })
            .collect();
        Ok(NativeResult { columns, rows })
    }
}

pub struct CloseTask {
    receiver: mpsc::Receiver<Result<()>>,
}

impl Task for CloseTask {
    type Output = ();
    type JsValue = ();

    fn compute(&mut self) -> Result<()> {
        self.receiver.recv().map_err(|_| disconnected())?
    }

    fn resolve(&mut self, _env: Env, _output: ()) -> Result<()> {
        Ok(())
    }
}

#[napi]
pub fn connect_native(database: String, backend: String) -> Result<AsyncTask<OpenTask>> {
    let kind: BackendKind = backend
        .parse()
        .map_err(|error| failure("LA_NOT_SUPPORTED", error))?;
    let enabled = match kind {
        BackendKind::Sqlite => cfg!(feature = "sqlite-backend"),
        BackendKind::DuckDb => cfg!(any(feature = "duckdb-system", feature = "duckdb-bundled")),
    };
    if !enabled {
        return Err(failure(
            "LA_NOT_SUPPORTED",
            "requested backend is not enabled in this build",
        ));
    }
    let (sender, commands) = mpsc::channel();
    let (ready, receiver) = mpsc::channel();
    thread::Builder::new()
        .name("la-connection".into())
        .spawn(move || {
            let backend = match kind.open(&database, false) {
                Ok(backend) => backend,
                Err(error) => {
                    let _ = ready.send(Err(failure("LA_OPERATIONAL", error)));
                    return;
                }
            };
            if ready.send(Ok(())).is_err() {
                return;
            }
            while let Ok(command) = commands.recv() {
                match command {
                    Command::Execute {
                        source,
                        values,
                        reply,
                    } => {
                        let _ = reply.send(
                            execution::execute(backend.as_ref(), &source, values)
                                .map_err(execution_error),
                        );
                    }
                    Command::Close(reply) => {
                        drop(backend);
                        let _ = reply.send(Ok(()));
                        return;
                    }
                }
            }
            // Last handle was garbage-collected: release on the owning thread.
        })
        .map_err(|error| failure("LA_OPERATIONAL", error))?;
    Ok(AsyncTask::new(OpenTask {
        receiver,
        connection: Some(NativeConnection {
            sender: Mutex::new(Some(sender)),
        }),
    }))
}

#[napi]
pub fn available_backends() -> Vec<String> {
    let mut backends = Vec::new();
    if cfg!(feature = "sqlite-backend") {
        backends.push("sqlite".into());
    }
    if cfg!(any(feature = "duckdb-system", feature = "duckdb-bundled")) {
        backends.push("duckdb".into());
    }
    backends
}
