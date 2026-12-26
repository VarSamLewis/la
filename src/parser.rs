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

use winnow::ascii::digit1;
use winnow::combinator::{alt, delimited, opt, peek, preceded, repeat, separated, terminated};
use winnow::error::ContextError;
use winnow::prelude::*;
use winnow::token::{literal, one_of, take_while};

use crate::ast::{
    AggregateField, BinaryOp, Expr, Field, File, FunctionDecl, FunctionParam, Item, LetBinding,
    MatchArm, MatchPattern, PipelineStep, TypeDecl, TypeDeclBody, TypeRef, VariantDecl,
};

/// Parse a complete La source file into an AST.
///
/// This is the public entry point used by the CLI and tests.
/// Returns a human-readable error with line/column on failure.
pub fn parse_file(input: &str) -> Result<File, String> {
    // Validate strings/comments lexically first for precise escape diagnostics.
    crate::source::tokens(input)?;
    let mut remaining = input;
    let mut items = Vec::new();

    // Skip leading whitespace/comments if any (v0: only whitespace).
    let _ = ws.parse_next(&mut remaining);

    // Parse items one by one so we can report the position of the first failure.
    while !remaining.trim().is_empty() {
        let before = remaining;
        match terminated(item, ws).parse_next(&mut remaining) {
            Ok(mut parsed) => {
                if let Item::Test(test) = &mut parsed {
                    for statement in &mut test.statements {
                        statement.offset += input.len() - before.len();
                    }
                }
                items.push(parsed);
            }
            Err(_) => {
                // Report error at the position where this item started/failed.
                let offset = input.len().saturating_sub(before.len());
                let (line, col) = offset_to_line_col(input, offset);
                let line_text = input.lines().nth(line.saturating_sub(1)).unwrap_or("");
                let caret_pad = " ".repeat(col.saturating_sub(1));

                // Try to get a more specific error by parsing the item alone.
                let mut attempt = before;
                let detail = match item.parse_next(&mut attempt) {
                    Ok(_) => {
                        if attempt.trim().is_empty() {
                            "unexpected parse state".to_string()
                        } else {
                            "unexpected trailing input after a valid item".to_string()
                        }
                    }
                    Err(_) => {
                        // Give a helpful message based on common cases.
                        if before.trim_start().starts_with("test") {
                            "invalid test (expected `test \"name\" { let name = <expr> expect <Bool expr> }`)".to_string()
                        } else if before.trim_start().starts_with("type") {
                            "invalid type declaration (expected `type Name = { field: Type, ... }`)"
                                .to_string()
                        } else if before.trim_start().starts_with("let") {
                            "invalid let binding (expected `let name = <expr>`)".to_string()
                        } else if before.trim_start().starts_with("param") {
                            "invalid parameter declaration (expected `param name: Type`, optionally `Decimal(p,s)?`)".to_string()
                        } else if before.trim().is_empty() {
                            "unexpected end of input".to_string()
                        } else {
                            "invalid expression or top-level item".to_string()
                        }
                    }
                };

                return Err(format!(
                    "syntax error at line {line}, column {col}\n  {line_text}\n  {caret_pad}^\n  {detail}"
                ));
            }
        }
    }

    Ok(File { items })
}

/// Convert a byte offset into 1-based (line, column).
fn offset_to_line_col(input: &str, offset: usize) -> (usize, usize) {
    let mut line = 1usize;
    let mut col = 1usize;
    for (i, ch) in input.char_indices() {
        if i >= offset {
            break;
        }
        if ch == '\n' {
            line += 1;
            col = 1;
        } else {
            col += 1;
        }
    }
    (line, col)
}

