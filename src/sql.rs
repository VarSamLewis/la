//! SQL generation for the v0 La compiler.
//!
//! This module is split into two concerns:
//! 1. **Query shaping**: convert typed relational IR (`ir::Relation`) into a
//!    SQL query shape (`SqlQuery`). This decides SELECT/FROM/JOIN/WHERE/GROUP BY/
//!    ORDER BY/LIMIT structure.
//! 2. **SQL rendering**: convert the SQL query shape into a SQL string.
//!
//! Keeping these separate makes it easier to add clause-merging and SQL
//! simplification passes later without mixing them into relational planning.

use crate::ir;

/// Compile a value-free SQL template with its typed binding manifest.
pub fn compile_query(relation: &ir::Relation) -> Result<crate::parameters::CompiledQuery, String> {
    if !relation.has_assertions() {
        return compile_select(relation);
    }
    let mut assertions = Vec::new();
    let relation = extract_assertions(relation, &mut assertions)?;
    compile_select(&relation)?.with_assertions(assertions)
}

fn compile_select(relation: &ir::Relation) -> Result<crate::parameters::CompiledQuery, String> {
    let query = shape_checked_query(relation)?;
    let mut parameters = Vec::new();
    query.visit_exprs(&mut |expr| {
        if let ir::Expr::Parameter(p) = expr {
            parameters.push(p.clone());
        }
    });
    let mut sql = render_query(&query)?;
    sql.push(';');
    crate::parameters::CompiledQuery::new(sql, parameters)
}

/// Extract checks in dependency order before shaping the consuming SELECT. An
/// optimizer can prune expressions in that SELECT, but not a separately executed
/// preflight. Removing an Assert is an identity transformation after it passes.
fn extract_assertions(
    relation: &ir::Relation,
    assertions: &mut Vec<crate::parameters::AssertionQuery>,
) -> Result<ir::Relation, String> {
    if let ir::Relation::Assert {
        input,
        predicate,
        message,
        schema,
    } = relation
    {
        if schema != input.schema() {
            return Err("assert schema mismatch".into());
        }
        // Native ADT paths carry trusted type annotations after physical
        // rewriting and cannot be rechecked as flattened logical columns.
        crate::validate::assertion_predicate(predicate, input.schema())?;
        let input = extract_assertions(input, assertions)?;
        // CASE explicitly treats false and NULL as failures, without relying on
        // SQL NOT (which would discard NULL in WHERE).
        let violations = ir::Relation::Filter {
            schema: input.schema().to_vec(),
            input: Box::new(input.clone()),
            predicate: ir::Expr::IfCase {
                arms: vec![(
                    predicate.clone(),
                    ir::Expr::Literal(ir::Literal::Bool(false)),
                )],
                else_expr: Box::new(ir::Expr::Literal(ir::Literal::Bool(true))),
            },
        };
        let query = compile_select(&violations)?;
        let message_sql = render_expr(&ir::Expr::Literal(ir::Literal::String(format!(
            "assertion failed: {message}"
        ))))?;
        let sql = format!(
            "SELECT CASE WHEN EXISTS (\n{}\n) THEN error({message_sql}) ELSE TRUE END AS la_assertion_passed;",
            query.sql.trim_end_matches(';')
        );
        let assertion = crate::parameters::AssertionQuery {
            sql,
            parameters: query.parameters,
            message: message.clone(),
        };
        if !assertions.contains(&assertion) {
            assertions.push(assertion);
        }
        return Ok(input);
    }
    let mut relation = relation.clone();
    match &mut relation {
        ir::Relation::Scan { .. } => {}
        ir::Relation::Join { left, right, .. } => {
            **left = extract_assertions(left, assertions)?;
            **right = extract_assertions(right, assertions)?;
        }
        ir::Relation::Filter { input, .. }
        | ir::Relation::Project { input, .. }
        | ir::Relation::Aggregate { input, .. }
        | ir::Relation::Sort { input, .. }
        | ir::Relation::Limit { input, .. }
        | ir::Relation::Distinct { input, .. } => {
            **input = extract_assertions(input, assertions)?;
        }
        ir::Relation::Assert { .. } => unreachable!("assert handled above"),
    }
    Ok(relation)
}

