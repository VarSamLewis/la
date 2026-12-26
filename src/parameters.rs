//! Typed query parameters. Values are validated separately from compilation.
use std::collections::{BTreeMap, HashMap, HashSet};

use crate::{ast, ir};

/// Stable identity and binding contract for an external scalar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Parameter {
    pub name: String,
    pub ty: ir::Type,
    pub decimal: Option<(u8, u8)>,
}

impl Parameter {
    pub fn placeholder(&self) -> String {
        // DuckDB parameter names are case-insensitive. Escape uppercase bytes
        // and underscores injectively so La's case-sensitive identities survive.
        let encoded = self
            .name
            .bytes()
            .map(|b| {
                if b.is_ascii_lowercase() || b.is_ascii_digit() {
                    char::from(b).to_string()
                } else {
                    format!("_{b:02x}")
                }
            })
            .collect::<String>();
        format!("$la_{encoded}")
    }

    pub fn sql_type(&self) -> Result<String, String> {
        Ok(match self.ty.base() {
            ir::Type::Int => "BIGINT".into(),
            ir::Type::Float => "DOUBLE".into(),
            ir::Type::Bool => "BOOLEAN".into(),
            ir::Type::String => "VARCHAR".into(),
            ir::Type::Decimal => {
                let (p, s) = self
                    .decimal
                    .ok_or("Decimal parameter requires precision and scale")?;
                if p == 0 || p > 38 || s > p {
                    return Err(
                        "Decimal parameters require 1 <= precision <= 38 and scale <= precision"
                            .into(),
                    );
                }
                format!("DECIMAL({p},{s})")
            }
            _ => return Err("external parameters support only built-in scalar types".into()),
        })
    }

    pub fn validate(&self) -> Result<(), String> {
        if self.name.is_empty()
            || self.name == "null"
            || !self
                .name
                .bytes()
                .enumerate()
                .all(|(i, b)| b == b'_' || b.is_ascii_alphabetic() || (i > 0 && b.is_ascii_digit()))
        {
            return Err("invalid external parameter name".into());
        }
        if self.ty.base() != &ir::Type::Decimal && self.decimal.is_some() {
            return Err("precision/scale are only supported for Decimal parameters".into());
        }
        self.sql_type().map(|_| ())
    }

    pub fn type_label(&self) -> String {
        let base = if let Some((p, s)) = self.decimal {
            format!("Decimal({p},{s})")
        } else {
            self.ty.as_str().to_string()
        };
        format!("{base}{}", if self.ty.is_nullable() { "?" } else { "" })
    }

    fn parse_value(&self, text: &str) -> Result<Value, String> {
        let invalid = || {
            format!(
                "parameter `{}` expects {} (value omitted)",
                self.name,
                self.type_label()
            )
        };
        if text == "null" {
            return if self.ty.is_nullable() {
                Ok(Value::Null)
            } else {
                Err(invalid())
            };
        }
        let value = match self.ty.base() {
            ir::Type::Int => Value::Int(text.parse::<i64>().map_err(|_| invalid())?),
            ir::Type::Float => Value::Float(
                text.parse::<f64>()
                    .or_else(|_| text.strip_suffix('f').unwrap_or(text).parse::<f64>())
                    .map_err(|_| invalid())?,
            ),
            ir::Type::Bool => Value::Bool(match text {
                "true" => true,
                "false" => false,
                _ => return Err(invalid()),
            }),
            ir::Type::String => {
                // Use La's existing string grammar, not a second escape decoder.
                let file = crate::parse_file(text).map_err(|_| invalid())?;
                let [ast::Item::Expr(ast::Expr::String(value))] = file.items.as_slice() else {
                    return Err(invalid());
                };
                Value::String(value.clone())
            }
            ir::Type::Decimal => {
                let (p, s) = self.decimal.ok_or_else(invalid)?;
                let unsigned = text
                    .strip_prefix('-')
                    .or_else(|| text.strip_prefix('+'))
                    .unwrap_or(text);
                let (whole, fraction) = unsigned.split_once('.').unwrap_or((unsigned, ""));
                if whole.is_empty()
                    || !whole.bytes().all(|b| b.is_ascii_digit())
                    || !fraction.bytes().all(|b| b.is_ascii_digit())
                    || unsigned.ends_with('.')
                {
                    return Err(invalid());
                }
                let significant_whole = whole.trim_start_matches('0');
                let significant_fraction = fraction.trim_end_matches('0');
                if significant_whole.len() > usize::from(p - s)
                    || significant_fraction.len() > usize::from(s)
                {
                    return Err(invalid());
                }
                Value::Decimal(text.to_string())
            }
            _ => return Err(invalid()),
        };
        Ok(value)
    }

