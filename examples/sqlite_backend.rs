// Run from the repository root (creates its own in-memory database):
//   cargo run --no-default-features --features sqlite-backend --example sqlite-backend

//! SQLite library workflow with application-owned in-memory schema setup.
use la::{
    backend::{Backend, sqlite::SqliteBackend},
    parameters::Bindings,
};

fn main() -> Result<(), String> {
    let backend = SqliteBackend::open(":memory:")?;
    backend.run(
        "CREATE TABLE people (id INTEGER, name TEXT);\n\
         INSERT INTO people VALUES (1, 'Ada'), (2, 'Bea');",
    )?;
    let checked = la::check::check_source(
        r#"
param minimum: Int
type Person = { id: Int, name: String }
table<Person>("people")
|> assert(.id > 0, "positive identifiers")
|> filter(.id >= minimum)
|> select { name = .name }
|> order_by(.name)
"#,
        |_| {},
    )?;
    let query = backend.compile_query(&checked.plans[0])?;
    let bindings = Bindings::parse(
        &checked.parameters,
        std::slice::from_ref(&query),
        &[("minimum".into(), "2".into())],
    )?;
    print!("{}", backend.run_query(&query, &bindings)?);
    Ok(())
}