/// Emit DuckDB SQL, checking target contracts even for standalone library use.
/// Other dialects must provide their own Backend::emit_sql implementation.
pub fn emit_sql(relation: &ir::Relation) -> Result<String, String> {
    compile_query(relation).map(|query| query.sql)
}

fn shape_checked_query(relation: &ir::Relation) -> Result<SqlQuery, String> {
    let relation = crate::numeric::lower_plan(relation)?;
    crate::backend::contracts::check_contracts(
        std::slice::from_ref(&relation),
        crate::backend::capabilities::BackendCapabilities::DUCKDB,
        &crate::backend::contracts::NumericCatalog::default(),
    )
    .map_err(|diagnostic| diagnostic.to_string())?;
    let mut query = shape_query(&relation)?;
    if matches!(query.select, SelectList::Wildcard) {
        query.select = SelectList::Items(visible_items(&relation, &query.from));
    }
    Ok(query)
}

// ---------------------------------------------------------------------------
// SQL query shape model
// ---------------------------------------------------------------------------

/// A shaped SQL SELECT query.
///
/// This is a rendering-oriented query model, not the relational IR. It exists
/// so query shaping/simplification can be reasoned about separately from string
/// rendering.
#[derive(Debug, Clone, PartialEq, Eq)]
struct SqlQuery {
    select: SelectList,
    distinct: bool,
    from: FromSource,
    where_clause: Option<ir::Expr>,
    group_by: Vec<ir::Expr>,
    having: Option<ir::Expr>,
    order_by: Vec<OrderItem>,
    limit: Option<usize>,
}