/// Parse a top-level item.
///
/// Order matters in `alt`: we try type declarations and let bindings before
/// falling back to a bare expression.
fn item(input: &mut &str) -> ModalResult<Item> {
    alt((
        test_decl.map(Item::Test),
        parameter_decl.map(Item::Parameter),
        type_decl.map(Item::TypeDecl),
        function_decl.map(Item::Function),
        let_binding.map(Item::Let),
        expr.map(Item::Expr),
    ))
    .parse_next(input)
}

fn test_decl(input: &mut &str) -> ModalResult<crate::ast::TestDecl> {
    let start = *input;
    keyword_boundary(input, "test")?;
    ws1.parse_next(input)?;
    let name = string_lit_value.parse_next(input)?;
    (ws, '{', ws).parse_next(input)?;
    let mut statements = Vec::new();
    while !input.starts_with('}') {
        let before = *input;
        let offset = start.len() - before.len();
        let kind = if keyword_boundary_peek(input, "let") {
            crate::ast::TestStatementKind::Let(let_binding.parse_next(input)?)
        } else {
            keyword_boundary(input, "expect")?;
            ws1.parse_next(input)?;
            crate::ast::TestStatementKind::Expect(expr.parse_next(input)?)
        };
        let source = before[..before.len() - input.len()].trim_end().to_string();
        statements.push(crate::ast::TestStatement {
            kind,
            offset,
            source,
        });
        ws.parse_next(input)?;
    }
    '}'.parse_next(input)?;
    Ok(crate::ast::TestDecl { name, statements })
}

fn parameter_decl(input: &mut &str) -> ModalResult<crate::ast::ParameterDecl> {
    keyword_boundary(input, "param")?;
    ws1.parse_next(input)?;
    let name = ident.parse_next(input)?;
    (ws, ':', ws).parse_next(input)?;
    let ty_name = ident.parse_next(input)?;
    ws.parse_next(input)?;
    let decimal = if input.starts_with('(') {
        let (precision, scale): (&str, &str) = delimited(
            ('(', ws),
            (digit1, preceded((ws, ',', ws), digit1)),
            (ws, ')', ws),
        )
        .parse_next(input)?;
        Some((
            precision
                .parse()
                .map_err(|_| winnow::error::ErrMode::Backtrack(ContextError::new()))?,
            scale
                .parse()
                .map_err(|_| winnow::error::ErrMode::Backtrack(ContextError::new()))?,
        ))
    } else {
        None
    };
    let nullable = opt('?').parse_next(input)?.is_some();
    Ok(crate::ast::ParameterDecl {
        name,
        ty: TypeRef {
            name: format!("{ty_name}{}", if nullable { "?" } else { "" }),
        },
        decimal,
    })
}

fn function_decl(input: &mut &str) -> ModalResult<FunctionDecl> {
    let _ = keyword_boundary(input, "fn")?;
    let _ = ws1.parse_next(input)?;
    let name = ident.parse_next(input)?;
    let params = delimited(
        ('(', ws),
        separated(0.., function_param, (ws, ',', ws)),
        (ws, opt(','), ws, ')'),
    )
    .parse_next(input)?;
    let _ = ws.parse_next(input)?;
    let return_type = if input.starts_with("->") {
        let _ = "->".parse_next(input)?;
        let _ = ws.parse_next(input)?;
        Some(type_ref.parse_next(input)?)
    } else {
        None
    };
    let _ = ws.parse_next(input)?;
    let _ = '='.parse_next(input)?;
    let _ = ws.parse_next(input)?;
    let body = expr.parse_next(input)?;
    Ok(FunctionDecl {
        name,
        params,
        return_type,
        body,
    })
}

