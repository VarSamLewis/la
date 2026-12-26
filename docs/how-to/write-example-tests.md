# Write example tests

Use native example tests to check scalar functions on concrete inputs without a
database. Put functions and named test blocks in the same `.la` file:

```la
fn double(n: Int) -> Int = n * 2

test "double handles positive and negative inputs" {
    let input = 3
    expect double(input) == 6
    expect double(-2) == -4
}

test "double handles zero" {
    expect double(0) == 0
}
```

Save this as `double.la`, then run:

```sh
la test double.la
```

Both tests run and the summary reports `2 passed; 0 failed; 0 errors`.
No tests found is an error. Tests do not need a final query expression.

## Discover tests in a directory

To run all example tests below the current directory:

```sh
la test .
```

You can also run all tests in a subtree:

```sh
la test examples
```

The runner recursively discovers `.la` files in sorted path order and skips
valid files without tests. Each file is checked and evaluated independently;
functions in another file are not implicitly available. Test names in the output
include their file paths, and one final summary covers the entire run. Failures
and file errors do not stop the remaining files. No tests found overall exits 1.

Hidden entries, `target`, `node_modules`, and symlinks are skipped during
discovery; `.gitignore` rules are not interpreted. Malformed `.la` files and read
errors are reported as errors rather than silently skipped. Test code itself
still has no filesystem or database access.

All tests in the requested file or directory run; there is no test-name filter.
Use a file path or a smaller directory to limit the run. `la test --help` explains
the accepted path and discovery behavior without reading source or opening a database.

## Diagnose a failure

Change an expectation to `expect double(3) == 7`. The failure reports its source
line/column, original expectation, and `actual: 6 == 7`. The command exits 1.
The runner stops that test but continues with the next test.

An overflowing computation or exhausted evaluation limit is reported as ERROR,
not an ordinary failed expectation. Correct the computation or use a smaller
example. Tests share no local bindings with one another, and local bindings
cannot be redeclared or shadow functions.

## Stay within the supported subset

The evaluator's supported subset is smaller than La's SQL-backed query language:

| Supported in test expressions | Not supported yet |
| --- | --- |
| Int, Bool, and String values and scalar function signatures | Decimal, Float, NULLs, nullable signatures, records, and ADTs |
| Integer `+`, `-`, `*`, comparisons, and Boolean operators | Division, built-in function calls, and pattern matching |
| Local `let` bindings, `if`, user-defined scalar calls, and bounded recursion | Higher-order functions, closures, relation fixtures, and relational operators |
| Concrete inputs supplied in the test | External `param` values, database/filesystem access, and property-based generation |

Expectations must return Bool. Recursive functions need a return annotation.
Each test has a shared budget of 10,000 expression evaluations and at most 64
nested function calls; these are resource limits, not proofs of termination.
Unsupported constructs are rejected even in untaken branches or transitively
called functions. There is no backend fallback. See
[example-test semantics](../reference/syntax.md#example-tests) for the exact contract.

`la parse double.la` checks types but does not execute expectations. Neither
`compile` nor `run` executes tests. A passing example test checks La-level logic
on those inputs; it does not verify the SQL backend or prove correctness for
other inputs. See [Testing direction](../explanation/testing.md).