    fn check_value(&self, value: &Value) -> Result<(), String> {
        self.validate()?;
        let valid = match (value, self.ty.base()) {
            (Value::Null, _) => self.ty.is_nullable(),
            (Value::Int(_), ir::Type::Int)
            | (Value::Float(_), ir::Type::Float)
            | (Value::Bool(_), ir::Type::Bool)
            | (Value::String(_), ir::Type::String) => true,
            (Value::Decimal(text), ir::Type::Decimal) => {
                matches!(self.parse_value(text), Ok(Value::Decimal(_)))
            }
            _ => false,
        };
        if valid {
            Ok(())
        } else {
            Err(format!(
                "parameter `{}` expects {} (value omitted)",
                self.name,
                self.type_label()
            ))
        }
    }
}

/// Validated values; Decimal is kept as exact text, never binary floating point.
#[derive(Clone, PartialEq)]
pub enum Value {
    Null,
    Int(i64),
    Float(f64),
    Bool(bool),
    String(String),
    Decimal(String),
}

/// Values intentionally have no Debug implementation to avoid accidental logging.
pub struct Bindings {
    values: HashMap<String, Value>,
}

impl Bindings {
    /// Validate all supplied names and all query requirements before execution.
    /// Declared but unused parameters may be omitted.
    pub fn parse(
        declarations: &[Parameter],
        queries: &[CompiledQuery],
        supplied: &[(String, String)],
    ) -> Result<Self, String> {
        let mut values = Vec::new();
        for (name, text) in supplied {
            let parameter = declarations
                .iter()
                .find(|p| p.name == *name)
                .ok_or_else(|| format!("unknown parameter `{name}`"))?;
            parameter.validate()?;
            values.push((name.clone(), parameter.parse_value(text)?));
        }
        Self::from_values(declarations, queries, values)
    }

    /// Bind native application values without La source or CLI literal encoding.
    /// Decimal values still use exact text; no approximate numeric coercion occurs.
    pub fn from_values(
        declarations: &[Parameter],
        queries: &[CompiledQuery],
        supplied: impl IntoIterator<Item = (String, Value)>,
    ) -> Result<Self, String> {
        let mut values = HashMap::new();
        for (name, value) in supplied {
            if values.contains_key(&name) {
                return Err(format!("duplicate parameter value `{name}`"));
            }
            let parameter = declarations
                .iter()
                .find(|p| p.name == name)
                .ok_or_else(|| format!("unknown parameter `{name}`"))?;
            parameter.check_value(&value)?;
            values.insert(name, value);
        }
        let bindings = Self { values };
        for query in queries {
            bindings.check(query)?;
        }
        Ok(bindings)
    }

    pub fn get(&self, name: &str) -> Option<&Value> {
        self.values.get(name)
    }

    pub fn check(&self, query: &CompiledQuery) -> Result<(), String> {
        for p in &query.parameters {
            p.validate()?;
            let value = self
                .values
                .get(&p.name)
                .ok_or_else(|| format!("missing parameter `{}` ({})", p.name, p.type_label()))?;
            p.check_value(value)?;
        }
        Ok(())
    }
}

/// A SQL template and its value-free binding manifest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompiledQuery {
    /// Complete SQL, including transactional preflight checks when asserted.
    pub sql: String,
    pub parameters: Vec<Parameter>,
    pub assertions: Vec<AssertionQuery>,
    pub(crate) result_sql: Option<String>,
}

/// A standalone assertion preflight. Its parameters are bound independently.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssertionQuery {
    pub sql: String,
    pub parameters: Vec<Parameter>,
    pub message: String,
}

impl CompiledQuery {
    pub fn from_plan(sql: String, plan: &ir::Relation) -> Result<Self, String> {
        if plan.has_assertions() {
            return Err("asserted plans require an assertion-aware compiler; use sql::compile_query for DuckDB".into());
        }
        let mut parameters = Vec::new();
        plan.visit_exprs(&mut |expr| {
            if let ir::Expr::Parameter(p) = expr {
                parameters.push(p.clone());
            }
        });
        Self::new(sql, parameters)
    }

