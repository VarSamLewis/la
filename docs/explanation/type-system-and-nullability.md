# Why query types include missing values

The [type reference](../reference/types.md) is the canonical specification for
types, compatibility, nullability, numeric behavior, function signatures, and ADT
invariants. This page explains the reasoning with worked examples rather than
maintaining a second specification.

## A schema is an input contract

La compiles queries against existing tables. A declaration tells the compiler
which fields and types it may assume. Catalog checks can detect an incompatible
physical type before execution, but a declaration is not a claim that La has
inspected every stored value.

That distinction lets La check queries without scanning the database. General
stored-data validation remains separate from type declarations. Explicit relation
[assertions](../reference/operators.md#assertions) request data checks, not hidden
work performed for each query.

## A left join introduces absence

Suppose every stored sale has an ID. A customer without sales still survives a
left join, but there is no sale ID to return:

```la
type Customer = { id: Int }
type Sale = { id: Int, customer_id: Int, amount: Decimal }

table<Customer>("CUSTOMER")
|> left_join(table<Sale>("SALES"), (customer, sale) -> customer.id == sale.customer_id)
|> select { customer_id = customer.id, sale_id = sale.id }
```

Here `customer_id` stays `Int`, while `sale_id` becomes `Int?`. The type records
absence created by the query itself, regardless of the stored sale schema.
Keeping that distinction prevents a downstream non-null function from receiving
a missing sale ID unnoticed.

## Counting rows and counting values answer different questions

For a customer with no sales, the left join produces one null-extended row.
`count()` counts that row; `count(sale.id)` counts zero non-null IDs. A sum of its
missing amounts is NULL, not an invented revenue value. The
[revenue tutorial](../tutorial/joins-and-revenue.md) makes the difference visible.

Choosing `coalesce(sum(sale.amount), 0)` supplies business meaning: "no amounts
means zero revenue." Keeping the default nullable avoids making that decision
for every query automatically.

## A null check is not an ordinary comparison

For missing `score`, `.score == null` asks whether the value is absent and returns
true. `.score == 10` cannot establish equality and yields NULL. Filters keep only
true, so the latter does not retain that row. If a different policy is intended,
write it explicitly, for example `coalesce(.score, 0) == 10`.

La retains nullable field types after filtering rather than attempting a general
proof that the predicate refines every later use. This keeps the type contract
simple; handle missing values explicitly when passing them to non-null functions.

## Transparent names versus tagged choices

An alias such as `type SaleId = Int` improves vocabulary without introducing a
distinct nominal scalar type. An ADT such as `Card { last4: String } | Cash`
describes a tagged choice and lets matching recover the selected payload's type.

For an optional payment, a null arm handles absence. A variant arm knows the
payment is present, but an explicitly nullable payload remains nullable. That
is why matching refines only the enclosing variant, not arbitrary nested values.
See the [matching rules](../reference/types.md#matching-nullable-adts).

Whether the database stores that choice in flattened columns or a native STRUCT
is a physical-layout decision. The logical missing-value and match semantics do
not change; [the storage guide](../how-to/use-native-adts.md) shows both forms.
