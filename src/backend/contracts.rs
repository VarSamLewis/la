//! Static target checks. This pass reads type metadata, never database values.
use std::collections::BTreeMap;

use super::capabilities::{
    BackendCapabilities, DecimalArithmetic, DivisionBehavior, IntegerArithmetic,
};
use crate::{
    error::{ContractCode, ContractDiagnostic},
    ir::{self, BinaryOp, Expr, Literal, Relation, Type},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DecimalShape {
    pub precision: u32,
    pub scale: u32,
}

impl DecimalShape {
    pub fn from_literal(text: &str) -> Option<Self> {
        let text = text
            .strip_prefix('-')
            .or_else(|| text.strip_prefix('+'))
            .unwrap_or(text);
        let (whole, fraction) = text.split_once('.')?;
        if whole.is_empty()
            || fraction.is_empty()
            || !whole
                .bytes()
                .chain(fraction.bytes())
                .all(|c| c.is_ascii_digit())
        {
            return None;
        }
        Some(Self {
            precision: (whole.trim_start_matches('0').len() + fraction.len()).max(1) as u32,
            scale: fraction.len() as u32,
        })
    }

    fn integer_digits(self) -> u32 {
        self.precision.saturating_sub(self.scale)
    }

    fn common(self, other: Self) -> Self {
        let scale = self.scale.max(other.scale);
        Self {
            precision: self
                .integer_digits()
                .max(other.integer_digits())
                .saturating_add(scale),
            scale,
        }
    }
}

impl std::fmt::Display for DecimalShape {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Decimal({}, {})", self.precision, self.scale)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NumericDomain {
    Integer {
        digits: u32,
    },
    /// Unspecified external metadata. Canonical Int/sum results are bounded at 64 bits.
    UnknownInteger,
    Decimal(DecimalShape),
    UnknownDecimal,
    Float,
    Other,
}

impl NumericDomain {
    fn from_type(ty: &Type) -> Self {
        match ty.base() {
            Type::Int => Self::Integer { digits: 19 },
            Type::Decimal => Self::UnknownDecimal,
            Type::Float => Self::Float,
            _ => Self::Other,
        }
    }

    fn shape(self) -> Option<DecimalShape> {
        match self {
            Self::Integer { digits } => Some(DecimalShape {
                precision: digits,
                scale: 0,
            }),
            Self::Decimal(shape) => Some(shape),
            _ => None,
        }
    }

    fn decimal(self) -> bool {
        matches!(self, Self::Decimal(_) | Self::UnknownDecimal)
    }

    fn common(self, other: Self) -> Self {
        if self == Self::Float || other == Self::Float {
            return Self::Float;
        }
        if self.decimal() || other.decimal() {
            return match (self.shape(), other.shape()) {
                (Some(left), Some(right)) => Self::Decimal(left.common(right)),
                _ => Self::UnknownDecimal,
            };
        }
        match (self, other) {
            (Self::Integer { digits: a }, Self::Integer { digits: b }) => {
                Self::Integer { digits: a.max(b) }
            }
            (Self::UnknownInteger, Self::Integer { .. } | Self::UnknownInteger)
            | (Self::Integer { .. }, Self::UnknownInteger) => Self::UnknownInteger,
            _ => Self::Other,
        }
    }
}

/// Keys use resolved scan aliases and field paths, including native STRUCT paths.
/// Populate from catalog types; a bare La Decimal declaration supplies no p/s.
#[derive(Debug, Clone, Default)]
pub struct NumericCatalog {
    fields: BTreeMap<(usize, String, String), NumericDomain>,
}

impl NumericCatalog {
    pub fn insert(&mut self, relation: &str, name: &str, domain: NumericDomain) {
        self.insert_for_query(0, relation, name, domain);
    }

    /// One-based query index; zero supplies fallback facts for standalone checks.
    pub fn insert_for_query(
        &mut self,
        query: usize,
        relation: &str,
        name: &str,
        domain: NumericDomain,
    ) {
        self.fields
            .insert((query, relation.to_string(), name.to_string()), domain);
    }

    fn get(&self, query: usize, relation: &str, name: &str) -> Option<&NumericDomain> {
        self.fields
            .get(&(query, relation.to_string(), name.to_string()))
            .or_else(|| {
                self.fields
                    .get(&(0, relation.to_string(), name.to_string()))
            })
    }
}

type Scope = BTreeMap<(String, String), NumericDomain>;
type ContractResult<T> = Result<T, Box<ContractDiagnostic>>;

/// Validate native/adapted capabilities without changing La's inferred types.
/// Unknown p/s can pass only when native arithmetic promises exact-or-error.
pub fn check_contracts(
    plans: &[Relation],
    capabilities: BackendCapabilities,
    catalog: &NumericCatalog,
) -> ContractResult<()> {
    for (index, plan) in plans.iter().enumerate() {
        Checker {
            capabilities,
            catalog,
            query: index + 1,
        }
        .relation(plan)?;
    }
    Ok(())
}

struct Checker<'a> {
    capabilities: BackendCapabilities,
    catalog: &'a NumericCatalog,
    query: usize,
}

