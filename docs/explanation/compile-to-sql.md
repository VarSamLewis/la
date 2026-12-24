# How La turns a query into SQL

La is a compiler for queries, not a database runtime. A source file declares
the shape it expects from tables and describes a relational pipeline. The
compiler checks those declarations and operations, lowers the pipeline to a
typed relational IR, and emits DuckDB SQL.

For example, the tutorial's query:

```la
table<Customer>("CUSTOMER")
    |> select { value = 1 }
    |> limit(1)
```

becomes SQL that selects a constant from `CUSTOMER` and limits the result to
one row. The declared `Customer` shape lets La check column references and
compare the expected table schema with DuckDB's catalog; it does not copy or
store the table's data.

La's pure scalar and relational functions are expanded into the caller's
expression or plan. This keeps the generated query relational and avoids
registering database UDFs. Function values therefore specialize at call sites;
they are not SQL values that can be stored in a result column. Likewise,
row-dependent recursion cannot be inlined into a finite scalar SQL expression.

After catalog checking and before SQL emission, a backend-contract pass checks
whether the target can preserve La's numeric semantics. It uses column type
metadata (including decimal precision/scale), not stored values. If a declared
range requires more precision than the target supports, compilation fails with
the expression, named query output, required range, target limit, and a remedy.
The compiler never silently changes exact Decimal arithmetic into Float.
See [backend semantic contracts](../internal/backend-contracts.md).

See [the IR notes](../internal/ir.md) for the plan representation and
[lowering notes](../internal/lowering.md) for implementation details.
