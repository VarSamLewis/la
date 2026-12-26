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

## Diagnose a failure

Change an expectation to `expect double(3) == 7`. The failure reports its source
line/column, original expectation, and `actual: 6 == 7`. The command exits 1.
The runner stops that test but continues with the next test.

An overflowing computation or exhausted evaluation limit is reported as ERROR,
not an ordinary failed expectation. Correct the computation or use a smaller
example. Tests share no local bindings with one another, and local bindings
cannot be redeclared or shadow functions.

## Stay within the supported subset

Use Int, Bool, and String functions, local bindings, conditionals, integer
addition/subtraction/multiplication, comparisons, and Boolean operators.
Expectations must return Bool. Recursive functions need a return annotation and
must stay within the evaluation limits.

Division, Float/Decimal operations, NULLs, ADTs, built-in calls, higher-order
functions, relation fixtures, and database access are not supported yet. Pass
concrete inputs instead of external `param` values. There is no backend fallback.
See [example-test semantics](../reference/syntax.md#example-tests) for exact limits.

`la parse double.la` checks types but does not execute expectations. Neither
`compile` nor `run` executes tests. A passing example test checks La-level logic
on those inputs; it does not verify the SQL backend or prove correctness for
other inputs. See [Testing direction](../explanation/testing.md).