impl Checker<'_> {
    fn error(
        &self,
        code: ContractCode,
        context: &str,
        expr: &Expr,
        required: impl Into<String>,
        limitation: impl Into<String>,
        help: impl Into<String>,
    ) -> Box<ContractDiagnostic> {
        Box::new(ContractDiagnostic {
            code,
            backend: self.capabilities.name,
            context: format!("query {}, {context}", self.query),
            expression: describe(expr),
            required: required.into(),
            limitation: limitation.into(),
            help: help.into(),
        })
    }

    fn decimal(&self, domain: NumericDomain, context: &str, expr: &Expr) -> ContractResult<()> {
        if !domain.decimal() {
            return Ok(());
        }
        let Some(limits) = self.capabilities.decimal else {
            return Err(self.error(ContractCode::DecimalUnavailable, context, expr, "exact Decimal representation; never an implicit Float", "this target has no native exact Decimal representation", "choose an exact-decimal backend, or explicitly choose Float types/literals for approximate data"));
        };
        if let NumericDomain::Decimal(shape) = domain {
            let help = "use narrower source DECIMAL types if their ranges permit, simplify the expression, choose a more capable backend, or explicitly convert operands with to_float(...) if approximation is acceptable";
            if shape.scale > limits.scale {
                return Err(self.error(ContractCode::DecimalScale, context, expr, format!("{shape} without loss of fractional digits"), format!("maximum decimal scale is {}; the inferred range cannot be preserved (this is not proof that every value overflows)", limits.scale), help));
            }
            if shape.precision > limits.precision || shape.integer_digits() > limits.integer_digits
            {
                return Err(self.error(ContractCode::DecimalPrecision, context, expr, format!("{shape} for the full inferred range"), format!("maximum decimal precision is {}, with at most {} integer digits; this is a range limitation, not proof that every value overflows", limits.precision, limits.integer_digits), help));
            }
        }
        Ok(())
    }

    fn expression(
        &self,
        expr: &Expr,
        scope: &Scope,
        context: &str,
    ) -> ContractResult<NumericDomain> {
        let domain = match expr {
            Expr::Parameter(p) => match p.decimal {
                Some((precision, scale)) => NumericDomain::Decimal(DecimalShape {
                    precision: precision.into(),
                    scale: scale.into(),
                }),
                None => NumericDomain::from_type(&p.ty),
            },
            Expr::NumericCast {
                expr: value,
                target,
                ..
            } => {
                let domain = self.expression(value, scope, context)?;
                match target {
                    ir::NumericType::Float64 => NumericDomain::Float,
                    ir::NumericType::Int64 => {
                        if let NumericDomain::Integer { digits } = domain
                            && digits > 19
                            && matches!(value.as_ref(), Expr::Column { .. })
                        {
                            return Err(self.error(ContractCode::IntegerRange, context, expr, "signed 64-bit Int values (-9223372036854775808 through 9223372036854775807)", "the source catalog range is wider than signed 64-bit; an implicit narrowing is not allowed", "use a source column/view with a signed-64-compatible type, or explicitly declare approximate data as Float"));
                        }
                        NumericDomain::Integer {
                            digits: match domain {
                                NumericDomain::Integer { digits } => digits.min(19),
                                _ => 19,
                            },
                        }
                    }
                }
            }
            Expr::CheckedIntSum { expr: value } => {
                self.expression(value, scope, context)?;
                self.checked_sum(context, expr)?;
                NumericDomain::Integer { digits: 19 }
            }
            Expr::Column { relation, name } => scope
                .get(&(relation.clone(), name.clone()))
                .or_else(|| self.catalog.get(self.query, relation, name))
                .copied()
                .unwrap_or(NumericDomain::Other),
            Expr::Literal(literal) => match literal {
                Literal::Int(value) => NumericDomain::Integer {
                    digits: value.unsigned_abs().to_string().len() as u32,
                },
                Literal::Decimal(text) => DecimalShape::from_literal(text)
                    .map(NumericDomain::Decimal)
                    .unwrap_or(NumericDomain::UnknownDecimal),
                Literal::Float(text) => {
                    if !self.capabilities.float_special_values
                        && text.parse::<f64>().is_ok_and(|value| !value.is_finite())
                    {
                        return Err(self.error(ContractCode::FloatSemantics, context, expr, "a non-finite Float value, distinct from NULL", "this native profile does not preserve infinity/NaN values", "choose a target supporting non-finite Float values, or use finite input values"));
                    }
                    NumericDomain::Float
                }
                _ => NumericDomain::Other,
            },
            Expr::Unary { op, expr: value } => {
                let domain = self.expression(value, scope, context)?;
                if op == &ir::UnaryOp::Not {
                    NumericDomain::Other
                } else {
                    if op == &ir::UnaryOp::Minus {
                        self.integer(domain, context, expr)?;
                    }
                    domain
                }
            }
            Expr::Binary { op, left, right } => {
                let left = self.expression(left, scope, context)?;
                let right = self.expression(right, scope, context)?;
                match op {
                    BinaryOp::Div => {
                        if self.capabilities.float_division != DivisionBehavior::IeeeFloat {
                            return Err(self.error(ContractCode::DivisionSemantics, context, expr, "Float division with infinity/NaN for zero divisors, preserving operand nullability", format!("native Float division behavior is {:?}; implicit errors or NULLs do not preserve La's division contract", self.capabilities.float_division), "this adapter needs explicit contract-preserving division lowering; casting the result after integer division is insufficient"));
                        }
                        NumericDomain::Float
                    }
                    BinaryOp::Add | BinaryOp::Sub | BinaryOp::Mul => {
                        let combined = left.common(right);
                        self.integer(combined, context, expr)?;
                        if combined == NumericDomain::Float
                            && !self.capabilities.float_special_values
                        {
                            return Err(self.error(ContractCode::FloatSemantics, context, expr, "Float arithmetic preserving non-finite values and operand nullability", "the native profile cannot preserve all infinity/NaN results without introducing errors or NULLs", "use an adapter supporting the selected Float contract; explicit Float conversion alone does not fix special-value behavior"));
                        }
                        if combined.decimal() {
                            if self.capabilities.decimal_arithmetic
                                != DecimalArithmetic::ExactOrError
                            {
                                return Err(self.error(ContractCode::DecimalRounding, context, expr, "exact Decimal addition, subtraction, or multiplication, or a capacity error", "native decimal operators may round intermediate results; a final CAST cannot recover discarded digits", "use an adapter with exact intermediate arithmetic, or explicitly convert operands with to_float(...) to choose approximation"));
                            }
                            match (left.shape(), right.shape()) {
                                (Some(a), Some(b)) => {
                                    NumericDomain::Decimal(if op == &BinaryOp::Mul {
                                        DecimalShape {
                                            precision: a.precision.saturating_add(b.precision),
                                            scale: a.scale.saturating_add(b.scale),
                                        }
                                    } else {
                                        let mut shape = a.common(b);
                                        shape.precision = shape.precision.saturating_add(1);
                                        shape
                                    })
                                }
                                _ => NumericDomain::UnknownDecimal,
                            }
                        } else if let (
                            NumericDomain::Integer { digits: a },
                            NumericDomain::Integer { digits: b },
                        ) = (left, right)
                        {
                            NumericDomain::Integer {
                                digits: if op == &BinaryOp::Mul {
                                    a.saturating_add(b)
                                } else {
                                    a.max(b).saturating_add(1)
                                },
                            }
                        } else {
                            combined
                        }
                    }
                    BinaryOp::Eq
                    | BinaryOp::NotEq
                    | BinaryOp::Lt
                    | BinaryOp::Lte
                    | BinaryOp::Gt
                    | BinaryOp::Gte => {
                        self.decimal(left.common(right), context, expr)?;
                        if (left == NumericDomain::Float || right == NumericDomain::Float)
                            && !self.capabilities.nan_equals_itself
                        {
                            return Err(self.error(ContractCode::FloatSemantics, context, expr, "Float comparisons where NaN equals NaN and sorts above other Float values", "native NaN comparison semantics differ from La's selected contract", "this adapter needs explicit NaN comparison lowering; do not treat NaN as NULL"));
                        }
                        NumericDomain::Other
                    }
                    _ => NumericDomain::Other,
                }
            }
            Expr::Call { function, args } => {
                let args = args
                    .iter()
                    .map(|arg| self.expression(arg, scope, context))
                    .collect::<Result<Vec<_>, _>>()?;
                match function.as_str() {
                    "to_float" => NumericDomain::Float,
                    "count" => NumericDomain::Integer { digits: 19 },
                    "avg" => {
                        let native_float = match args.first() {
                            Some(NumericDomain::Float) => true,
                            Some(NumericDomain::Integer { .. } | NumericDomain::UnknownInteger) => {
                                self.capabilities.float_average_on_int
                            }
                            _ => self.capabilities.float_average_on_decimal,
                        };
                        if !native_float {
                            return Err(self.error(ContractCode::AverageSemantics, context, expr, "Float? average without integer truncation", "native AVG on exact inputs does not uniformly return Float", "convert the input with avg(to_float(...)), not the result after AVG, or implement an adapter-specific lowering"));
                        }
                        NumericDomain::Float
                    }
                    "sum" => match args.first().copied().unwrap_or(NumericDomain::Other) {
                        NumericDomain::Integer { .. } | NumericDomain::UnknownInteger => {
                            self.checked_sum(context, expr)?;
                            NumericDomain::Integer { digits: 19 }
                        }
                        domain if domain.decimal() => NumericDomain::UnknownDecimal, // no row-count bound
                        domain => domain,
                    },
                    "min" | "max" => args.first().copied().unwrap_or(NumericDomain::Other),
                    "coalesce" => args
                        .into_iter()
                        .reduce(NumericDomain::common)
                        .unwrap_or(NumericDomain::Other),
                    _ => NumericDomain::Other,
                }
            }
            Expr::IsNull { expr, .. } => {
                self.expression(expr, scope, context)?;
                NumericDomain::Other
            }
            Expr::TypeAnnotation { expr, ty } | Expr::PatternBinding { expr, ty } => {
                let domain = self.expression(expr, scope, context)?;
                match (ty.base(), domain) {
                    (Type::Decimal, NumericDomain::Decimal(_) | NumericDomain::UnknownDecimal)
                    | (Type::Int, NumericDomain::Integer { .. } | NumericDomain::UnknownInteger)
                    | (Type::Float, NumericDomain::Float) => domain,
                    _ => NumericDomain::from_type(ty),
                }
            }
            Expr::FieldAccess { expr, ty, .. } => {
                let domain = self.expression(expr, scope, context)?;
                if NumericDomain::from_type(ty).decimal() && domain.decimal() {
                    domain
                } else {
                    NumericDomain::from_type(ty)
                }
            }
            Expr::Construct { fields, .. } => {
                for (_, value) in fields {
                    self.expression(value, scope, context)?;
                }
                NumericDomain::Other
            }
            Expr::IfCase { arms, else_expr } => {
                let mut domain = self.expression(else_expr, scope, context)?;
                for (condition, value) in arms {
                    self.expression(condition, scope, context)?;
                    domain = domain.common(self.expression(value, scope, context)?);
                }
                domain
            }
            Expr::Case {
                subject,
                arms,
                invalid,
            } => {
                self.expression(subject, scope, context)?;
                if let Some(invalid) = invalid {
                    self.expression(invalid, scope, context)?;
                }
                let mut domain = None;
                for arm in arms {
                    if let Some(guard) = &arm.guard {
                        self.expression(guard, scope, context)?;
                    }
                    let value = self.expression(&arm.value, scope, context)?;
                    domain = Some(
                        domain.map_or(value, |previous: NumericDomain| previous.common(value)),
                    );
                }
                domain.unwrap_or(NumericDomain::Other)
            }
        };
        self.decimal(domain, context, expr)?;
        Ok(domain)
    }

    fn checked_sum(&self, context: &str, expr: &Expr) -> ContractResult<()> {
        if !self.capabilities.checked_integer_sum {
            return Err(self.error(ContractCode::AggregateSemantics, context, expr,
                "sum(Int) -> Int?: checked signed-128 accumulation followed by a checked signed-64 result",
                "this adapter does not provide the required accumulator width and checked result conversion",
                "implement the checked integer SUM lowering; do not inherit the engine's native aggregate width or silently switch to Float"));
        }
        Ok(())
    }

    fn integer(&self, domain: NumericDomain, context: &str, expr: &Expr) -> ContractResult<()> {
        if matches!(
            domain,
            NumericDomain::Integer { .. } | NumericDomain::UnknownInteger
        ) && self.capabilities.integer_arithmetic != IntegerArithmetic::Checked
        {
            return Err(self.error(ContractCode::IntegerSemantics, context, expr, "exact integer arithmetic with overflow errors, never implicit Float promotion", format!("native integer arithmetic is {:?}", self.capabilities.integer_arithmetic), "use a checked-integer adapter; if approximation is intended, explicitly convert operands with to_float(...)"));
        }
        Ok(())
    }

    fn relation(&self, plan: &Relation) -> ContractResult<Scope> {
        match plan {
            Relation::Scan { table, schema, .. } => {
                let mut scope = Scope::new();
                for field in schema {
                    let key = (field.relation.clone(), field.name.clone());
                    let domain = self
                        .catalog
                        .get(self.query, &field.relation, &field.name)
                        .copied()
                        .unwrap_or_else(|| NumericDomain::from_type(&field.ty));
                    self.decimal(
                        domain,
                        &format!("table `{table}`, column `{}`", field.name),
                        &Expr::Column {
                            relation: field.relation.clone(),
                            name: field.name.clone(),
                        },
                    )?;
                    scope.insert(key, domain);
                }
                Ok(scope)
            }
            Relation::Project {
                input,
                columns,
                schema,
            } => {
                let scope = self.relation(input)?;
                self.outputs(columns, schema, &scope, "select")
            }
            Relation::Aggregate {
                input,
                keys,
                aggregates,
                schema,
            } => {
                let scope = self.relation(input)?;
                let columns = keys.iter().chain(aggregates).cloned().collect::<Vec<_>>();
                self.outputs(&columns, schema, &scope, "aggregate")
            }
            Relation::Join {
                left,
                right,
                condition,
                schema,
                ..
            } => {
                let mut scope = self.relation(left)?;
                scope.extend(self.relation(right)?);
                self.expression(condition, &scope, "join condition")?;
                Ok(self.preserve(schema, &scope))
            }
            Relation::Filter {
                input,
                predicate,
                schema,
            }
            | Relation::Assert {
                input,
                predicate,
                schema,
                ..
            } => {
                let scope = self.relation(input)?;
                let context = if matches!(plan, Relation::Assert { .. }) {
                    "assert predicate"
                } else {
                    "filter predicate"
                };
                self.expression(predicate, &scope, context)?;
                Ok(self.preserve(schema, &scope))
            }
            Relation::Sort {
                input,
                keys,
                schema,
            } => {
                let scope = self.relation(input)?;
                for key in keys {
                    self.expression(&key.expr, &scope, "sort key")?;
                }
                Ok(self.preserve(schema, &scope))
            }
            Relation::Limit { input, schema, .. } | Relation::Distinct { input, schema } => {
                let scope = self.relation(input)?;
                Ok(self.preserve(schema, &scope))
            }
        }
    }

    fn outputs(
        &self,
        columns: &[ir::NamedExpr],
        schema: &[ir::Field],
        scope: &Scope,
        operator: &str,
    ) -> ContractResult<Scope> {
        let mut result = Scope::new();
        for (column, field) in columns.iter().zip(schema) {
            let domain = self.expression(
                &column.expr,
                scope,
                &format!("{operator} output `{}`", column.name),
            )?;
            result.insert((field.relation.clone(), field.name.clone()), domain);
        }
        Ok(result)
    }

    fn preserve(&self, schema: &[ir::Field], scope: &Scope) -> Scope {
        schema
            .iter()
            .map(|field| {
                let key = (field.relation.clone(), field.name.clone());
                let domain = scope
                    .get(&key)
                    .copied()
                    .unwrap_or_else(|| NumericDomain::from_type(&field.ty));
                (key, domain)
            })
            .collect()
    }
}

