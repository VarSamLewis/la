//! Winnow-based parser for the v0 La surface syntax.
//!
//! The parser turns UTF-8 `.la` source into the AST defined in `crate::ast`.
//! It is intentionally small and focused on the v0 example in `syntax.md`.
//!
//! ## Winnow notes
//! - Parsers take `input: &mut &str` and advance it as they consume text.
//! - Most parsers return `ModalResult<T>`, Winnow's result type.
//! - On backtracking errors, Winnow combinators like `alt` can restore input and
//!   try another branch.

use winnow::ascii::{digit1, multispace0, multispace1};
use winnow::combinator::{alt, delimited, opt, peek, preceded, repeat, separated, terminated};
use winnow::error::ContextError;
use winnow::prelude::*;
use winnow::token::{literal, one_of, take_while};

use crate::ast::{
    AggregateField, BinaryOp, Expr, Field, File, Item, LetBinding, PipelineStep, TypeDecl, TypeRef,
};

/// Parse a complete La source file into an AST.
///
/// This is the public entry point used by the CLI and tests.
/// It returns `Err(String)` on parse failure for a simple v0 API.
pub fn parse_file(input: &str) -> Result<File, String> {
    // Winnow parsers operate on a mutable input slice reference.
    let mut input = input;
    // Parse the file and convert Winnow's error type into a plain string.
    file.parse_next(&mut input).map_err(|e| e.to_string())
}

/// Parse an entire file: optional leading whitespace, zero or more items, then EOF.
fn file(input: &mut &str) -> ModalResult<File> {
    // Parse zero or more items. Each item may be followed by whitespace/newlines.
    let items = preceded(ws, repeat(0.., terminated(item, ws))).parse_next(input)?;

    // Consume any trailing whitespace.
    let _ = ws.parse_next(input)?;

    // If anything remains unparsed, treat it as an error so we don't silently
    // accept partial input.
    if !input.is_empty() {
        return Err(winnow::error::ErrMode::Backtrack(ContextError::new()));
    }

    Ok(File { items })
}

/// Parse a top-level item.
///
/// Order matters in `alt`: we try type declarations and let bindings before
/// falling back to a bare expression.
fn item(input: &mut &str) -> ModalResult<Item> {
    alt((
        type_decl.map(Item::TypeDecl),
        let_binding.map(Item::Let),
        expr.map(Item::Expr),
    ))
    .parse_next(input)
}

/// Parse a type declaration.
///
/// Example:
/// ```la
/// type Customer = {
///     CUSTOMER_ID: Int,
///     NAME: String
/// }
/// ```
fn type_decl(input: &mut &str) -> ModalResult<TypeDecl> {
    // `type` keyword; keyword_boundary prevents matching `typedef` etc.
    let _ = keyword_boundary(input, "type")?;
    // Require at least one whitespace character after the keyword.
    let _ = ws1.parse_next(input)?;
    // Type name being declared.
    let name = ident.parse_next(input)?;
    let _ = ws.parse_next(input)?;
    // Equals sign separates the name from the body.
    let _ = '='.parse_next(input)?;
    let _ = ws.parse_next(input)?;
    // Parse `{ field, field, ... }` allowing optional trailing comma.
    let fields = delimited(
        ('{', ws),
        separated(0.., field, (ws, ',', ws)),
        (ws, opt(','), ws, '}'),
    )
    .parse_next(input)?;
    Ok(TypeDecl { name, fields })
}

/// Parse a single field in a type declaration body.
///
/// Example: `CUSTOMER_ID: Int`
fn field(input: &mut &str) -> ModalResult<Field> {
    // Field name on the left of ':'.
    let name = ident.parse_next(input)?;
    let _ = ws.parse_next(input)?;
    // Colon separates field name from type.
    let _ = ':'.parse_next(input)?;
    let _ = ws.parse_next(input)?;
    // Type reference on the right of ':'.
    let ty = type_ref.parse_next(input)?;
    Ok(Field { name, ty })
}

/// Parse a type reference.
///
/// For v0 this is just an identifier like `Int` or `Decimal`.
fn type_ref(input: &mut &str) -> ModalResult<TypeRef> {
    let name = ident.parse_next(input)?;
    Ok(TypeRef { name })
}

