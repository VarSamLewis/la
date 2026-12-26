# La roadmap

La's priority is reliable, composable queries with trustworthy types and useful
diagnostics, executed by the database. The [feature overview](overview.md) lists
what works today. This roadmap records direction, not a release schedule or a
commitment to implement every idea.

## Before language expansion

Stabilize the existing DuckDB-backed language first. The gate for expanding the
language is:

- Defined semantics and regression tests for current features, including NULLs,
  ordering, numeric widths, exactness, overflow, and errors.
- Actionable diagnostics for unsupported syntax, types, catalog layouts, and
  backend contracts.
- Runnable examples and tutorials whose commands and expected results agree
  with the implementation.

CLI/REPL consistency, documentation cleanup, and example verification belong to
this stabilization work. A passing test suite alone does not complete the gate.

## Native testing priorities

Example tests are the first native testing feature. They use a bounded La
evaluator, not DuckDB, and share scalar evaluation with the compiler. This does
not introduce a general-purpose production runtime. Data assertions use
the database execution boundary instead; property-based tests can wait.

| Order | Feature | Design focus | Current status |
| --- | --- | --- | --- |
| 1 | Example tests | Concrete function inputs and `expect` checks, evaluated without SQL or a database. | Implemented for Int, Bool, and String scalar functions. `la test <path>` runs all tests in one file or recursively discovers a directory; relational fixtures and other types remain deferred. |
| 2 | Data assertions | Constraints applied to relation bindings and enforced through SQL at an explicit validation boundary. | Implemented as `assert(predicate, "message")` with transactional preflights when a consuming query executes. No schema/type refinements or automatic scans. |
| 3 | Property-based tests | Generated inputs and reusable expectations, reproducible seeds, and shrinking to small failing examples. | Deferred. Example tests are implemented, but generators, shrinking, and property syntax are not. |

The test foundation provides bounded scalar evaluation, independent per-file
scopes, sorted directory discovery, source-located failures, and combined
reporting. It shares parsing and type checking with the query compiler, but does
not execute generated SQL. See [Testing direction](testing.md) for the semantics
and boundaries. Testing work supports the stabilization gate above; it does not
replace defining the language's semantics.

Bounded exhaustive checking and symbolic/SMT verification are not planned: they
are poor fits for the current direction. State-machine model checking is a
possible later feature only once CRUD operations are supported, not a requirement
for query-only La or a commitment to implement CRUD.

## Everyday query priorities

Alongside the testing direction above, the intended order for everyday query
features after the stabilization gate is:

| Order | Feature | Design focus | Current status |
| --- | --- | --- | --- |
| 1 | Parameterized queries | Typed externally supplied values and established database parameter binding; keep values separate from SQL text. | Implemented for built-in scalars and nullable variants, with CLI/REPL binding and value-free SQL manifests. Composite values and parameterized limits remain deferred. |
| 2 | Practical string operations | A small, specified set of operations with clear NULL, Unicode, and backend behavior. | Deferred. String literals and escapes are already supported. |
| 3 | Dates and timestamps | Explicit types and semantics, including a deliberate time-zone policy. | Not implemented; no syntax or time-zone policy is selected yet. |
| 4 | Window functions | Explicit partition, ordering, and frame semantics that compose with pipelines. | Not implemented; syntax remains to be designed. |

These are priorities rather than promised versions or delivery dates. Reliable
semantics take precedence over growing the functional-language surface.

## Deferred language and data features

These are current limitations or future proposals, not permanent exclusions.
Each requires a separate design before implementation.

| Feature | What exists today | Deferred work |
| --- | --- | --- |
| Explicit generics | Structural row requirements inferred per function call site | General type parameters and generic type constructors; no implementation commitment yet. |
| Collections | Relational tables and record-shaped query outputs | First-class lists/collections and their operations. |
| Nominal types | Transparent type aliases and named ADT definitions | A general nominal typing model, including distinct scalar domain types. |
| Refinements/domain predicates | Ordinary query predicates and static type checks | Predicates attached to types, with defined enforcement and error semantics. No separate constraint syntax is selected. |
| Row-dependent recursion | Constant-argument recursion evaluated at compile time | A separate recursive-query proposal; it must not imply a new La runtime. |
| CRUD writes | Read-only queries and computed results | Row creation/insertion, updates, and deletes as a separate product/design proposal. These are not current language capabilities. |
| DDL and migrations | Queries against existing tables; setup is external | Any schema/constraint generation or migration tooling needs its own decision. Query-only La does not require it. |
| Stored-data validation | Explicit relation `assert` checks, trusted scalar declarations, catalog metadata checks, and match-time ADT validation | Automatic input-data validation and type refinements remain deferred. No validation scans are added unless requested with `assert`. |
| State-machine model checking | No state-transition testing framework | Revisit only once CRUD operations are supported, to explore modeled transitions and invariants. Not part of the near-term query-testing work. |
| Additional database backends | DuckDB and SQLite adapters using the shared SQL dialect boundary, with positional CLI/REPL selection | SQLite supports metadata checks, bound parameters, transactional assertions, flattened ADT matching, and conservative query execution. Native composite expressions, numeric parity, auto-detection, and remote adapters remain unimplemented. See [SQLite backend development](../internal/sqlite-backend.md). |
| Runtime function values | Static higher-order calls, lambdas, closures, and specialization | **Out of scope for now**, rather than an ordinary implementation backlog item. |
| General-purpose runtime | Compilation to SQL, with database-owned execution | **Out of current scope.** No La VM, evaluator for row-dependent query logic, or replacement database engine is planned. |

## Portability policy

Portability covers observable NULL behavior, ordering, arithmetic, and errors,
not merely translating SQL syntax. If an adapter cannot preserve the required
contract, **reject the query and state the reason**, including the limitation and
an actionable remedy. Do not silently change exactness, overflow, or missing-value
behavior to fit an engine. No approximate or backend-specific relaxation mode is
approved by this roadmap.

This is a commitment to specified semantics, not a promise of bit-identical
floating-point aggregate results across execution orders or databases. See
[numeric behavior](../reference/types.md#numeric-behavior) for current guarantees.