/// Logical expression spelling for diagnostics; never dialect-specific SQL.
fn describe(expr: &Expr) -> String {
    match expr {
        Expr::Parameter(p) => p.name.clone(),
        Expr::NumericCast { expr, .. } => describe(expr),
        Expr::CheckedIntSum { expr } => format!("sum({})", describe(expr)),
        Expr::Column { relation, name } => format!("{relation}.{name}"),
        Expr::Literal(Literal::Int(value)) => value.to_string(),
        Expr::Literal(Literal::Decimal(value) | Literal::Float(value)) => value.clone(),
        Expr::Literal(value) => format!("{value:?}"),
        Expr::Binary { op, left, right } => format!(
            "({} {} {})",
            describe(left),
            match op {
                BinaryOp::Add => "+",
                BinaryOp::Sub => "-",
                BinaryOp::Mul => "*",
                BinaryOp::Div => "/",
                BinaryOp::Eq => "==",
                BinaryOp::NotEq => "!=",
                BinaryOp::Lt => "<",
                BinaryOp::Lte => "<=",
                BinaryOp::Gt => ">",
                BinaryOp::Gte => ">=",
                BinaryOp::And => "and",
                BinaryOp::Or => "or",
            },
            describe(right)
        ),
        Expr::Unary { op, expr } => format!(
            "({} {})",
            match op {
                ir::UnaryOp::Not => "not",
                ir::UnaryOp::Plus => "+",
                ir::UnaryOp::Minus => "-",
            },
            describe(expr)
        ),
        Expr::Call { function, args } => format!(
            "{}({})",
            function,
            args.iter().map(describe).collect::<Vec<_>>().join(", ")
        ),
        Expr::TypeAnnotation { expr, .. } | Expr::PatternBinding { expr, .. } => describe(expr),
        Expr::FieldAccess { expr, field, .. } => format!("{}.{}", describe(expr), field),
        Expr::IsNull { expr, negated } => format!(
            "{} {} null",
            describe(expr),
            if *negated { "!=" } else { "==" }
        ),
        Expr::IfCase { .. } => "if ... then ... else ...".into(),
        Expr::Case { subject, .. } => format!("match {} {{ ... }}", describe(subject)),
        Expr::Construct { variant, .. } => format!("{variant} {{ ... }}"),
    }
}