/// Parse a let binding.
///
/// Example: `let customers = table<Customer>("CUSTOMER")`
fn let_binding(input: &mut &str) -> ModalResult<LetBinding> {
    // `let` keyword with boundary check.
    let _ = keyword_boundary(input, "let")?;
    let _ = ws1.parse_next(input)?;
    // Variable name being bound.
    let name = ident.parse_next(input)?;
    let _ = ws.parse_next(input)?;
    // Equals sign separates name from value expression.
    let _ = '='.parse_next(input)?;
    let _ = ws.parse_next(input)?;
    // Parse the bound expression (can be a pipeline, table call, etc.).
    let value = expr.parse_next(input)?;
    Ok(LetBinding { name, value })
}

/// Parse any expression.
///
/// Currently expressions start at the pipeline level, which is the top-level
/// expression form in v0.
fn expr(input: &mut &str) -> ModalResult<Expr> {
    pipeline.parse_next(input)
}

/// Parse a pipeline expression.
///
/// Syntax: `head |> step |> step ...`
///
/// If there are no `|>` steps, this returns the head expression directly
/// instead of wrapping it in `Expr::Pipeline`.
fn pipeline(input: &mut &str) -> ModalResult<Expr> {
    // Parse the initial expression.
    let head = simple_expr.parse_next(input)?;

    // Parse zero or more `|> step` suffixes.
    let steps: Vec<PipelineStep> =
        repeat(0.., preceded((ws, "|>", ws), pipeline_step)).parse_next(input)?;

    // Only create a Pipeline node when there is at least one step.
    if steps.is_empty() {
        Ok(head)
    } else {
        Ok(Expr::Pipeline {
            head: Box::new(head),
            steps,
        })
    }
}

/// Parse one pipeline step.
///
/// Supports two v0 forms:
/// - Function-call style: `group_by(.CUSTOMER_ID)`
/// - Brace-body style: `aggregate { AVG_AMOUNT = avg(.AMOUNT) }`
fn pipeline_step(input: &mut &str) -> ModalResult<PipelineStep> {
    // Step name, e.g. `left_join`, `group_by`, `aggregate`.
    let name = ident.parse_next(input)?;
    let _ = ws.parse_next(input)?;

    // Choose argument form based on the next non-whitespace character.
    // We use starts_with checks because whitespace has already been consumed.
    let args = if input.trim_start().starts_with('(') {
        // Normal call-style arguments: step(arg1, arg2, ...)
        delimited(
            ('(', ws),
            separated(0.., arg_expr, (ws, ',', ws)),
            (ws, opt(','), ws, ')'),
        )
        .parse_next(input)?
    } else if input.trim_start().starts_with('{') {
        // Brace-body style: treat the aggregate body as a single argument.
        vec![aggregate_body.parse_next(input)?]
    } else {
        // No arguments; reserved for possible future no-arg steps.
        Vec::new()
    };

    Ok(PipelineStep { name, args })
}

/// Parse an argument inside a pipeline step.
///
/// We try lambda and aggregate body before generic expressions because they have
/// distinctive syntax (`(...) -> ...` and `{ ... = ... }`).
fn arg_expr(input: &mut &str) -> ModalResult<Expr> {
    alt((lambda, aggregate_body, expr)).parse_next(input)
}

/// Parse an aggregate body.
///
/// Example: `{ AVG_AMOUNT = avg(.AMOUNT) }`
fn aggregate_body(input: &mut &str) -> ModalResult<Expr> {
    let fields = delimited(
        ('{', ws),
        separated(0.., aggregate_field, (ws, ',', ws)),
        (ws, opt(','), ws, '}'),
    )
    .parse_next(input)?;
    Ok(Expr::AggregateBody { fields })
}