    pub fn new(
        sql: String,
        referenced: impl IntoIterator<Item = Parameter>,
    ) -> Result<Self, String> {
        let mut parameters = BTreeMap::new();
        for p in referenced {
            p.validate()?;
            if let Some(previous) = parameters.insert(p.name.clone(), p.clone())
                && previous != p
            {
                return Err(format!("inconsistent parameter type for `{}`", p.name));
            }
        }
        Ok(Self {
            sql,
            parameters: parameters.into_values().collect(),
            assertions: Vec::new(),
            result_sql: None,
        })
    }

    pub(crate) fn with_assertions(
        mut self,
        assertions: Vec<AssertionQuery>,
    ) -> Result<Self, String> {
        if assertions.is_empty() {
            return Ok(self);
        }
        self.parameters = Self::new(
            String::new(),
            self.parameters.into_iter().chain(
                assertions
                    .iter()
                    .flat_map(|assertion| assertion.parameters.iter().cloned()),
            ),
        )?
        .parameters;
        let mut script = String::from("BEGIN TRANSACTION;\n\n");
        for assertion in &assertions {
            script.push_str(&assertion.sql);
            script.push_str("\n\n");
        }
        script.push_str(&self.sql);
        script.push_str("\n\nCOMMIT;");
        self.result_sql = Some(self.sql);
        self.sql = script;
        self.assertions = assertions;
        Ok(self)
    }

    /// Final SELECT only. Execute the assertion preflights first, in the same snapshot.
    pub fn result_sql(&self) -> &str {
        self.result_sql.as_deref().unwrap_or(&self.sql)
    }

    /// Human-readable manifest, with driver names rather than positional guesses.
    pub fn manifest(&self) -> String {
        self.parameters
            .iter()
            .map(|p| format!("{}\t{}\t{}\n", p.placeholder(), p.name, p.type_label()))
            .collect()
    }
}

pub fn declarations(file: &ast::File) -> Result<Vec<Parameter>, String> {
    let aliases = file
        .items
        .iter()
        .filter_map(|item| match item {
            ast::Item::TypeDecl(ast::TypeDecl {
                name,
                body: ast::TypeDeclBody::Alias(ty),
            }) => Some((name.as_str(), ty.name.as_str())),
            _ => None,
        })
        .collect::<HashMap<_, _>>();
    let mut parameters = Vec::new();
    for item in &file.items {
        if let ast::Item::Parameter(decl) = item {
            let mut name = decl.ty.name.as_str();
            let mut nullable = false;
            let mut seen = HashSet::new();
            loop {
                nullable |= name.ends_with('?');
                name = name.trim_end_matches('?');
                if !seen.insert(name) {
                    return Err(format!("cyclic parameter type alias `{name}`"));
                }
                match aliases.get(name) {
                    Some(target) => name = target,
                    None => break,
                }
            }
            let ty = ir::Type::from_name(name)
                .ok_or_else(|| format!("unsupported external parameter type `{}`", decl.ty.name))?;
            let decimal = if ty == ir::Type::Decimal {
                Some(decl.decimal.unwrap_or((38, 18)))
            } else {
                decl.decimal
            };
            let parameter = Parameter {
                name: decl.name.clone(),
                ty: if nullable { ty.nullable() } else { ty },
                decimal,
            };
            parameter.validate()?;
            if parameters.iter().any(|p: &Parameter| p.name == decl.name)
                || file.items.iter().any(|item| match item {
                    ast::Item::Let(b) => b.name == decl.name,
                    ast::Item::Function(f) => f.name == decl.name,
                    ast::Item::TypeDecl(ast::TypeDecl {
                        body: ast::TypeDeclBody::Enum(variants),
                        ..
                    }) => variants.iter().any(|v| v.name == decl.name),
                    _ => false,
                })
            {
                return Err(format!("duplicate value declaration `{}`", decl.name));
            }
            parameters.push(parameter);
        }
    }
    Ok(parameters)
}

pub fn assignment(text: &str) -> Result<(String, String), String> {
    let (name, value) = text
        .split_once('=')
        .ok_or("expected parameter assignment name=value")?;
    if name.is_empty() || value.is_empty() {
        return Err("expected parameter assignment name=value".into());
    }
    Ok((name.to_string(), value.to_string()))
}
