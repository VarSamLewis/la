# Test a scalar function

Create `double.la` with a function and three expectations:

```la
fn double(n: Int) -> Int = n * 2

test "double multiplies by two" {
    expect double(3) == 6
    expect double(0) == 0
    expect double(-2) == -4
}
```

Run the file without a database:

```sh
la test double.la
```

The output includes:

```text
PASS double multiplies by two

1 passed; 0 failed; 0 errors
```

Now change the first expectation to `expect double(3) == 7` and run it again.
The test fails, identifies the expectation's source location, and reports
`actual: 6 == 7`. Restore the expected value to 6 to make it pass.

La evaluated the function directly on those concrete inputs; it did not generate
SQL or connect to DuckDB. Continue with [Write example tests](../how-to/write-example-tests.md)
for local bindings, directory discovery, and the initial supported subset.