/// Parse one named field inside an aggregate body.
///
/// Example: `AVG_AMOUNT = avg(.AMOUNT)`
fn aggregate_field(input: &mut &str) -> ModalResult<AggregateField> {
    // Output name for the aggregate value.
    let name = ident.parse_next(input)?;
    let _ = ws.parse_next(input)?;
    // '=' separates output name from the aggregate expression.
    let _ = '='.parse_next(input)?;
    let _ = ws.parse_next(input)?;
    // Expression that computes the aggregate (usually a call like avg(...)).
    let expr = expr.parse_next(input)?;
    Ok(AggregateField { name, expr })
}

/// Parse a lambda expression.
///
/// Example: `(c, s) -> c.CUSTOMER_ID == s.CUSTOMER_ID`
fn lambda(input: &mut &str) -> ModalResult<Expr> {
    // Parse parameter list: (c, s)
    let params = delimited(
        ('(', ws),
        separated(0.., ident, (ws, ',', ws)),
        (ws, opt(','), ws, ')'),
    )
    .parse_next(input)?;
    let _ = ws.parse_next(input)?;
    // Arrow separates params from body.
    let _ = "->".parse_next(input)?;
    let _ = ws.parse_next(input)?;
    // Lambda body is parsed as a full expression.
    let body = expr.parse_next(input)?;
    Ok(Expr::Lambda {
        params,
        body: Box::new(body),
    })
}

/// Parse a simple expression with optional binary operator.
///
/// v0 only supports `==` and parses it in a simple right-recursive form.
/// This is sufficient for the current syntax and can be replaced by a proper
/// precedence parser when more operators are added.
fn simple_expr(input: &mut &str) -> ModalResult<Expr> {
    // Parse the left/primary operand first.
    let left = primary_expr.parse_next(input)?;
    let _ = ws.parse_next(input)?;

    // If we see a binary operator, parse the right-hand side recursively.
    if let Some(op) = opt(binary_op).parse_next(input)? {
        let _ = ws.parse_next(input)?;
        let right = simple_expr.parse_next(input)?;
        Ok(Expr::Binary {
            left: Box::new(left),
            op,
            right: Box::new(right),
        })
    } else {
        Ok(left)
    }
}

/// Parse a binary operator.
///
/// Only equality is supported in v0.
fn binary_op(input: &mut &str) -> ModalResult<BinaryOp> {
    "==".value(BinaryOp::Eq).parse_next(input)
}

/// Parse a primary expression.
///
/// Order matters: `table<...>(...)` must be tried before generic calls/idents,
/// and column refs starting with `.` must be recognized as column refs.
fn primary_expr(input: &mut &str) -> ModalResult<Expr> {
    alt((
        column_ref,
        table_expr,
        call_expr,
        qualified_or_ident,
        string_lit,
        int_lit,
        paren_expr,
    ))
    .parse_next(input)
}

/// Parse a parenthesized expression: `(expr)`.
fn paren_expr(input: &mut &str) -> ModalResult<Expr> {
    delimited(('(', ws), expr, (ws, ')')).parse_next(input)
}

/// Parse an unqualified column reference.
///
/// Example: `.CUSTOMER_ID`
fn column_ref(input: &mut &str) -> ModalResult<Expr> {
    preceded('.', ident).map(Expr::ColumnRef).parse_next(input)
}

/// Parse a table source expression.
///
/// Example: `table<Customer>("CUSTOMER")`
fn table_expr(input: &mut &str) -> ModalResult<Expr> {
    // The literal `table` keyword.
    let _ = keyword_boundary(input, "table")?;
    let _ = ws.parse_next(input)?;
    // Parse the schema/type argument in angle brackets: <Customer>
    let ty = delimited(('<', ws), type_ref, (ws, '>')).parse_next(input)?;
    let _ = ws.parse_next(input)?;
    // Parse the physical table name string in parens: ("CUSTOMER")
    let name = delimited(('(', ws), string_lit_value, (ws, ')')).parse_next(input)?;
    Ok(Expr::Table { ty, name })
}

/// Parse a generic function call expression.
///
/// Example: `avg(.AMOUNT)`
///
/// This runs before `qualified_or_ident`, so it may consume an identifier and
/// then fail if no `(` follows; `alt` backtracks in that case.
fn call_expr(input: &mut &str) -> ModalResult<Expr> {
    let name = ident.parse_next(input)?;
    let _ = ws.parse_next(input)?;
    let args = delimited(
        ('(', ws),
        separated(0.., expr, (ws, ',', ws)),
        (ws, opt(','), ws, ')'),
    )
    .parse_next(input)?;
    Ok(Expr::Call { name, args })
}