fn function_param(input: &mut &str) -> ModalResult<FunctionParam> {
    let name = ident.parse_next(input)?;
    let _ = ws.parse_next(input)?;
    let ty = if input.starts_with(':') {
        let _ = ':'.parse_next(input)?;
        let _ = ws.parse_next(input)?;
        type_ref.parse_next(input)?
    } else {
        TypeRef {
            name: "_".to_string(),
        }
    };
    Ok(FunctionParam { name, ty })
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
    let body = if input.trim_start().starts_with('{') {
        TypeDeclBody::Record(
            delimited(
                ('{', ws),
                separated(0.., field, (ws, ',', ws)),
                (ws, opt(','), ws, '}'),
            )
            .parse_next(input)?,
        )
    } else if !matches!(
        input.trim_start().split_whitespace().nth(1),
        Some("|") | Some("{")
    ) {
        TypeDeclBody::Alias(type_ref.parse_next(input)?)
    } else {
        TypeDeclBody::Enum(separated(1.., variant_decl, (ws, '|', ws)).parse_next(input)?)
    };
    Ok(TypeDecl { name, body })
}

fn variant_decl(input: &mut &str) -> ModalResult<VariantDecl> {
    let name = ident.parse_next(input)?;
    let _ = ws.parse_next(input)?;
    let fields = if input.starts_with('{') {
        delimited(
            ('{', ws),
            separated(0.., field, (ws, ',', ws)),
            (ws, opt(','), ws, '}'),
        )
        .parse_next(input)?
    } else {
        Vec::new()
    };
    Ok(VariantDecl { name, fields })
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
    let mut name = ident.parse_next(input)?;
    let _ = ws.parse_next(input)?;
    if name == "Table" && input.starts_with('<') {
        let inner = delimited(('<', ws), ident, (ws, '>')).parse_next(input)?;
        Ok(TypeRef {
            name: format!("Table<{inner}>"),
        })
    } else {
        if input.starts_with('?') {
            let _ = '?'.parse_next(input)?;
            name.push('?');
        }
        Ok(TypeRef { name })
    }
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
    let params = if input.trim_start().starts_with('(') {
        delimited(
            ('(', ws),
            separated(0.., ident, (ws, ',', ws)),
            (ws, opt(','), ws, ')'),
        )
        .parse_next(input)?
    } else {
        vec![ident.parse_next(input)?]
    };
    let _ = ws.parse_next(input)?;
    // Arrow separates params from body.
    let _ = "->".parse_next(input)?;
    let _ = ws.parse_next(input)?;
    // Lambda body is parsed as a full expression.
    let body = if input.trim_start().starts_with('{') {
        aggregate_body.parse_next(input)?
    } else {
        expr.parse_next(input)?
    };
    Ok(Expr::Lambda {
        params,
        body: Box::new(body),
    })
}

/// Parse an expression with binary operators (precedence-climbing layers).
fn simple_expr(input: &mut &str) -> ModalResult<Expr> {
    if keyword_boundary_peek(input.trim_start(), "if") {
        return if_expr(input);
    }
    or_expr(input)
}

fn if_expr(input: &mut &str) -> ModalResult<Expr> {
    let _ = ws.parse_next(input)?;
    let _ = keyword_boundary(input, "if")?;
    let _ = ws1.parse_next(input)?;
    let condition = or_expr(input)?;
    let _ = ws.parse_next(input)?;
    let _ = keyword_boundary(input, "then")?;
    let _ = ws.parse_next(input)?;
    let then_branch = expr.parse_next(input)?;
    let _ = ws.parse_next(input)?;
    let _ = keyword_boundary(input, "else")?;
    let _ = ws.parse_next(input)?;
    let else_branch = expr.parse_next(input)?;
    Ok(Expr::If {
        condition: Box::new(condition),
        then_branch: Box::new(then_branch),
        else_branch: Box::new(else_branch),
    })
}

fn or_expr(input: &mut &str) -> ModalResult<Expr> {
    let mut left = and_expr(input)?;
    loop {
        let _ = ws.parse_next(input)?;
        if keyword_boundary_peek(input, "or") {
            let _ = keyword_boundary(input, "or")?;
            let _ = ws.parse_next(input)?;
            let right = and_expr(input)?;
            left = Expr::Binary {
                left: Box::new(left),
                op: BinaryOp::Or,
                right: Box::new(right),
            };
        } else {
            break;
        }
    }
    Ok(left)
}

