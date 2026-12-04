//! DuckDB execution helpers for v0.
//!
//! This module shells out to the `duckdb` CLI to execute generated SQL.
//! It keeps backend integration simple while the language/compiler is still
//! evolving.

use std::process::Command;

/// Execute a SQL query against a DuckDB database.
///
/// - `db_path`: path to a DuckDB database file, or `:memory:` for an in-memory DB.
/// - `sql`: SQL to execute.
///
/// Returns captured stdout on success.
pub fn run_duckdb(db_path: &str, sql: &str) -> Result<String, String> {
    // Invoke the DuckDB CLI with the database path and SQL command.
    let output = Command::new("duckdb")
        .arg(db_path)
        .arg("-c")
        .arg(sql)
        .output()
        .map_err(|err| format!("failed to execute duckdb CLI: {err}"))?;

    // If DuckDB exited with failure, return stderr/stdout for debugging.
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let stdout = String::from_utf8_lossy(&output.stdout);
        return Err(format!(
            "duckdb execution failed (status {}):\n{}\n{}",
            output.status, stdout, stderr
        ));
    }

    // Return stdout as the query result.
    String::from_utf8(output.stdout).map_err(|err| format!("duckdb output was not UTF-8: {err}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{lower::lower_file, parse_file, sql::emit_sql};
    use std::fs;

    #[test]
    fn runs_v0_query_on_duckdb() {
        // Create a temporary DuckDB database file for this test.
        let db_path = std::env::temp_dir().join(format!("la-test-{}.duckdb", std::process::id()));
        let db_path_str = db_path.to_string_lossy().to_string();
        let _ = fs::remove_file(&db_path);

        // Set up tables and sample data.
        let setup = r#"
CREATE TABLE CUSTOMER(CUSTOMER_ID INT, NAME VARCHAR);
CREATE TABLE SALES(SALE_ID INT, CUSTOMER_ID INT, AMOUNT DECIMAL);
INSERT INTO CUSTOMER VALUES (1,'A'),(2,'B');
INSERT INTO SALES VALUES (1,1,10.0),(2,1,20.0),(3,2,5.0);
"#;
        run_duckdb(&db_path_str, setup).expect("setup db");

        // Compile the v0 La example to SQL and execute it.
        let input = r#"type Customer = {
    CUSTOMER_ID: Int,
    NAME: String
}

type Sale = {
    SALE_ID: Int,
    CUSTOMER_ID: Int,
    AMOUNT: Decimal
}

let customers = table<Customer>("CUSTOMER")
let sales = table<Sale>("SALES")

customers
|> left_join(sales, (c, s) -> c.CUSTOMER_ID == s.CUSTOMER_ID)
|> group_by(.CUSTOMER_ID)
|> aggregate {
    AVG_AMOUNT = avg(.AMOUNT)
}
"#;
        let ast = parse_file(input).expect("parse");
        let plan = lower_file(&ast).expect("lower");
        let sql = emit_sql(&plan).expect("sql");
        let out = run_duckdb(&db_path_str, &sql).expect("run");

        // Check that the output contains the expected grouped averages.
        assert!(out.contains("AVG_AMOUNT"));
        assert!(out.contains("15"));
        assert!(out.contains("5"));

        // Clean up the temp database file.
        let _ = fs::remove_file(&db_path);
    }
}