/// Parse either a qualified column (`c.CUSTOMER_ID`) or a plain identifier.
///
/// We look ahead for `.` after an identifier. If present, we parse a qualified
/// column; otherwise we return a plain `Ident`.
fn qualified_or_ident(input: &mut &str) -> ModalResult<Expr> {
    let name = ident.parse_next(input)?;
    // Peek ahead without consuming to see if this is `name.field`.
    if peek((ws, '.')).parse_next(input).is_ok() {
        let _ = ws.parse_next(input)?;
        let _ = '.'.parse_next(input)?;
        let _ = ws.parse_next(input)?;
        // Parse the field name after the dot.
        // Note: `.field` column refs are handled separately by `column_ref`.
        let field = ident.parse_next(input)?;
        Ok(Expr::QualifiedColumn {
            relation: name,
            name: field,
        })
    } else {
        Ok(Expr::Ident(name))
    }
}

/// Parse a string literal as an `Expr::String`.
fn string_lit(input: &mut &str) -> ModalResult<Expr> {
    string_lit_value.map(Expr::String).parse_next(input)
}

/// Parse the raw contents of a quoted string.
///
/// v0 supports simple double-quoted strings without escape sequences.
fn string_lit_value(input: &mut &str) -> ModalResult<String> {
    delimited('"', take_while(0.., |c| c != '"'), '"')
        .map(|s: &str| s.to_string())
        .parse_next(input)
}

/// Parse an integer literal.
///
/// v0 only supports positive base-10 integers.
fn int_lit(input: &mut &str) -> ModalResult<Expr> {
    digit1
        .try_map(|s: &str| s.parse::<i64>())
        .map(Expr::Int)
        .parse_next(input)
}

/// Parse an identifier.
///
/// Identifiers start with an ASCII letter or underscore, followed by letters,
/// digits, or underscores. `let` and `type` are reserved keywords.
fn ident(input: &mut &str) -> ModalResult<String> {
    (
        one_of(|c: char| c.is_ascii_alphabetic() || c == '_'),
        take_while(0.., |c: char| c.is_ascii_alphanumeric() || c == '_'),
    )
        .take()
        .verify(|s: &str| s != "let" && s != "type")
        .map(|s: &str| s.to_string())
        .parse_next(input)
}

/// Parse a keyword and ensure it is not followed by an identifier character.
///
/// This prevents `let` from matching the prefix of `letter`, etc.
fn keyword_boundary(input: &mut &str, kw: &'static str) -> ModalResult<&'static str> {
    // Consume the exact keyword literal.
    literal(kw).parse_next(input)?;
    // If the next char would continue an identifier, this is not the keyword.
    if let Some(c) = input.chars().next() {
        if c.is_ascii_alphanumeric() || c == '_' {
            return Err(winnow::error::ErrMode::Backtrack(ContextError::new()));
        }
    }
    Ok(kw)
}

/// Consume zero or more whitespace characters (spaces, tabs, newlines).
fn ws(input: &mut &str) -> ModalResult<()> {
    multispace0.void().parse_next(input)
}

/// Consume one or more whitespace characters.
fn ws1(input: &mut &str) -> ModalResult<()> {
    multispace1.void().parse_next(input)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The parser should accept a simple type declaration.
    #[test]
    fn parse_type_decl() {
        let input = r#"type Customer = {
    CUSTOMER_ID: Int,
    NAME: String
}"#;
        assert!(parse_file(input).is_ok());
    }

    /// The parser should accept a let binding with a typed table source.
    #[test]
    fn parse_let_table() {
        let input = r#"let customers = table<Customer>("CUSTOMER")"#;
        assert!(parse_file(input).is_ok());
    }

    /// The parser should accept the full v0 example from syntax.md.
    #[test]
    fn parse_v0_example() {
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
        let result = parse_file(input);
        assert!(result.is_ok(), "{result:?}");
    }
}