fn and_expr(input: &mut &str) -> ModalResult<Expr> {
    let mut left = not_expr(input)?;
    loop {
        let _ = ws.parse_next(input)?;
        if keyword_boundary_peek(input, "and") {
            let _ = keyword_boundary(input, "and")?;
            let _ = ws.parse_next(input)?;
            let right = not_expr(input)?;
            left = Expr::Binary {
                left: Box::new(left),
                op: BinaryOp::And,
                right: Box::new(right),
            };
        } else {
            break;
        }
    }
    Ok(left)
}

fn cmp_expr(input: &mut &str) -> ModalResult<Expr> {
    let mut left = add_expr(input)?;
    let _ = ws.parse_next(input)?;
    if let Some(op) = opt(cmp_op).parse_next(input)? {
        let _ = ws.parse_next(input)?;
        let right = add_expr(input)?;
        left = Expr::Binary {
            left: Box::new(left),
            op,
            right: Box::new(right),
        };
    }
    Ok(left)
}

fn add_expr(input: &mut &str) -> ModalResult<Expr> {
    let mut left = mul_expr(input)?;
    loop {
        let _ = ws.parse_next(input)?;
        let op = if input.starts_with('+') {
            Some(BinaryOp::Add)
        } else if input.starts_with('-') && !input.starts_with("->") {
            Some(BinaryOp::Sub)
        } else {
            None
        };
        let Some(op) = op else { break };
        // consume the operator char
        let _ = take_while(1..=1, |_| true).parse_next(input)?;
        let _ = ws.parse_next(input)?;
        let right = mul_expr(input)?;
        left = Expr::Binary {
            left: Box::new(left),
            op,
            right: Box::new(right),
        };
    }
    Ok(left)
}

fn mul_expr(input: &mut &str) -> ModalResult<Expr> {
    let mut left = unary_expr(input)?;
    loop {
        let _ = ws.parse_next(input)?;
        let op = if input.starts_with('*') {
            Some(BinaryOp::Mul)
        } else if input.starts_with('/') {
            Some(BinaryOp::Div)
        } else {
            None
        };
        let Some(op) = op else { break };
        let _ = take_while(1..=1, |_| true).parse_next(input)?;
        let _ = ws.parse_next(input)?;
        let right = unary_expr(input)?;
        left = Expr::Binary {
            left: Box::new(left),
            op,
            right: Box::new(right),
        };
    }
    Ok(left)
}

fn not_expr(input: &mut &str) -> ModalResult<Expr> {
    let _ = ws.parse_next(input)?;
    if keyword_boundary_peek(input, "not") {
        let _ = keyword_boundary(input, "not")?;
        let _ = ws.parse_next(input)?;
        let expr = not_expr(input)?;
        return Ok(Expr::Unary {
            op: crate::ast::UnaryOp::Not,
            expr: Box::new(expr),
        });
    }
    cmp_expr(input)
}

fn unary_expr(input: &mut &str) -> ModalResult<Expr> {
    ws.parse_next(input)?;
    if input.starts_with('+') || input.starts_with('-') {
        let negative = input.starts_with('-');
        *input = &input[1..];
        ws.parse_next(input)?;
        // The magnitude of the minimum i64 is not itself a positive i64.
        if negative && input.starts_with("9223372036854775808") {
            let rest = &input[19..];
            if !rest.starts_with(|c: char| c.is_ascii_alphanumeric() || c == '.' || c == '_') {
                *input = rest;
                return Ok(Expr::Int(i64::MIN));
            }
        }
        return Ok(Expr::Unary {
            op: if negative {
                crate::ast::UnaryOp::Minus
            } else {
                crate::ast::UnaryOp::Plus
            },
            expr: Box::new(unary_expr(input)?),
        });
    }
    primary_expr(input)
}