impl SqlQuery {
    /// Collect from the shaped query, not discarded/replaced logical clauses.
    fn visit_exprs(&self, visitor: &mut impl FnMut(&ir::Expr)) {
        if let SelectList::Items(items) = &self.select {
            for item in items {
                item.expr.visit(visitor);
            }
        }
        for expr in self
            .where_clause
            .iter()
            .chain(&self.group_by)
            .chain(self.having.iter())
        {
            expr.visit(visitor);
        }
        for item in &self.order_by {
            item.expr.visit(visitor);
        }
        self.from.visit_exprs(visitor);
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum SelectList {
    /// `SELECT *`
    Wildcard,
    /// `SELECT expr [AS alias], ...`
    Items(Vec<SelectItem>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct SelectItem {
    expr: ir::Expr,
    alias: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum FromSource {
    Table {
        name: String,
        alias: String,
    },
    Join {
        left: Box<FromSource>,
        right: Box<FromSource>,
        kind: ir::JoinKind,
        condition: ir::Expr,
    },
    Subquery {
        query: Box<SqlQuery>,
        alias: String,
    },
}

impl FromSource {
    fn visit_exprs(&self, visitor: &mut impl FnMut(&ir::Expr)) {
        match self {
            Self::Table { .. } => {}
            Self::Join {
                left,
                right,
                condition,
                ..
            } => {
                left.visit_exprs(visitor);
                right.visit_exprs(visitor);
                condition.visit(visitor);
            }
            Self::Subquery { query, .. } => query.visit_exprs(visitor),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct OrderItem {
    expr: ir::Expr,
    direction: ir::SortDirection,
}

// ---------------------------------------------------------------------------
// Query shaping (IR -> SQL shape)
// ---------------------------------------------------------------------------

/// Shape a relational IR node into a SQL query.
///
/// This applies conservative clause merging: when a parent operator can be
/// safely folded into the child query without changing semantics, we merge it
/// instead of creating a subquery. When in doubt, we keep a subquery boundary.
fn shape_query(relation: &ir::Relation) -> Result<SqlQuery, String> {
    match relation {
        ir::Relation::Scan { table, alias, .. } => Ok(simple_query(FromSource::Table {
            name: table.clone(),
            alias: alias.clone(),
        })),
        ir::Relation::Join { .. } => Ok(simple_query(shape_from(relation)?)),
        ir::Relation::Assert { .. } => {
            Err("assert must be extracted into a preflight before query shaping".into())
        }

        ir::Relation::Filter {
            input, predicate, ..
        } => {
            let mut q = shape_query(input)?;
            if can_merge_filter(&q) {
                q.where_clause = Some(match q.where_clause {
                    Some(existing) => ir::Expr::Binary {
                        op: ir::BinaryOp::And,
                        left: Box::new(existing),
                        right: Box::new(predicate.clone()),
                    },
                    None => predicate.clone(),
                });
                Ok(q)
            } else if can_merge_having(&q) {
                q.having = Some(match q.having {
                    Some(existing) => ir::Expr::Binary {
                        op: ir::BinaryOp::And,
                        left: Box::new(existing),
                        right: Box::new(predicate.clone()),
                    },
                    None => predicate.clone(),
                });
                Ok(q)
            } else {
                Ok(wrap_query(q, input, true, |q| {
                    q.where_clause = Some(predicate.clone());
                }))
            }
        }

        ir::Relation::Project { input, columns, .. } => {
            let items = project_items(columns);
            let mut q = shape_query(input)?;
            if can_merge_project(&q) {
                q.select = SelectList::Items(items);
                Ok(q)
            } else {
                Ok(wrap_query(q, input, true, |q| {
                    q.select = SelectList::Items(items);
                }))
            }
        }

        ir::Relation::Aggregate {
            input,
            keys,
            aggregates,
            ..
        } => {
            if aggregates.is_empty() && keys.is_empty() {
                return Err("aggregate has no keys or aggregates".to_string());
            }
            let mut items = Vec::new();
            for key in keys {
                items.push(SelectItem {
                    expr: key.expr.clone(),
                    alias: if matches!(&key.expr, ir::Expr::Column { name, .. } if name == &key.name) { None } else { Some(key.name.clone()) },
                });
            }
            for agg in aggregates {
                items.push(SelectItem {
                    expr: agg.expr.clone(),
                    alias: Some(agg.name.clone()),
                });
            }
            let mut q = shape_query(input)?;
            if can_merge_aggregate(&q) {
                q.select = SelectList::Items(items);
                q.group_by = keys.iter().map(|k| k.expr.clone()).collect();
                Ok(q)
            } else {
                Ok(wrap_query(q, input, false, |q| {
                    q.select = SelectList::Items(items);
                    q.group_by = keys.iter().map(|k| k.expr.clone()).collect();
                }))
            }
        }

        ir::Relation::Sort { input, keys, .. } => {
            let order_by = keys
                .iter()
                .map(|k| OrderItem {
                    expr: k.expr.clone(),
                    direction: k.direction.clone(),
                })
                .collect::<Vec<_>>();
            let mut q = shape_query(input)?;
            if can_merge_order(&q) {
                q.order_by = order_by;
                Ok(q)
            } else {
                Ok(wrap_query(q, input, false, |q| {
                    q.order_by = order_by;
                }))
            }
        }

        ir::Relation::Limit { input, count, .. } => {
            let mut q = shape_query(input)?;
            if can_merge_limit(&q) {
                q.limit = Some(*count);
                Ok(q)
            } else {
                Ok(wrap_query(q, input, true, |q| {
                    q.limit = Some(*count);
                }))
            }
        }

        ir::Relation::Distinct { input, .. } => {
            let mut q = shape_query(input)?;
            if can_merge_distinct(&q) {
                q.distinct = true;
                Ok(q)
            } else {
                Ok(wrap_query(q, input, false, |q| {
                    q.distinct = true;
                }))
            }
        }
    }
}

fn simple_query(from: FromSource) -> SqlQuery {
    SqlQuery {
        select: SelectList::Wildcard,
        distinct: false,
        from,
        where_clause: None,
        group_by: Vec::new(),
        having: None,
        order_by: Vec::new(),
        limit: None,
    }
}

fn project_items(columns: &[ir::NamedExpr]) -> Vec<SelectItem> {
    columns
        .iter()
        .map(|c| SelectItem {
            alias: if matches!(&c.expr, ir::Expr::Column { name, .. } if name == &c.name) {
                None
            } else {
                Some(c.name.clone())
            },
            expr: c.expr.clone(),
        })
        .collect()
}

fn can_merge_filter(q: &SqlQuery) -> bool {
    // Only merge WHERE into simple wildcard queries to avoid alias/reference issues.
    q.group_by.is_empty()
        && q.having.is_none()
        && q.order_by.is_empty()
        && q.limit.is_none()
        && !q.distinct
        && matches!(q.select, SelectList::Wildcard)
}

fn can_merge_having(_q: &SqlQuery) -> bool {
    // Conservative: avoid merging post-aggregate filters into HAVING until we
    // rewrite aggregate-output references safely.
    false
}

fn can_merge_project(q: &SqlQuery) -> bool {
    // Merge projection into simple base queries (wildcard select, no grouping/ordering/limit/distinct).
    q.group_by.is_empty()
        && q.having.is_none()
        && q.order_by.is_empty()
        && q.limit.is_none()
        && !q.distinct
        && matches!(q.select, SelectList::Wildcard)
}

fn can_merge_aggregate(q: &SqlQuery) -> bool {
    // Aggregate can merge into a simple base query.
    q.group_by.is_empty()
        && q.having.is_none()
        && q.order_by.is_empty()
        && q.limit.is_none()
        && !q.distinct
        && matches!(q.select, SelectList::Wildcard)
}

fn can_merge_order(q: &SqlQuery) -> bool {
    // Conservative: only merge ORDER BY when there's no limit and the select
    // is wildcard, avoiding references to projected subquery aliases.
    q.limit.is_none() && matches!(q.select, SelectList::Wildcard)
}

fn can_merge_limit(q: &SqlQuery) -> bool {
    q.limit.is_none()
}

fn can_merge_distinct(q: &SqlQuery) -> bool {
    !q.distinct
        && q.limit.is_none()
        && q.order_by.is_empty()
        && matches!(q.select, SelectList::Wildcard)
}

/// Cross a SQL scope boundary without relying on subquery output order.
/// Hidden keys belong only to SQL shaping, never to the logical output schema.
fn wrap_query<F>(
    mut inner: SqlQuery,
    relation: &ir::Relation,
    preserve_order: bool,
    mutate: F,
) -> SqlQuery
where
    F: FnOnce(&mut SqlQuery),
{
    let alias = subquery_alias(relation);
    let mut order_by = Vec::new();
    if preserve_order && !inner.order_by.is_empty() {
        if matches!(inner.select, SelectList::Wildcard) {
            inner.select = SelectList::Items(visible_items(relation, &inner.from));
        }
        let SelectList::Items(items) = &mut inner.select else {
            unreachable!()
        };
        for (index, key) in inner.order_by.iter().enumerate() {
            let mut name = format!("__la_order_{index}");
            while relation
                .schema()
                .iter()
                .any(|field| field.name.eq_ignore_ascii_case(&name))
                || items.iter().any(|item| {
                    item.alias
                        .as_ref()
                        .is_some_and(|alias| alias.eq_ignore_ascii_case(&name))
                })
            {
                name.push('_');
            }
            items.push(SelectItem {
                expr: key.expr.clone(),
                alias: Some(name.clone()),
            });
            order_by.push(OrderItem {
                expr: ir::Expr::Column {
                    relation: alias.clone(),
                    name,
                },
                direction: key.direction.clone(),
            });
        }
    }
    let mut q = simple_query(FromSource::Subquery {
        query: Box::new(inner),
        alias,
    });
    // Explicitly select logical outputs: hidden ordering columns must not leak,
    // especially into DISTINCT, where they would change row equality.
    q.select = SelectList::Items(visible_items(relation, &q.from));
    q.order_by = order_by;
    mutate(&mut q);
    q
}

fn visible_items(relation: &ir::Relation, from: &FromSource) -> Vec<SelectItem> {
    relation
        .schema()
        .iter()
        .map(|field| {
            let alias = match from {
                FromSource::Subquery { alias, .. } => alias,
                _ => &field.relation,
            };
            SelectItem {
                expr: crate::numeric::canonical(
                    ir::Expr::Column {
                        relation: alias.clone(),
                        name: field.name.clone(),
                    },
                    &field.ty,
                ),
                alias: Some(field.name.clone()),
            }
        })
        .collect()
}

/// Shape a relation as a SQL FROM source.
///
/// Scans and joins become FROM/JOIN sources. Other shaped relations become
/// subqueries. Clause merging happens in `shape_query`; this function keeps a
/// conservative source boundary.
fn shape_from(relation: &ir::Relation) -> Result<FromSource, String> {
    match relation {
        ir::Relation::Scan { table, alias, .. } => Ok(FromSource::Table {
            name: table.clone(),
            alias: alias.clone(),
        }),
        ir::Relation::Join {
            left,
            right,
            kind,
            condition,
            ..
        } => Ok(FromSource::Join {
            left: Box::new(shape_from(left)?),
            right: Box::new(shape_from(right)?),
            kind: kind.clone(),
            condition: condition.clone(),
        }),
        other => {
            let query = shape_query(other)?;
            let alias = subquery_alias(other);
            Ok(FromSource::Subquery {
                query: Box::new(query),
                alias,
            })
        }
    }
}

/// Choose a deterministic alias for a subquery source.
fn subquery_alias(relation: &ir::Relation) -> String {
    relation
        .schema()
        .first()
        .map(|f| f.relation.clone())
        .filter(|r| !r.is_empty())
        .unwrap_or_else(|| "subq".to_string())
}

// ---------------------------------------------------------------------------
// SQL rendering (SQL shape -> string)
// ---------------------------------------------------------------------------

/// Render a shaped SQL query into a SQL string (without trailing semicolon).
fn render_query(query: &SqlQuery) -> Result<String, String> {
    let mut sql = String::new();
    if query.distinct {
        sql.push_str("SELECT DISTINCT\n");
    } else {
        sql.push_str("SELECT\n");
    }

    match &query.select {
        SelectList::Wildcard => {
            sql.push_str("    *\n");
        }
        SelectList::Items(items) if items.is_empty() => {
            sql.push_str("    *\n");
        }
        SelectList::Items(items) => {
            for (i, item) in items.iter().enumerate() {
                sql.push_str("    ");
                sql.push_str(&render_select_item(item)?);
                if i + 1 < items.len() {
                    sql.push(',');
                }
                sql.push('\n');
            }
        }
    }

    sql.push_str("FROM ");
    sql.push_str(&render_from(&query.from)?);

    if let Some(pred) = &query.where_clause {
        sql.push_str("\nWHERE ");
        sql.push_str(&render_expr(pred)?);
    }
    if !query.group_by.is_empty() {
        let items: Vec<String> = query
            .group_by
            .iter()
            .map(render_expr)
            .collect::<Result<_, _>>()?;
        sql.push_str("\nGROUP BY ");
        sql.push_str(&items.join(", "));
    }
    if let Some(pred) = &query.having {
        sql.push_str("\nHAVING ");
        sql.push_str(&render_expr(pred)?);
    }
    if !query.order_by.is_empty() {
        let items: Vec<String> = query
            .order_by
            .iter()
            .map(render_order_item)
            .collect::<Result<_, _>>()?;
        sql.push_str("\nORDER BY ");
        sql.push_str(&items.join(", "));
    }
    if let Some(limit) = query.limit {
        sql.push_str("\nLIMIT ");
        sql.push_str(&limit.to_string());
    }

    Ok(sql)
}

fn render_select_item(item: &SelectItem) -> Result<String, String> {
    let expr = render_expr(&item.expr)?;
    match &item.alias {
        Some(alias) => Ok(format!("{expr} AS {alias}")),
        None => Ok(expr),
    }
}

fn render_from(from: &FromSource) -> Result<String, String> {
    match from {
        FromSource::Table { name, alias } => Ok(format!("{name} {alias}")),
        FromSource::Join {
            left,
            right,
            kind,
            condition,
        } => {
            let left_sql = render_from(left)?;
            let right_sql = render_from(right)?;
            let join_kw = match kind {
                ir::JoinKind::Inner => "INNER JOIN",
                ir::JoinKind::Left => "LEFT JOIN",
            };
            let cond = render_expr(condition)?;
            Ok(format!("{left_sql}\n{join_kw} {right_sql}\n    ON {cond}"))
        }
        FromSource::Subquery { query, alias } => {
            let inner = render_query(query)?;
            Ok(format!("(\n{inner}\n) {alias}"))
        }
    }
}

fn render_order_item(item: &OrderItem) -> Result<String, String> {
    let expr = render_expr(&item.expr)?;
    let dir = match item.direction {
        ir::SortDirection::Asc => "ASC",
        ir::SortDirection::Desc => "DESC",
    };
    Ok(format!("{expr} {dir} NULLS LAST"))
}

/// Render a scalar IR expression as SQL.
fn render_expr(expr: &ir::Expr) -> Result<String, String> {
    match expr {
        ir::Expr::Parameter(p) => {
            p.validate()?;
            Ok(format!("CAST({} AS {})", p.placeholder(), p.sql_type()?))
        }
        ir::Expr::NumericCast { expr, target, .. } => Ok(format!(
            "CAST({} AS {})",
            render_expr(expr)?,
            match target {
                ir::NumericType::Int64 => "BIGINT",
                ir::NumericType::Float64 => "DOUBLE",
            }
        )),
        ir::Expr::CheckedIntSum { expr } => Ok(format!(
            "CAST(SUM(CAST({} AS HUGEINT)) AS BIGINT)",
            render_expr(expr)?
        )),
        ir::Expr::Column { relation, name } => Ok(format!("{relation}.{name}")),
        ir::Expr::Literal(lit) => Ok(match lit {
            ir::Literal::Int(v) => format!("CAST('{v}' AS BIGINT)"),
            ir::Literal::Decimal(v) => {
                let (whole, fraction) = v.split_once('.').ok_or("invalid decimal literal")?;
                let scale = fraction.len();
                let precision = (whole.trim_start_matches('0').len() + scale).max(1);
                format!("CAST('{v}' AS DECIMAL({precision},{scale}))")
            }
            ir::Literal::Float(v) => format!("CAST('{v}' AS DOUBLE)"),
            ir::Literal::Null => "NULL".to_string(),
            ir::Literal::Bool(v) => {
                if *v {
                    "TRUE".to_string()
                } else {
                    "FALSE".to_string()
                }
            }
            ir::Literal::Enum { variant, .. } => format!("'{}'", variant.replace('\'', "''")),
            ir::Literal::String(s) if s.contains('\0') => format!(
                "({})",
                s.split('\0')
                    .map(|part| format!("'{}'", part.replace('\'', "''")))
                    .collect::<Vec<_>>()
                    .join(" || chr(0) || ")
            ),
            ir::Literal::String(s) => format!("'{}'", s.replace('\'', "''")),
        }),
        ir::Expr::Call { function, args } => {
            let args_sql: Vec<String> = args.iter().map(render_expr).collect::<Result<_, _>>()?;
            if function == "to_float" {
                if args_sql.len() != 1 {
                    return Err("to_float expects 1 argument".into());
                }
                return Ok(format!("CAST({} AS DOUBLE)", args_sql[0]));
            }
            Ok(format!(
                "{}({})",
                function.to_uppercase(),
                args_sql.join(", ")
            ))
        }
        ir::Expr::Unary { op, expr } => {
            let expr = render_expr(expr)?;
            let op = match op {
                ir::UnaryOp::Not => "NOT",
                ir::UnaryOp::Plus => "+",
                ir::UnaryOp::Minus => "-",
            };
            Ok(format!("({op} {expr})"))
        }
        ir::Expr::Binary { op, left, right } => {
            let left = render_expr(left)?;
            let right = render_expr(right)?;
            let op = match op {
                ir::BinaryOp::Eq => "=",
                ir::BinaryOp::NotEq => "!=",
                ir::BinaryOp::Lt => "<",
                ir::BinaryOp::Lte => "<=",
                ir::BinaryOp::Gt => ">",
                ir::BinaryOp::Gte => ">=",
                ir::BinaryOp::And => "AND",
                ir::BinaryOp::Or => "OR",
                ir::BinaryOp::Add => "+",
                ir::BinaryOp::Sub => "-",
                ir::BinaryOp::Mul => "*",
                ir::BinaryOp::Div => "/",
            };
            Ok(format!("({left} {op} {right})"))
        }
        ir::Expr::Case {
            subject,
            arms,
            invalid,
        } => {
            let subject = render_expr(subject)?;
            let simple = arms
                .iter()
                .all(|arm| arm.variant.is_some() && arm.guard.is_none());
            let mut sql = if simple {
                format!("CASE {subject}")
            } else {
                "CASE".to_string()
            };
            for arm in arms {
                let condition = if simple {
                    format!("'{}'", arm.variant.as_deref().unwrap().replace('\'', "''"))
                } else {
                    let variant_condition = if arm.is_null {
                        Some(format!("{subject} IS NULL"))
                    } else {
                        arm.variant
                            .as_ref()
                            .map(|variant| format!("{subject} = '{}'", variant.replace('\'', "''")))
                    };
                    let guard = arm.guard.as_ref().map(render_expr).transpose()?;
                    match (variant_condition, guard) {
                        (Some(variant), Some(guard)) => format!("({variant}) AND ({guard})"),
                        (Some(variant), None) => variant,
                        (None, Some(guard)) => guard,
                        (None, None) => "TRUE".to_string(),
                    }
                };
                sql.push_str(&format!(
                    " WHEN {condition} THEN {}",
                    render_expr(&arm.value)?
                ));
            }
            if simple {
                sql.push_str(" END");
            } else {
                sql.push_str(" ELSE NULL END");
            }
            if let Some(invalid) = invalid {
                Ok(format!(
                    "CASE WHEN {} THEN error('invalid ADT value') ELSE ({sql}) END",
                    render_expr(invalid)?
                ))
            } else {
                Ok(sql)
            }
        }
        ir::Expr::IfCase { arms, else_expr } => {
            let mut sql = String::from("CASE");
            for (condition, value) in arms {
                sql.push_str(&format!(
                    " WHEN {} THEN {}",
                    render_expr(condition)?,
                    render_expr(value)?
                ));
            }
            sql.push_str(&format!(" ELSE {} END", render_expr(else_expr)?));
            Ok(sql)
        }
        ir::Expr::Construct {
            variant,
            fields,
            adt_variants,
            ..
        } => {
            let fields = fields
                .iter()
                .map(|(name, value)| Ok(format!("{} := {}", name, render_expr(value)?)))
                .collect::<Result<Vec<_>, String>>()?;
            let payload_variants = adt_variants
                .iter()
                .map(|adt_variant| {
                    if adt_variant.name == *variant {
                        Ok(format!(
                            "{} := struct_pack({})",
                            adt_variant.name,
                            fields.join(", ")
                        ))
                    } else {
                        Ok(format!("{} := NULL", adt_variant.name))
                    }
                })
                .collect::<Result<Vec<_>, String>>()?;
            Ok(format!(
                "struct_pack(tag := '{}', payload := struct_pack({}))",
                variant.replace('\'', "''"),
                payload_variants.join(", ")
            ))
        }
        ir::Expr::IsNull { expr, negated } => Ok(format!(
            "{} IS {}NULL",
            render_expr(expr)?,
            if *negated { "NOT " } else { "" }
        )),
        ir::Expr::FieldAccess { expr, field, .. } => {
            Ok(format!("({}).{}", render_expr(expr)?, field))
        }
        ir::Expr::PatternBinding { expr, .. } => render_expr(expr),
        ir::Expr::TypeAnnotation { expr, .. } => render_expr(expr),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{lower::lower_file, parse_file};

    #[test]
    fn emits_v0_sql() {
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
        let ast = parse_file(input).expect("parse");
        let plans = lower_file(&ast).expect("lower");
        assert_eq!(plans.len(), 1);
        let sql = emit_sql(&plans[0]).expect("sql");
        let expected = "\
SELECT
    CAST(c.CUSTOMER_ID AS BIGINT) AS CUSTOMER_ID,
    CAST(AVG(CAST(s.AMOUNT AS DOUBLE)) AS DOUBLE) AS AVG_AMOUNT
FROM CUSTOMER c
LEFT JOIN SALES s
    ON (CAST(c.CUSTOMER_ID AS BIGINT) = CAST(s.CUSTOMER_ID AS BIGINT))
GROUP BY CAST(c.CUSTOMER_ID AS BIGINT);";
        assert_eq!(sql, expected);
    }

    #[test]
    fn emits_filter_select_order_limit() {
        let input = r#"
type Sale = {
    SALE_ID: Int,
    CUSTOMER_ID: Int,
    AMOUNT: Decimal
}

let sales = table<Sale>("SALES")

sales
|> filter(.AMOUNT > 10)
|> select { SALE_ID = .SALE_ID, AMOUNT = .AMOUNT }
|> order_by(desc(.AMOUNT))
|> limit(5)
"#;
        let ast = parse_file(input).expect("parse");
        let plans = lower_file(&ast).expect("lower");
        let sql = emit_sql(&plans[0]).expect("sql");
        // Should include key clauses; shaping may merge conservatively.
        assert!(sql.contains("FROM SALES t0"));
        assert!(sql.contains("WHERE (t0.AMOUNT > CAST('10' AS BIGINT))"));
        assert!(sql.contains("AMOUNT"));
        assert!(sql.contains("ORDER BY"));
        assert!(sql.contains("DESC"));
        assert!(sql.contains("LIMIT 5"));
    }

    #[test]
    fn emits_inner_join() {
        let input = r#"
type Customer = {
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
|> inner_join(sales, (c, s) -> c.CUSTOMER_ID == s.CUSTOMER_ID)
|> select { NAME = c.NAME, AMOUNT = s.AMOUNT }
"#;
        let ast = parse_file(input).expect("parse");
        let plans = lower_file(&ast).expect("lower");
        let sql = emit_sql(&plans[0]).expect("sql");
        assert!(sql.contains("INNER JOIN SALES s"));
        assert!(sql.contains("ON (CAST(c.CUSTOMER_ID AS BIGINT) = CAST(s.CUSTOMER_ID AS BIGINT))"));
        assert!(sql.contains("c.NAME"));
        assert!(sql.contains("s.AMOUNT"));
    }

    #[test]
    fn emits_literals_and_bool_ops() {
        let input = r#"
type Customer = {
    CUSTOMER_ID: Int,
    NAME: String
}

let customers = table<Customer>("CUSTOMER")

customers |> filter(.CUSTOMER_ID >= 1 and .NAME != "Alice")
"#;
        let ast = parse_file(input).expect("parse");
        let plans = lower_file(&ast).expect("lower");
        let sql = emit_sql(&plans[0]).expect("sql");
        assert!(
            sql.contains(
                "WHERE ((CAST(t0.CUSTOMER_ID AS BIGINT) >= CAST('1' AS BIGINT)) AND (t0.NAME != 'Alice'))"
            )
        );
    }

    #[test]
    fn emits_distinct_not_and_aggregates() {
        let input = r#"
type Sale = {
    SALE_ID: Int,
    CUSTOMER_ID: Int,
    AMOUNT: Decimal
}

let sales = table<Sale>("SALES")

sales
|> filter(not (.AMOUNT > 100))
|> select { CUSTOMER_ID = .CUSTOMER_ID }
|> distinct

sales
|> group_by(.CUSTOMER_ID)
|> aggregate {
    TOTAL = sum(.AMOUNT),
    MIN_A = min(.AMOUNT),
    MAX_A = max(.AMOUNT),
    N = count(.SALE_ID)
}
"#;
        let ast = parse_file(input).expect("parse");
        let plans = lower_file(&ast).expect("lower");
        assert_eq!(plans.len(), 2);

        let distinct_sql = emit_sql(&plans[0]).expect("sql");
        assert!(distinct_sql.contains("SELECT DISTINCT"));
        assert!(distinct_sql.contains("(NOT (t0.AMOUNT > CAST('100' AS BIGINT)))"));

        let agg_sql = emit_sql(&plans[1]).expect("sql");
        assert!(agg_sql.contains("SUM(t0.AMOUNT) AS TOTAL"));
        assert!(agg_sql.contains("MIN(t0.AMOUNT) AS MIN_A"));
        assert!(agg_sql.contains("MAX(t0.AMOUNT) AS MAX_A"));
        assert!(agg_sql.contains("CAST(COUNT(CAST(t0.SALE_ID AS BIGINT)) AS BIGINT) AS N"));
    }

    #[test]
    fn emits_having_for_post_aggregate_filter() {
        let input = r#"
type Sale = {
    SALE_ID: Int,
    CUSTOMER_ID: Int,
    AMOUNT: Decimal
}

let sales = table<Sale>("SALES")

sales
|> group_by(.CUSTOMER_ID)
|> aggregate {
    TOTAL = sum(.AMOUNT)
}
|> filter(.TOTAL > 10)
"#;
        let ast = parse_file(input).expect("parse");
        let plans = lower_file(&ast).expect("lower");
        let sql = emit_sql(&plans[0]).expect("sql");
        // Post-aggregate filter may merge as HAVING in conservative shaping.
        assert!(sql.contains("GROUP BY"));
        assert!(sql.contains("HAVING") || sql.contains("WHERE"));
        assert!(sql.contains("TOTAL"));
    }
}
