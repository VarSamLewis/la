//! Bounded scalar evaluation shared by constant folding and native example tests.

use std::{collections::HashMap, fmt};

use crate::{ast, ir};

pub const DEFAULT_FUEL: usize = 10_000;
const MAX_CALL_DEPTH: usize = 64;

#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Int(i64),
    Bool(bool),
    String(String),
    // Preserve exact literal text for the compiler's existing constant folding.
    // Arithmetic on these types is not yet supported by the evaluator.
    Decimal(String),
    Float(String),
}

impl Value {
    fn ty(&self) -> ir::Type {
        match self {
            Self::Int(_) => ir::Type::Int,
            Self::Bool(_) => ir::Type::Bool,
            Self::String(_) => ir::Type::String,
            Self::Decimal(_) => ir::Type::Decimal,
            Self::Float(_) => ir::Type::Float,
        }
    }

    fn into_expr(self) -> ast::Expr {
        match self {
            Self::Int(v) => ast::Expr::Int(v),
            Self::Bool(v) => ast::Expr::Bool(v),
            Self::String(v) => ast::Expr::String(v),
            Self::Decimal(v) => ast::Expr::Decimal(v),
            Self::Float(v) => ast::Expr::Float(v),
        }
    }
}

impl fmt::Display for Value {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Int(v) => write!(f, "{v}"),
            Self::Bool(v) => write!(f, "{v}"),
            Self::String(v) => write!(f, "{v:?}"),
            Self::Decimal(v) | Self::Float(v) => f.write_str(v),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EvalError {
    Unsupported(String),
    Type(String),
    Overflow,
    Limit,
}

impl fmt::Display for EvalError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unsupported(message) | Self::Type(message) => f.write_str(message),
            Self::Overflow => f.write_str("constant integer overflow"),
            Self::Limit => write!(
                f,
                "scalar evaluation limit exceeded ({DEFAULT_FUEL} steps or {MAX_CALL_DEPTH} nested calls)"
            ),
        }
    }
}

impl std::error::Error for EvalError {}

/// One budget is shared by all statements in a test, including diagnostic values.
pub struct Evaluator<'a> {
    functions: &'a HashMap<String, ast::FunctionDecl>,
    fuel: usize,
    depth: usize,
}

impl<'a> Evaluator<'a> {
    pub fn new(functions: &'a HashMap<String, ast::FunctionDecl>) -> Self {
        Self {
            functions,
            fuel: DEFAULT_FUEL,
            depth: 0,
        }
    }

    pub fn evaluate(
        &mut self,
        expr: &ast::Expr,
        env: &HashMap<String, Value>,
    ) -> Result<Value, EvalError> {
        use ast::{Expr as E, UnaryOp as U};
        self.step()?;
        match expr {
            E::Int(v) => Ok(Value::Int(*v)),
            E::Bool(v) => Ok(Value::Bool(*v)),
            E::String(v) => Ok(Value::String(v.clone())),
            E::Decimal(v) => Ok(Value::Decimal(v.clone())),
            E::Float(v) => Ok(Value::Float(v.clone())),
            E::Ident(name) => env
                .get(name)
                .cloned()
                .ok_or_else(|| EvalError::Unsupported(format!("no scalar value for `{name}`"))),
            E::If {
                condition,
                then_branch,
                else_branch,
            } => match self.evaluate(condition, env)? {
                Value::Bool(true) => self.evaluate(then_branch, env),
                Value::Bool(false) => self.evaluate(else_branch, env),
                _ => Err(EvalError::Type("if condition must have type Bool".into())),
            },
            E::Unary { op, expr } => match (op, self.evaluate(expr, env)?) {
                (U::Not, Value::Bool(v)) => Ok(Value::Bool(!v)),
                (U::Plus, Value::Int(v)) => Ok(Value::Int(v)),
                (U::Minus, Value::Int(v)) => {
                    v.checked_neg().map(Value::Int).ok_or(EvalError::Overflow)
                }
                _ => Err(EvalError::Unsupported(
                    "unsupported scalar unary operation".into(),
                )),
            },
            E::Binary { left, op, right } => {
                let left = self.evaluate(left, env)?;
                let right = self.evaluate(right, env)?;
                binary(op, left, right)
            }
            E::Call { name, args } => {
                if !self.functions.contains_key(name) {
                    return Err(EvalError::Unsupported(format!(
                        "function `{name}` is not supported by the scalar evaluator"
                    )));
                }
                let values = args
                    .iter()
                    .map(|arg| self.evaluate(arg, env))
                    .collect::<Result<Vec<_>, _>>()?;
                self.call(name, values)
            }
            _ => Err(EvalError::Unsupported(
                "expression is not supported by the scalar evaluator".into(),
            )),
        }
    }