/// Parse a comparison operator.
fn cmp_op(input: &mut &str) -> ModalResult<BinaryOp> {
    alt((
        "==".value(BinaryOp::Eq),
        "!=".value(BinaryOp::NotEq),
        "<=".value(BinaryOp::Lte),
        ">=".value(BinaryOp::Gte),
        "<".value(BinaryOp::Lt),
        ">".value(BinaryOp::Gt),
    ))
    .parse_next(input)
}

/// Parse a primary expression.
///
/// Order matters: `table<...>(...)` must be tried before generic calls/idents,
/// and column refs starting with `.` must be recognized as column refs.
fn primary_expr(input: &mut &str) -> ModalResult<Expr> {
    alt((
        alt((
            match_expr,
            constructor_expr,
            column_ref,
            table_expr,
            bool_lit,
            null_lit,
        )),
        alt((
            call_expr,
            qualified_or_ident,
            string_lit,
            number_lit,
            paren_expr,
        )),
    ))
    .parse_next(input)
}

fn null_lit(input: &mut &str) -> ModalResult<Expr> {
    keyword_boundary(input, "null").map(|_| Expr::Null)
}

fn constructor_expr(input: &mut &str) -> ModalResult<Expr> {
    let variant = ident.parse_next(input)?;
    let _ = ws.parse_next(input)?;
    if !input.starts_with('{') {
        return Err(winnow::error::ErrMode::Backtrack(ContextError::new()));
    }
    let fields = delimited(
        ('{', ws),
        separated(1.., constructor_field, (ws, ',', ws)),
        (ws, opt(','), ws, '}'),
    )
    .parse_next(input)?;
    Ok(Expr::Constructor { variant, fields })
}

fn constructor_field(input: &mut &str) -> ModalResult<(String, Expr)> {
    let name = ident.parse_next(input)?;
    let _ = ws.parse_next(input)?;
    let _ = '='.parse_next(input)?;
    let _ = ws.parse_next(input)?;
    let value = expr.parse_next(input)?;
    Ok((name, value))
}

/// Parse `match value { Variant -> expression, ... }`.
fn match_expr(input: &mut &str) -> ModalResult<Expr> {
    let _ = keyword_boundary(input, "match")?;
    let _ = ws1.parse_next(input)?;
    let subject = expr.parse_next(input)?;
    let _ = ws.parse_next(input)?;
    let arms = delimited(
        ('{', ws),
        separated(1.., match_arm, (ws, ',', ws)),
        (ws, opt(','), ws, '}'),
    )
    .parse_next(input)?;
    Ok(Expr::Match {
        subject: Box::new(subject),
        arms,
    })
}

fn match_arm(input: &mut &str) -> ModalResult<MatchArm> {
    let name = ident.parse_next(input)?;
    let pattern = if name == "_" {
        MatchPattern::Wildcard
    } else if name == "null" {
        MatchPattern::Null
    } else {
        let _ = ws.parse_next(input)?;
        let fields = if input.starts_with('{') {
            delimited(
                ('{', ws),
                separated(0.., match_pattern_field, (ws, ',', ws)),
                (ws, opt(','), ws, '}'),
            )
            .parse_next(input)?
        } else {
            Vec::new()
        };
        MatchPattern::Variant { name, fields }
    };
    let _ = ws.parse_next(input)?;
    let guard = if keyword_boundary_peek(input, "if") {
        let _ = keyword_boundary(input, "if")?;
        let _ = ws1.parse_next(input)?;
        Some(Box::new(expr.parse_next(input)?))
    } else {
        None
    };
    let _ = ws.parse_next(input)?;
    let _ = "->".parse_next(input)?;
    let _ = ws.parse_next(input)?;
    let value = expr.parse_next(input)?;
    Ok(MatchArm {
        pattern,
        guard,
        value,
    })
}

