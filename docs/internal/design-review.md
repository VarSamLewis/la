# Language and documentation review

Synthesized feedback on La's language design, current limitations, and documentation.
This is a review backlog, not a specification or a commitment to implement every
suggestion. Specific inconsistencies reported in the review should be verified
against the implementation before making changes.

## 1. Semantic correctness — highest priority

- Propagate nullability consistently through joins, aggregates, expressions, and
  function signatures. Provide a way to handle missing values, such as `coalesce`.
- Define NULL comparison semantics clearly, especially the difference between
  `x == null` and ordinary comparisons.
- Specify numeric behavior: Float/Decimal literals, negative numbers, precision,
  promotion, division, and overflow. Reconcile the promise of exact `Decimal`
  values with catalog compatibility rules that accept floating-point types.
- Clarify operator precedence, particularly `not a == b`, and document supported
  unary operators.

## 2. Simplify and clarify the language

- Reduce redundant spellings: `filter`/`where`/`having`,
  `select`/`project`/`map`, `join`/`inner_join`, and `order_by`/`sort`.
  Where forms have genuinely different purposes, explain the distinction.
- Prefer named projections; otherwise document positional projection names such
  as the generated `key` in `select(1)`.
- Make casing rules consistent and intentional. Evaluate whether changing
  case-sensitive user names to case-insensitive names is actually desirable,
  rather than assuming database catalog behavior should dictate language rules.
- Document string quoting and escaping, indentation requirements, and formatting
  checks centrally. Consider an automatic formatter rather than rejecting
  otherwise valid programs for formatting.
- Explain join-alias scope, including qualified references after the join.
- Specify how ordering survives subsequent transformations.

Some reported quirks are reasonable design choices, not necessarily defects:
projections dropping omitted fields, unordered limits being nondeterministic,
guards not proving exhaustiveness, and rejecting chained comparisons. Explain
these clearly rather than changing them solely because they differ from another
language.

## 3. Keep scope deliberate

- Prioritize reliable query semantics and everyday query features over broad
  language expansion. Dates/timestamps, window functions, practical string
  operations, and parameterized queries deserve consideration before more
  advanced functional features.
- Distinguish current limitations—generics, collections, nominal types, and
  refinements—from deliberate boundaries such as no runtime function values.
- Treat row-dependent recursion and DDL generation as separate product decisions,
  not prerequisites for a useful query language.
- Preserve the strongest product identity: composable queries, trustworthy types,
  and excellent diagnostics, with execution delegated to the database.
- Treat backend portability as a semantic commitment covering NULLs, ordering,
  arithmetic, and errors, not merely SQL rendering.

## 4. Make the CLI and REPL predictable

- Standardize database arguments and document flags consistently, including
  `--native-adts` in the compile synopsis.
- Reconcile command summaries with detailed sections about positional database
  arguments, `--db`, and whether a database is required.
- Explain how an in-memory database gets initialized given the lack of DDL
  support; avoid suggesting La programs can initialize it unless supported.
- Clearly distinguish declaration-state rollback from database transactions in
  multi-query submissions. Earlier database effects may survive a later failure.
- Move REPL usage and troubleshooting into a dedicated guide; retain a concise
  command reference. Explain that the terminating semicolon is REPL framing,
  rather than ordinary source syntax.

## 5. Repair tutorials and examples

- Show complete commands for checking, compiling, and running; link installation
  instructions and distinguish installed-binary commands from Cargo commands.
- Use platform-neutral commands instead of `duckdb.exe`, or explicitly label
  platform-specific instructions.
- Add a customer without sales so the left-join example demonstrates missing
  matches, zero counts, and NULL sums.
- Explain generated column aliases and how to create compatible native ADT
  storage, not just how to require it.
- Use consistent example filenames, indentation, and field naming.
- Explain flattened ADT column naming and its relationship to native field names.
- Fix minor terminology, table formatting, and expected-output mismatches,
  including descriptions of queries as declarations and inaccurate row counts.

## 6. Consolidate the documentation

- Make `docs/reference/types.md` the canonical type specification; use
  `docs/explanation/type-system-and-nullability.md` for rationale and worked
  explanations rather than repeating the reference.
- Consolidate repeated statements about exhaustiveness, UDFs, and database
  constraints, while retaining short contextual warnings where useful.
- Replace vague phrases such as “where supported,” “where accepted by the
  lowering rules,” and “consult the compiler” with exact supported forms and
  limitations.
- Move planned features out of reference pages into the roadmap, leaving links
  where necessary.
- Document function parameter types, including `Function`, in the type reference.
- Add a short glossary for lowering, IR, catalog, logical versus physical
  schemas, and flattened/portable representations.
- Reduce repeated negative framing; explain the project's boundaries centrally
  and link back.
- Reconcile canonical indentation examples with the actual formatting rules.

## Suggested order

1. Semantic correctness.
2. Precise, implementation-verified reference documentation.
3. Complete and working tutorials.
4. Surface-language simplification.
5. New features.