    pub(crate) fn step(&mut self) -> Result<(), EvalError> {
        if self.fuel == 0 {
            return Err(EvalError::Limit);
        }
        self.fuel -= 1;
        Ok(())
    }

    fn call(&mut self, name: &str, values: Vec<Value>) -> Result<Value, EvalError> {
        let function = self.functions.get(name).ok_or_else(|| {
            EvalError::Unsupported(format!(
                "function `{name}` is not supported by the scalar evaluator"
            ))
        })?;
        if function.params.len() != values.len() {
            return Err(EvalError::Type(format!(
                "function `{name}` expects {} argument(s), got {}",
                function.params.len(),
                values.len()
            )));
        }
        let mut local = HashMap::new();
        for (param, value) in function.params.iter().zip(values) {
            if let Some(expected) = ir::Type::from_name(&param.ty.name)
                && !expected.accepts(&value.ty())
            {
                return Err(EvalError::Type(format!(
                    "function argument expects {expected:?}, got {:?}",
                    value.ty()
                )));
            }
            local.insert(param.name.clone(), value);
        }
        if self.depth >= MAX_CALL_DEPTH {
            return Err(EvalError::Limit);
        }
        self.depth += 1;
        let result = self.evaluate(&function.body, &local);
        self.depth -= 1;
        result
    }
}

pub(crate) fn binary(op: &ast::BinaryOp, left: Value, right: Value) -> Result<Value, EvalError> {
    use ast::BinaryOp as B;
    let result = match (left, right) {
        (Value::Int(a), Value::Int(b)) => match op {
            B::Add => Value::Int(a.checked_add(b).ok_or(EvalError::Overflow)?),
            B::Sub => Value::Int(a.checked_sub(b).ok_or(EvalError::Overflow)?),
            B::Mul => Value::Int(a.checked_mul(b).ok_or(EvalError::Overflow)?),
            // Existing compiler behavior: Int division produces binary64.
            B::Div => Value::Float(((a as f64) / (b as f64)).to_string()),
            B::Eq => Value::Bool(a == b),
            B::NotEq => Value::Bool(a != b),
            B::Lt => Value::Bool(a < b),
            B::Lte => Value::Bool(a <= b),
            B::Gt => Value::Bool(a > b),
            B::Gte => Value::Bool(a >= b),
            _ => {
                return Err(EvalError::Unsupported(
                    "unsupported integer operation".into(),
                ));
            }
        },
        (Value::Bool(a), Value::Bool(b)) => match op {
            B::And => Value::Bool(a && b),
            B::Or => Value::Bool(a || b),
            B::Eq => Value::Bool(a == b),
            B::NotEq => Value::Bool(a != b),
            B::Lt => Value::Bool(!a && b),
            B::Lte => Value::Bool(!a || b),
            B::Gt => Value::Bool(a && !b),
            B::Gte => Value::Bool(a || !b),
            _ => {
                return Err(EvalError::Unsupported(
                    "unsupported Boolean comparison".into(),
                ));
            }
        },
        (Value::String(a), Value::String(b)) => match op {
            B::Eq => Value::Bool(a == b),
            B::NotEq => Value::Bool(a != b),
            B::Lt => Value::Bool(a < b),
            B::Lte => Value::Bool(a <= b),
            B::Gt => Value::Bool(a > b),
            B::Gte => Value::Bool(a >= b),
            _ => {
                return Err(EvalError::Unsupported(
                    "unsupported string comparison".into(),
                ));
            }
        },
        _ => return Err(EvalError::Unsupported("unsupported scalar operands".into())),
    };
    Ok(result)
}

/// Best-effort constant folding. Unsupported expressions remain for SQL lowering;
/// overflow and resource limits remain errors. Native tests never use this fallback.
pub(crate) fn constant_function(
    name: &str,
    args: &[ast::Expr],
    functions: &HashMap<String, ast::FunctionDecl>,
) -> Result<Option<ast::Expr>, String> {
    let expr = ast::Expr::Call {
        name: name.to_string(),
        args: args.to_vec(),
    };
    match Evaluator::new(functions).evaluate(&expr, &HashMap::new()) {
        Ok(value) => Ok(Some(value.into_expr())),
        Err(EvalError::Unsupported(_)) => Ok(None),
        Err(error) => Err(error.to_string()),
    }
}