fn match_pattern_field(input: &mut &str) -> ModalResult<(String, String)> {
    let field = ident.parse_next(input)?;
    let _ = ws.parse_next(input)?;
    let binding = if input.starts_with(':') {
        let _ = ':'.parse_next(input)?;
        let _ = ws.parse_next(input)?;
        ident.parse_next(input)?
    } else {
        field.clone()
    };
    Ok((field, binding))
}

/// Parse a boolean literal.
fn bool_lit(input: &mut &str) -> ModalResult<Expr> {
    if keyword_boundary_peek(input, "true") {
        let _ = keyword_boundary(input, "true")?;
        return Ok(Expr::Bool(true));
    }
    if keyword_boundary_peek(input, "false") {
        let _ = keyword_boundary(input, "false")?;
        return Ok(Expr::Bool(false));
    }
    Err(winnow::error::ErrMode::Backtrack(ContextError::new()))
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
        separated(0.., arg_expr, (ws, ',', ws)),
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
/// Decode source escapes without routing string contents through SQL syntax.
fn string_lit_value(input: &mut &str) -> ModalResult<String> {
    if !input.starts_with('"') {
        return Err(winnow::error::ErrMode::Backtrack(ContextError::new()));
    }
    let (value, consumed) = crate::strings::decode(input)
        .map_err(|_| winnow::error::ErrMode::Cut(ContextError::new()))?;
    *input = &input[consumed..];
    Ok(value)
}

/// Decimal literals retain their source digits; `f` selects binary Float.
fn number_lit(input: &mut &str) -> ModalResult<Expr> {
    let start = *input;
    let whole: &str = digit1.parse_next(input)?;
    let decimal = input.starts_with('.');
    if decimal {
        *input = &input[1..];
        let _: &str = digit1.parse_next(input)?;
    }
    let text = &start[..start.len() - input.len()];
    if input.starts_with('f') {
        *input = &input[1..];
        return Ok(Expr::Float(text.to_string()));
    }
    if decimal {
        // Precision is a target capability, not a grammar restriction.
        Ok(Expr::Decimal(text.to_string()))
    } else {
        whole
            .parse::<i64>()
            .map(Expr::Int)
            .map_err(|_| winnow::error::ErrMode::Cut(ContextError::new()))
    }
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
        .verify(|s: &str| {
            !matches!(
                s,
                "let"
                    | "test"
                    | "expect"
                    | "param"
                    | "type"
                    | "fn"
                    | "match"
                    | "if"
                    | "then"
                    | "else"
                    | "true"
                    | "false"
                    | "and"
                    | "or"
                    | "not"
            )
        })
        .map(|s: &str| s.to_string())
        .parse_next(input)
}

/// Parse a keyword and ensure it is not followed by an identifier character.
///
/// This prevents `let` from matching the prefix of `letter`, etc.
fn keyword_boundary(input: &mut &str, kw: &'static str) -> ModalResult<&'static str> {
    literal(kw).parse_next(input)?;
    if let Some(c) = input.chars().next() {
        if c.is_ascii_alphanumeric() || c == '_' {
            return Err(winnow::error::ErrMode::Backtrack(ContextError::new()));
        }
    }
    Ok(kw)
}

/// Check if a keyword appears at the current position with a word boundary.
fn keyword_boundary_peek(input: &str, kw: &str) -> bool {
    if !input.starts_with(kw) {
        return false;
    }
    match input[kw.len()..].chars().next() {
        Some(c) if c.is_ascii_alphanumeric() || c == '_' => false,
        _ => true,
    }
}

/// Consume whitespace and comments. Line comments begin with `--`; block
/// comments use `/*` and `*/`. Both forms are accepted wherever whitespace is.
fn ws(input: &mut &str) -> ModalResult<()> {
    consume_ws(input, false)
}

/// Consume at least one whitespace character or comment.
fn ws1(input: &mut &str) -> ModalResult<()> {
    consume_ws(input, true)
}

fn consume_ws(input: &mut &str, required: bool) -> ModalResult<()> {
    let original = *input;
    loop {
        let before = *input;
        let trimmed = input.trim_start_matches(char::is_whitespace);
        *input = trimmed;
        if let Some(rest) = input
            .strip_prefix("--")
            .or_else(|| input.strip_prefix("//"))
        {
            *input = match rest.find('\n') {
                Some(index) => &rest[index + 1..],
                None => "",
            };
        } else if let Some(rest) = input.strip_prefix("/*") {
            let Some(index) = rest.find("*/") else {
                return Err(winnow::error::ErrMode::Backtrack(ContextError::new()));
            };
            *input = &rest[index + 2..];
        }
        if *input == before {
            break;
        }
    }
    if required && input.len() == original.len() {
        return Err(winnow::error::ErrMode::Backtrack(ContextError::new()));
    }
    Ok(())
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

    #[test]
    fn parses_scalar_function_with_nested_conditionals() {
        let parsed = parse_file(
            r#"fn classify(amount: Decimal) =
    if amount >= 1000 then "high"
    else if amount >= 100 then "medium"
    else "low"

type Sale = { AMOUNT: Decimal }
table<Sale>("SALES") |> select { CATEGORY = classify(.AMOUNT) }
"#,
        );
        assert!(parsed.is_ok(), "{parsed:?}");
    }

    /// The parser should accept a let binding with a typed table source.
    #[test]
    fn parse_let_table() {
        let input = r#"let customers = table<Customer>("CUSTOMER")"#;
        assert!(parse_file(input).is_ok());
    }

    #[test]
    fn parses_line_and_block_comments() {
        let input = r#"
-- A source schema
type Sale = { /* physical sale identifier */
    SALE_ID: Int,
    AMOUNT: Decimal
}

let sales = table<Sale>("SALES") -- remote table

sales
|> filter(.AMOUNT > 10)
"#;
        let result = parse_file(input);
        assert!(result.is_ok(), "{result:?}");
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
|> group_by(c.CUSTOMER_ID)
|> aggregate {
    AVG_AMOUNT = avg(.AMOUNT)
}
"#;
        let result = parse_file(input);
        assert!(result.is_ok(), "{result:?}");
    }

    #[test]
    fn parse_expanded_pipeline_steps() {
        let input = r#"
type Sale = {
    SALE_ID: Int,
    AMOUNT: Decimal
}

let sales = table<Sale>("SALES")

sales
|> filter(.AMOUNT > 10 and .AMOUNT < 100)
|> select { SALE_ID = .SALE_ID, AMOUNT = .AMOUNT }
|> order_by(desc(.AMOUNT), asc(.SALE_ID))
|> limit(5)
"#;
        let result = parse_file(input);
        assert!(result.is_ok(), "{result:?}");
    }

    #[test]
    fn parse_inner_join_and_literals() {
        let input = r#"
type Customer = {
    CUSTOMER_ID: Int,
    NAME: String
}

let customers = table<Customer>("CUSTOMER")

customers
|> filter(.NAME != "Alice" and true)
|> inner_join(customers, (a, b) -> a.CUSTOMER_ID == b.CUSTOMER_ID)
"#;
        let result = parse_file(input);
        assert!(result.is_ok(), "{result:?}");
    }

    #[test]
    fn parse_distinct_not_and_aggs() {
        let input = r#"
type Sale = {
    SALE_ID: Int,
    AMOUNT: Decimal
}

let sales = table<Sale>("SALES")

sales
|> filter(not (.AMOUNT > 10))
|> distinct

sales
|> group_by(.SALE_ID)
|> aggregate {
    TOTAL = sum(.AMOUNT),
    N = count(.SALE_ID)
}
"#;
        let result = parse_file(input);
        assert!(result.is_ok(), "{result:?}");
    }
}
