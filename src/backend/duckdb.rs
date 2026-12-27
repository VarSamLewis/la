//! DuckDB backend implemented with the Rust DuckDB driver.
//!
//! Keeping the driver here (rather than shelling out to the `duckdb` CLI)
//! makes execution portable and leaves the compiler's backend boundary ready
//! for additional SQL engines.

use duckdb::Connection;
use duckdb::types::ValueRef;

use super::table::render_table;
use crate::{backend::Backend, ir};

/// DuckDB backend connected to a database path (`:memory:` is supported).
pub struct DuckDbBackend {
    connection: Connection,
    database: String,
    native_adts: bool,
}

impl DuckDbBackend {
    fn select(
        &self,
        sql: &str,
        bindings: Option<(
            &crate::parameters::Bindings,
            &[crate::parameters::Parameter],
        )>,
    ) -> Result<String, String> {
        self.select_checked(sql, bindings, None)
    }

    fn select_checked(
        &self,
        sql: &str,
        bindings: Option<(
            &crate::parameters::Bindings,
            &[crate::parameters::Parameter],
        )>,
        assertion: Option<&str>,
    ) -> Result<String, String> {
        let (headers, rows) =
            self.select_map(sql, bindings, assertion, |_, value| Ok(format_value(value)))?;
        Ok(render_table(
            &headers.iter().map(String::as_str).collect::<Vec<_>>(),
            &rows,
        ))
    }

    fn select_map<T>(
        &self,
        sql: &str,
        bindings: Option<(
            &crate::parameters::Bindings,
            &[crate::parameters::Parameter],
        )>,
        assertion: Option<&str>,
        convert: impl Fn(usize, ValueRef<'_>) -> Result<T, duckdb::Error>,
    ) -> Result<(Vec<String>, Vec<Vec<T>>), String> {
        let failure = |err: duckdb::Error| {
            if let Some(message) = assertion {
                let expected = format!("assertion failed: {message}");
                if let duckdb::Error::DuckDBFailure(_, Some(detail)) = &err
                    && detail
                        .strip_prefix("Invalid Input Error: ")
                        .unwrap_or(detail)
                        == expected
                {
                    return expected;
                }
                // A predicate can itself error (e.g. overflow). Do not present
                // that as a false predicate, or expose bound values in diagnostics.
                let detail = if bindings.is_some() {
                    "query failed (bound values omitted)".to_string()
                } else {
                    err.to_string()
                };
                return format!("assertion evaluation failed ({message}): {detail}");
            }
            if bindings.is_some() {
                "DuckDB parameterized query failed (bound values omitted)".to_string()
            } else {
                format!("DuckDB query failed: {err}")
            }
        };
        let mut statement = self.connection.prepare(sql).map_err(|err| {
            if assertion.is_some() {
                failure(err)
            } else {
                format!("DuckDB query preparation failed: {err}")
            }
        })?;
        let mut values = Vec::new();
        for index in 1..=statement.parameter_count() {
            let name = statement
                .parameter_name(index)
                .map_err(|_| "could not resolve DuckDB parameter name")?;
            let (bindings, parameters) =
                bindings.ok_or("SQL parameters require a compiled query and bindings")?;
            let parameter = parameters
                .iter()
                .find(|p| p.placeholder().strip_prefix('$') == Some(name.as_str()))
                .ok_or("unexpected SQL parameter")?;
            let value = bindings
                .get(&parameter.name)
                .ok_or_else(|| format!("missing parameter `{}`", parameter.name))?;
            use crate::parameters::Value;
            use duckdb::types::Value as D;
            values.push(match value {
                Value::Null => D::Null,
                Value::Int(v) => D::BigInt(*v),
                Value::Float(v) => D::Double(*v),
                Value::Bool(v) => D::Boolean(*v),
                Value::String(v) | Value::Decimal(v) => D::Text(v.clone()),
            });
        }
        let mut rows = statement
            .query(duckdb::params_from_iter(values.iter()))
            .map_err(failure)?;
        let statement = rows.as_ref().ok_or("DuckDB result statement unavailable")?;
        let count = statement.column_count();
        let headers = statement.column_names();
        let mut result_rows = Vec::new();
        while let Some(row) = rows.next().map_err(failure)? {
            let values = (0..count)
                .map(|index| row.get_ref(index).and_then(|value| convert(index, value)))
                .collect::<Result<Vec<_>, _>>()
                .map_err(failure)?;
            result_rows.push(values);
        }
        Ok((headers, result_rows))
    }

    fn with_query<T>(
        &self,
        query: &crate::parameters::CompiledQuery,
        bindings: &crate::parameters::Bindings,
        execute: impl FnOnce() -> Result<T, String>,
    ) -> Result<T, String> {
        bindings.check(query)?;
        let asserted = !query.assertions.is_empty();
        if asserted {
            self.connection.execute_batch("BEGIN TRANSACTION").map_err(|error| {
                format!("could not begin assertion validation transaction (asserted queries require no active transaction): {error}")
            })?;
        }
        let result = (|| {
            for assertion in &query.assertions {
                let bound = (!assertion.parameters.is_empty())
                    .then_some((bindings, assertion.parameters.as_slice()));
                self.select_checked(&assertion.sql, bound, Some(&assertion.message))?;
            }
            execute()
        })();
        if !asserted {
            return result;
        }
        match result {
            Ok(output) => {
                if let Err(error) = self.connection.execute_batch("COMMIT") {
                    let _ = self.connection.execute_batch("ROLLBACK");
                    return Err(format!(
                        "could not commit assertion validation transaction: {error}"
                    ));
                }
                Ok(output)
            }
            Err(error) => match self.connection.execute_batch("ROLLBACK") {
                Ok(()) => Err(error),
                Err(rollback) => Err(format!("{error}; rollback failed: {rollback}")),
            },
        }
    }
    pub fn open(path: &str) -> Result<Self, String> {
        let connection = Connection::open(path)
            .map_err(|err| format!("could not open DuckDB database `{path}`: {err}"))?;
        Ok(Self {
            connection,
            database: path.to_string(),
            native_adts: false,
        })
    }

    pub fn open_with_native_adts(path: &str) -> Result<Self, String> {
        let mut backend = Self::open(path)?;
        backend.native_adts = true;
        Ok(backend)
    }

    fn table_columns(&self, table: &str) -> Result<Vec<(String, String)>, String> {
        let mut statement = self.connection.prepare(
            "SELECT column_name, data_type FROM information_schema.columns WHERE upper(table_name) = upper(?) ORDER BY ordinal_position"
        ).map_err(|err| format!("DuckDB catalog query preparation failed: {err}"))?;
        statement
            .query_map([table], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })
            .map_err(|err| format!("DuckDB catalog query failed: {err}"))?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|err| format!("DuckDB catalog result failed: {err}"))
    }
}

/// Replace flattened ADT columns in a logical plan with a DuckDB STRUCT column
/// layout. Native mode is opt-in and requires the table catalog to already use
/// the corresponding STRUCT columns; it never changes the database schema.
pub fn optimize_native_adt_plans(
    path: &str,
    plans: &[ir::Relation],
) -> Result<Vec<ir::Relation>, String> {
    let backend = DuckDbBackend::open_with_native_adts(path)?;
    plans
        .iter()
        .map(|plan| backend.optimize_plan(plan))
        .collect()
}

/// Opportunistically use native DuckDB STRUCT columns when they are already
/// present and compatible. Incompatible or absent native schemas retain the
/// portable flattened plan.
pub fn optimize_adt_plans(path: &str, plans: &[ir::Relation]) -> Result<Vec<ir::Relation>, String> {
    let backend = DuckDbBackend::open(path)?;
    plans
        .iter()
        .map(|plan| backend.optimize_plan(plan))
        .collect()
}

fn optimize_native_adt_plans_with_backend(
    backend: &DuckDbBackend,
    plans: &[ir::Relation],
) -> Result<Vec<ir::Relation>, String> {
    let mut rewrites = Vec::<ColumnRewrite>::new();
    let mut selected_groups = Vec::<NativeGroupRewrite>::new();
    for plan in plans {
        for scan in collect_scans(plan) {
            let groups = native_adt_groups(&scan.schema);
            if groups.is_empty() {
                continue;
            }
            let columns = backend.table_columns(&scan.table)?;
            for group in &groups {
                let actual = columns
                    .iter()
                    .find(|(name, _)| name.eq_ignore_ascii_case(&group.prefix));
                let compatible = actual.is_some_and(|(_, data_type)| {
                    struct_type_compatible(&group.prefix, &group.fields, data_type)
                });
                if !compatible {
                    if backend.native_adts {
                        let found = actual.map(|(_, ty)| ty.as_str()).unwrap_or("missing");
                        return Err(format!(
                            "native ADT column `{}.{}` is incompatible with La's flattened ADT `{}`; expected STRUCT fields [{}], found `{}`",
                            scan.table,
                            group.prefix,
                            group.adt_name,
                            expected_struct_fields(&group.prefix, &group.fields),
                            found
                        ));
                    }
                    continue;
                }
                selected_groups.push(NativeGroupRewrite {
                    relation: scan.alias.clone(),
                    group: group.clone(),
                });
                for field in &group.fields {
                    let suffix = relative_field_name(&group.prefix, field);
                    rewrites.push(ColumnRewrite {
                        relation: field.relation.clone(),
                        old_name: field.name.clone(),
                        new_name: format!("{}.{}", group.prefix, suffix),
                    });
                }
            }
        }
    }
    let mut optimized = plans.to_vec();
    for plan in &mut optimized {
        optimize_relation(plan, &rewrites, &selected_groups);
    }
    Ok(optimized)
}

#[derive(Clone)]
struct NativeAdt {
    prefix: String,
    adt_name: String,
    fields: Vec<ir::Field>,
}

struct ColumnRewrite {
    relation: String,
    old_name: String,
    new_name: String,
}

struct NativeGroupRewrite {
    relation: String,
    group: NativeAdt,
}

fn native_adt_groups(schema: &[ir::Field]) -> Vec<NativeAdt> {
    let tags = schema
        .iter()
        .filter_map(|field| {
            let ir::Type::Enum(adt_name) = field.ty.base() else {
                return None;
            };
            let prefix = field.name.strip_suffix("_TAG")?;
            Some((prefix.to_string(), adt_name.clone()))
        })
        .collect::<Vec<_>>();
    tags.iter()
        .filter(|(prefix, _)| {
            !tags
                .iter()
                .any(|(other, _)| other != prefix && prefix.starts_with(&format!("{other}_")))
        })
        .map(|(prefix, adt_name)| {
            let fields = schema
                .iter()
                .filter(|field| {
                    field.name.eq_ignore_ascii_case(&format!("{prefix}_TAG"))
                        || field
                            .name
                            .to_ascii_uppercase()
                            .starts_with(&format!("{}_", prefix.to_ascii_uppercase()))
                })
                .cloned()
                .collect();
            NativeAdt {
                prefix: prefix.clone(),
                adt_name: adt_name.clone(),
                fields,
            }
        })
        .collect()
}

fn relative_field_name(prefix: &str, field: &ir::Field) -> String {
    if field.name.eq_ignore_ascii_case(&format!("{prefix}_TAG")) {
        "tag".to_string()
    } else {
        field.name[prefix.len() + 1..].to_ascii_lowercase()
    }
}

fn expected_struct_fields(prefix: &str, fields: &[ir::Field]) -> String {
    fields
        .iter()
        .map(|field| {
            format!(
                "{} {}",
                relative_field_name(prefix, field),
                duckdb_scalar_type(&field.ty)
            )
        })
        .collect::<Vec<_>>()
        .join(", ")
}

fn duckdb_scalar_type(ty: &ir::Type) -> &'static str {
    match ty {
        ir::Type::Int => "integer",
        ir::Type::Decimal => "decimal",
        ir::Type::Float => "float",
        ir::Type::Nullable(inner) => duckdb_scalar_type(inner),
        ir::Type::Bool => "boolean",
        ir::Type::String | ir::Type::Enum(_) => "varchar",
        ir::Type::Adt(_) => "struct",
    }
}

fn struct_type_compatible(prefix: &str, fields: &[ir::Field], data_type: &str) -> bool {
    let actual = data_type.to_ascii_lowercase().replace(' ', "");
    actual.starts_with("struct(")
        && fields.iter().all(|field| {
            let name = relative_field_name(prefix, field);
            let numeric_types: &[&str] = match field.ty.base() {
                ir::Type::Int => &[
                    "tinyint",
                    "smallint",
                    "integer",
                    "bigint",
                    "utinyint",
                    "usmallint",
                    "uinteger",
                ],
                ir::Type::Float => &["float", "double", "real"],
                _ => &[],
            };
            if !numeric_types.is_empty() {
                return numeric_types
                    .iter()
                    .any(|ty| actual.contains(&format!("{name}{ty}")));
            }
            let ty = if field.name.ends_with("_TAG") {
                "varchar"
            } else {
                duckdb_scalar_type(&field.ty)
            };
            actual.contains(&format!("{name}{ty}")) || actual.contains(&format!("{name}enum("))
        })
}

fn optimize_relation(
    plan: &mut ir::Relation,
    rewrites: &[ColumnRewrite],
    selected_groups: &[NativeGroupRewrite],
) {
    match plan {
        ir::Relation::Scan { alias, schema, .. } => {
            for selected in selected_groups
                .iter()
                .filter(|selected| selected.relation == *alias)
            {
                let group = &selected.group;
                schema.retain(|field| !group.fields.iter().any(|item| item.name == field.name));
                if let Some(tag) = group.fields.iter().find(|field| {
                    field
                        .name
                        .eq_ignore_ascii_case(&format!("{}_TAG", group.prefix))
                }) {
                    schema.push(ir::Field {
                        relation: tag.relation.clone(),
                        name: group.prefix.clone(),
                        ty: if tag.ty.is_nullable() {
                            ir::Type::Adt(group.adt_name.clone()).nullable()
                        } else {
                            ir::Type::Adt(group.adt_name.clone())
                        },
                    });
                }
            }
        }
        ir::Relation::Filter {
            input,
            predicate,
            schema,
        }
        | ir::Relation::Assert {
            input,
            predicate,
            schema,
            ..
        } => {
            optimize_relation(input, rewrites, selected_groups);
            rewrite_expr(predicate, rewrites);
            *schema = input.schema().to_vec();
        }
        ir::Relation::Project { input, columns, .. } => {
            optimize_relation(input, rewrites, selected_groups);
            for column in columns {
                rewrite_expr(&mut column.expr, rewrites);
            }
        }
        ir::Relation::Join {
            left,
            right,
            condition,
            kind,
            schema,
        } => {
            optimize_relation(left, rewrites, selected_groups);
            optimize_relation(right, rewrites, selected_groups);
            rewrite_expr(condition, rewrites);
            *schema = left.schema().to_vec();
            schema.extend(right.schema().iter().cloned().map(|mut field| {
                if *kind == ir::JoinKind::Left {
                    field.ty = field.ty.nullable();
                }
                field
            }));
        }
        ir::Relation::Aggregate {
            input,
            keys,
            aggregates,
            ..
        } => {
            optimize_relation(input, rewrites, selected_groups);
            for item in keys.iter_mut().chain(aggregates) {
                rewrite_expr(&mut item.expr, rewrites);
            }
        }
        ir::Relation::Sort {
            input,
            keys,
            schema,
        } => {
            optimize_relation(input, rewrites, selected_groups);
            for key in keys {
                rewrite_expr(&mut key.expr, rewrites);
            }
            *schema = input.schema().to_vec();
        }
        ir::Relation::Limit { input, schema, .. } | ir::Relation::Distinct { input, schema } => {
            optimize_relation(input, rewrites, selected_groups);
            *schema = input.schema().to_vec();
        }
    }
}

fn rewrite_expr(expr: &mut ir::Expr, rewrites: &[ColumnRewrite]) {
    match expr {
        ir::Expr::Column { relation, name } => {
            if let Some(rewrite) = rewrites
                .iter()
                .find(|rewrite| rewrite.relation == *relation && rewrite.old_name == *name)
            {
                *name = rewrite.new_name.clone();
            }
        }
        ir::Expr::Call { args, .. } => {
            for arg in args {
                rewrite_expr(arg, rewrites);
            }
        }
        ir::Expr::Unary { expr, .. } => rewrite_expr(expr, rewrites),
        ir::Expr::NumericCast { expr, .. } | ir::Expr::CheckedIntSum { expr } => {
            rewrite_expr(expr, rewrites)
        }
        ir::Expr::Binary { left, right, .. } => {
            rewrite_expr(left, rewrites);
            rewrite_expr(right, rewrites);
        }
        ir::Expr::Case {
            subject,
            arms,
            invalid,
        } => {
            rewrite_expr(subject, rewrites);
            for arm in arms {
                if let Some(guard) = &mut arm.guard {
                    rewrite_expr(guard, rewrites);
                }
                rewrite_expr(&mut arm.value, rewrites);
            }
            if let Some(invalid) = invalid {
                rewrite_expr(invalid, rewrites);
            }
        }
        ir::Expr::IfCase { arms, else_expr } => {
            for (condition, value) in arms {
                rewrite_expr(condition, rewrites);
                rewrite_expr(value, rewrites);
            }
            rewrite_expr(else_expr, rewrites);
        }
        ir::Expr::Construct { fields, .. } => {
            for (_, value) in fields {
                rewrite_expr(value, rewrites);
            }
        }
        ir::Expr::IsNull { expr, .. } => rewrite_expr(expr, rewrites),
        ir::Expr::FieldAccess { expr, .. } => rewrite_expr(expr, rewrites),
        ir::Expr::PatternBinding { expr, .. } => rewrite_expr(expr, rewrites),
        ir::Expr::TypeAnnotation { expr, .. } => rewrite_expr(expr, rewrites),
        ir::Expr::Literal(_) | ir::Expr::Parameter(_) => {}
    }
}

impl Backend for DuckDbBackend {
    fn compile_query(
        &self,
        plan: &ir::Relation,
    ) -> Result<crate::parameters::CompiledQuery, String> {
        crate::sql::compile_query_with_dialect(plan, &crate::sql::dialect::DuckDbDialect)
    }
    fn capabilities(&self) -> super::capabilities::BackendCapabilities {
        super::capabilities::BackendCapabilities::DUCKDB
    }

    fn emit_sql(&self, plan: &ir::Relation) -> Result<String, String> {
        self.check_catalog(std::slice::from_ref(plan))?;
        self.check_contracts(std::slice::from_ref(plan))?;
        self.compile_query(plan).map(|query| query.sql)
    }

    fn numeric_catalog(
        &self,
        plans: &[ir::Relation],
    ) -> Result<super::contracts::NumericCatalog, String> {
        let mut catalog = super::contracts::NumericCatalog::default();
        for (index, plan) in plans.iter().enumerate() {
            let mut native_paths = std::collections::BTreeSet::new();
            plan.visit_exprs(&mut |expr| {
                if let ir::Expr::Column { relation, name } = expr
                    && name.contains('.')
                {
                    native_paths.insert((relation.clone(), name.clone()));
                }
            });
            for scan in collect_scans(plan) {
                for (name, ty) in self.table_columns(&scan.table)? {
                    if let Some(domain) = numeric_domain(&ty) {
                        // Resolve case using the La schema, not catalog spelling.
                        if let Some(field) = scan
                            .schema
                            .iter()
                            .find(|field| field.name.eq_ignore_ascii_case(&name))
                        {
                            catalog.insert_for_query(index + 1, &scan.alias, &field.name, domain);
                        }
                    }
                }
                // DESCRIBE binds column types only; it never evaluates or scans rows.
                // This keeps native STRUCT payload precision as precise as flattened
                // payload precision, including optional/nested ADT fields.
                let paths = native_paths
                    .iter()
                    .filter(|(alias, _)| alias == &scan.alias)
                    .collect::<Vec<_>>();
                if !paths.is_empty() {
                    let expressions = paths
                        .iter()
                        .map(|(_, name)| {
                            std::iter::once(scan.alias.as_str())
                                .chain(name.split('.'))
                                .map(quote_identifier)
                                .collect::<Vec<_>>()
                                .join(".")
                        })
                        .collect::<Vec<_>>()
                        .join(", ");
                    let query = format!(
                        "DESCRIBE SELECT {expressions} FROM {} AS {}",
                        quote_identifier(&scan.table),
                        quote_identifier(&scan.alias)
                    );
                    let mut statement = self
                        .connection
                        .prepare(&query)
                        .map_err(|err| format!("numeric catalog type inspection failed: {err}"))?;
                    let types = statement
                        .query_map([], |row| row.get::<_, String>(1))
                        .map_err(|err| format!("numeric catalog type inspection failed: {err}"))?
                        .collect::<Result<Vec<_>, _>>()
                        .map_err(|err| format!("numeric catalog type decoding failed: {err}"))?;
                    for ((_, path), ty) in paths.into_iter().zip(types) {
                        if let Some(domain) = numeric_domain(&ty) {
                            catalog.insert_for_query(index + 1, &scan.alias, path, domain);
                        }
                    }
                }
            }
        }
        Ok(catalog)
    }

    fn check_catalog(&self, plans: &[ir::Relation]) -> Result<(), String> {
        for scan in plans.iter().flat_map(collect_scans) {
            let mut statement = self
                .connection
                .prepare(
                    "SELECT column_name, data_type FROM information_schema.columns \
                 WHERE upper(table_name) = upper(?) ORDER BY ordinal_position",
                )
                .map_err(|err| format!("DuckDB catalog query preparation failed: {err}"))?;
            let columns = statement
                .query_map([&scan.table], |row| {
                    Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
                })
                .map_err(|err| format!("DuckDB catalog query failed: {err}"))?
                .collect::<Result<Vec<_>, _>>()
                .map_err(|err| format!("DuckDB catalog result failed: {err}"))?;
            if columns.is_empty() {
                return Err(format!(
                    "catalog check failed: table `{}` not found in database `{}`",
                    scan.table, self.database
                ));
            }
            for field in &scan.schema {
                let actual = columns.iter().find(|(name, _)| name.eq_ignore_ascii_case(&field.name))
                    .ok_or_else(|| format!("catalog check failed: table `{}` is missing column `{}` declared in La schema", scan.table, field.name))?;
                if !types_compatible(&field.ty, &actual.1) {
                    if field.ty.base() == &ir::Type::Int
                        && matches!(
                            actual.1.to_ascii_uppercase().as_str(),
                            "UBIGINT" | "HUGEINT" | "UHUGEINT"
                        )
                    {
                        return Err(crate::error::ContractDiagnostic {
                            code: crate::error::ContractCode::IntegerRange,
                            backend: "DuckDB",
                            context: format!("table `{}`, column `{}`", scan.table, field.name),
                            expression: format!("{}.{}", scan.alias, field.name),
                            required: "signed 64-bit Int (-9223372036854775808 through 9223372036854775807)".into(),
                            limitation: format!("catalog type `{}` has a wider range; La will not silently narrow or wrap it", actual.1),
                            help: "use a signed-64-compatible source column/view, or declare approximate input as Float when that is the actual source representation".into(),
                        }.to_string());
                    }
                    if field.ty.base() == &ir::Type::Decimal {
                        return Err(crate::error::ContractDiagnostic {
                            code: crate::error::ContractCode::DecimalCatalog,
                            backend: "DuckDB",
                            context: format!("table `{}`, column `{}`", scan.table, field.name),
                            expression: format!("{}.{}", scan.alias, field.name),
                            required: "an exact Decimal catalog type".into(),
                            limitation: format!("catalog type `{}` is not an exact DECIMAL/NUMERIC representation; casting cannot restore previously lost precision", actual.1),
                            help: "declare the actual approximate column as Float, or use an exact DECIMAL source column; La will not silently convert Float into Decimal".into(),
                        }.to_string());
                    }
                    return Err(format!(
                        "catalog check failed: table `{}` column `{}` has type `{}` in DuckDB, but La declares `{}`",
                        scan.table,
                        field.name,
                        actual.1,
                        field.ty.as_str()
                    ));
                }
            }
        }
        Ok(())
    }

    fn run(&self, sql: &str) -> Result<String, String> {
        // `execute_batch` permits schema setup statements, while SELECT output
        // is collected below for the CLI result display.
        if !sql.trim_start().to_ascii_uppercase().starts_with("SELECT") {
            self.connection
                .execute_batch(sql)
                .map_err(|err| format!("DuckDB execution failed: {err}"))?;
            return Ok(String::new());
        }
        self.select(sql, None)
    }

    fn run_query(
        &self,
        query: &crate::parameters::CompiledQuery,
        bindings: &crate::parameters::Bindings,
    ) -> Result<String, String> {
        self.with_query(query, bindings, || {
            if query.assertions.is_empty() && query.parameters.is_empty() {
                return self.run(&query.sql);
            }
            let bound =
                (!query.parameters.is_empty()).then_some((bindings, query.parameters.as_slice()));
            self.select(query.result_sql(), bound)
        })
    }

    fn query_rows(
        &self,
        query: &crate::parameters::CompiledQuery,
        bindings: &crate::parameters::Bindings,
        columns: &[ir::Field],
    ) -> Result<Vec<Vec<crate::parameters::Value>>, String> {
        use crate::parameters::Value;
        self.with_query(query, bindings, || {
            let bound =
                (!query.parameters.is_empty()).then_some((bindings, query.parameters.as_slice()));
            let (headers, rows) =
                self.select_map(query.result_sql(), bound, None, |index, value| {
                    let column = columns
                        .get(index)
                        .ok_or(duckdb::Error::InvalidColumnIndex(index))?;
                    let invalid = || {
                        duckdb::Error::InvalidColumnType(
                            index,
                            column.name.clone(),
                            value.data_type(),
                        )
                    };
                    Ok(match (value, column.ty.base()) {
                        (ValueRef::Null, _) if column.ty.is_nullable() => Value::Null,
                        (ValueRef::Boolean(v), ir::Type::Bool) => Value::Bool(v),
                        (ValueRef::TinyInt(v), ir::Type::Int) => Value::Int(v.into()),
                        (ValueRef::SmallInt(v), ir::Type::Int) => Value::Int(v.into()),
                        (ValueRef::Int(v), ir::Type::Int) => Value::Int(v.into()),
                        (ValueRef::BigInt(v), ir::Type::Int) => Value::Int(v),
                        (ValueRef::HugeInt(v), ir::Type::Int) => {
                            Value::Int(v.try_into().map_err(|_| invalid())?)
                        }
                        (ValueRef::UTinyInt(v), ir::Type::Int) => Value::Int(v.into()),
                        (ValueRef::USmallInt(v), ir::Type::Int) => Value::Int(v.into()),
                        (ValueRef::UInt(v), ir::Type::Int) => Value::Int(v.into()),
                        (ValueRef::UBigInt(v), ir::Type::Int) => {
                            Value::Int(v.try_into().map_err(|_| invalid())?)
                        }
                        (ValueRef::Float(v), ir::Type::Float) => Value::Float(v.into()),
                        (ValueRef::Double(v), ir::Type::Float) => Value::Float(v),
                        (ValueRef::Decimal(v), ir::Type::Decimal) => Value::Decimal(v.to_string()),
                        (ValueRef::Text(v), ir::Type::String | ir::Type::Enum(_)) => {
                            Value::String(std::str::from_utf8(v).map_err(|_| invalid())?.into())
                        }
                        _ => return Err(invalid()),
                    })
                })?;
            if headers.len() != columns.len() {
                return Err("DuckDB result column count does not match the La schema".into());
            }
            Ok(rows)
        })
    }

    fn optimize_plan(&self, portable: &ir::Relation) -> Result<ir::Relation, String> {
        optimize_native_adt_plans_with_backend(self, std::slice::from_ref(portable))
            .map(|mut plans| plans.remove(0))
    }
}

/// Format scalar DuckDB values for the CLI without exposing Rust enum names.
fn format_value(value: ValueRef<'_>) -> String {
    match value {
        ValueRef::Null => "NULL".to_string(),
        ValueRef::Boolean(value) => value.to_string(),
        ValueRef::TinyInt(value) => value.to_string(),
        ValueRef::SmallInt(value) => value.to_string(),
        ValueRef::Int(value) => value.to_string(),
        ValueRef::BigInt(value) => value.to_string(),
        ValueRef::HugeInt(value) => value.to_string(),
        ValueRef::UHugeInt(value) => value.to_string(),
        ValueRef::UTinyInt(value) => value.to_string(),
        ValueRef::USmallInt(value) => value.to_string(),
        ValueRef::UInt(value) => value.to_string(),
        ValueRef::UBigInt(value) => value.to_string(),
        ValueRef::Float(value) => value.to_string(),
        ValueRef::Double(value) => value.to_string(),
        ValueRef::Decimal(value) => value.to_string(),
        ValueRef::Text(value) => String::from_utf8_lossy(value).into_owned(),
        ValueRef::Struct(_, _) => "<struct>".to_string(),
        ValueRef::List(_, _) => "<list>".to_string(),
        ValueRef::Array(_, _) => "<array>".to_string(),
        // Complex and temporal value rendering is deliberately conservative
        // until La exposes dedicated values for these DuckDB types.
        other => format!("{other:?}"),
    }
}

/// Compatibility helpers retained for the CLI while it selects DuckDB
/// directly. Future command selection can construct any `Backend` instead.
pub fn check_catalog(path: &str, plans: &[ir::Relation]) -> Result<(), String> {
    DuckDbBackend::open(path)?.check_catalog(plans)
}

pub fn check_contracts(path: &str, plans: &[ir::Relation]) -> Result<(), String> {
    DuckDbBackend::open(path)?.check_contracts(plans)
}

pub fn run(path: &str, sql: &str) -> Result<String, String> {
    DuckDbBackend::open(path)?.run(sql)
}

pub fn run_query(
    path: &str,
    query: &crate::parameters::CompiledQuery,
    bindings: &crate::parameters::Bindings,
) -> Result<String, String> {
    DuckDbBackend::open(path)?.run_query(query, bindings)
}

struct ScanInfo {
    table: String,
    alias: String,
    schema: Vec<ir::Field>,
}

fn collect_scans(plan: &ir::Relation) -> Vec<ScanInfo> {
    let mut scans = Vec::new();
    fn visit(plan: &ir::Relation, scans: &mut Vec<ScanInfo>) {
        if let ir::Relation::Scan {
            table,
            alias,
            schema,
        } = plan
        {
            scans.push(ScanInfo {
                table: table.clone(),
                alias: alias.clone(),
                schema: schema.clone(),
            });
        }
        for input in plan.inputs() {
            visit(input, scans);
        }
    }
    visit(plan, &mut scans);
    scans
}

fn types_compatible(la_ty: &ir::Type, duckdb_ty: &str) -> bool {
    let db = duckdb_ty.trim().to_ascii_uppercase();
    match la_ty {
        ir::Type::Int => matches!(
            db.as_str(),
            "TINYINT" | "SMALLINT" | "INTEGER" | "BIGINT" | "UTINYINT" | "USMALLINT" | "UINTEGER"
        ),
        ir::Type::Decimal => ["DECIMAL", "NUMERIC"].iter().any(|kind| db.contains(kind)),
        ir::Type::Float => ["FLOAT", "REAL", "DOUBLE"]
            .iter()
            .any(|kind| db.contains(kind)),
        ir::Type::Nullable(inner) => types_compatible(inner, duckdb_ty),
        ir::Type::Bool => db.contains("BOOL"),
        ir::Type::String => db.contains("CHAR") || db.contains("TEXT") || db.contains("STRING"),
        ir::Type::Enum(_) => db.contains("CHAR") || db.contains("TEXT") || db.contains("STRING"),
        ir::Type::Adt(_) => db.contains("STRUCT"),
    }
}

fn numeric_domain(duckdb_ty: &str) -> Option<super::contracts::NumericDomain> {
    use super::contracts::{DecimalShape, NumericDomain};
    let ty = duckdb_ty.trim().to_ascii_uppercase();
    if let Some(parameters) = ty
        .strip_prefix("DECIMAL(")
        .and_then(|ty| ty.strip_suffix(')'))
    {
        let (precision, scale) = parameters.split_once(',')?;
        return Some(NumericDomain::Decimal(DecimalShape {
            precision: precision.trim().parse().ok()?,
            scale: scale.trim().parse().ok()?,
        }));
    }
    let digits = match ty.as_str() {
        "TINYINT" | "UTINYINT" => 3,
        "SMALLINT" | "USMALLINT" => 5,
        "INTEGER" | "UINTEGER" => 10,
        "BIGINT" => 19,
        "UBIGINT" => 20,
        "HUGEINT" | "UHUGEINT" => 39,
        "FLOAT" | "DOUBLE" | "REAL" => return Some(NumericDomain::Float),
        _ => return None,
    };
    Some(NumericDomain::Integer { digits })
}

fn quote_identifier(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_struct_optimization_rewrites_nested_column_paths() {
        let source = r#"
type Payment = Card { last4: String } | BankTransfer { reference: String }
type Invoice = { PAYMENT: Payment }
let invoices = table<Invoice>("INVOICES")
invoices |> select {
    REFERENCE = match .PAYMENT {
        Card { last4 } -> last4,
        BankTransfer { reference } -> reference
    }
}
"#;
        let ast = crate::parse_file(source).unwrap();
        let plan = crate::lower::lower_file(&ast).unwrap().remove(0);
        let backend = DuckDbBackend::open(":memory:").unwrap();
        backend.connection.execute_batch(
            "CREATE TABLE INVOICES (PAYMENT STRUCT(tag VARCHAR, card_last4 VARCHAR, bank_transfer_reference VARCHAR));"
        ).unwrap();

        let optimized = backend.optimize_plan(&plan).unwrap();
        backend
            .check_catalog(std::slice::from_ref(&optimized))
            .unwrap();
        let sql = crate::sql::emit_sql(&optimized).unwrap();
        assert!(sql.contains("t0.PAYMENT.tag"));
        assert!(sql.contains("t0.PAYMENT.card_last4"));
        assert!(sql.contains("t0.PAYMENT.bank_transfer_reference"));
    }

    #[test]
    fn native_struct_optimization_rejects_incompatible_catalog_layout() {
        let source = r#"
type Payment = Card { last4: String } | BankTransfer { reference: String }
type Invoice = { PAYMENT: Payment }
let invoices = table<Invoice>("INVOICES")
invoices |> select { PAYMENT_TAG = match .PAYMENT { Card { last4 } -> last4, BankTransfer { reference } -> reference } }
"#;
        let ast = crate::parse_file(source).unwrap();
        let plan = crate::lower::lower_file(&ast).unwrap().remove(0);
        let mut backend = DuckDbBackend::open(":memory:").unwrap();
        backend.native_adts = true;
        backend.connection.execute_batch(
            "CREATE TABLE INVOICES (PAYMENT STRUCT(tag VARCHAR, card_last4 INTEGER, bank_transfer_reference VARCHAR));"
        ).unwrap();
        let error = backend.optimize_plan(&plan).unwrap_err();
        assert!(error.contains("incompatible"));
    }

    #[test]
    fn automatic_optimizer_keeps_flattened_plan_when_native_layout_is_unavailable() {
        let source = r#"
type Payment = Card { last4: String } | BankTransfer { reference: String }
type Invoice = { PAYMENT: Payment }
let invoices = table<Invoice>("INVOICES")
invoices |> select {
    REFERENCE = match .PAYMENT {
        Card { last4 } -> last4,
        BankTransfer { reference } -> reference
    }
}
"#;
        let ast = crate::parse_file(source).unwrap();
        let plan = crate::lower::lower_file(&ast).unwrap().remove(0);
        let backend = DuckDbBackend::open(":memory:").unwrap();
        backend.connection.execute_batch(
            "CREATE TABLE INVOICES (PAYMENT_TAG VARCHAR, PAYMENT_CARD_LAST4 VARCHAR, PAYMENT_BANK_TRANSFER_REFERENCE VARCHAR);"
        ).unwrap();

        let optimized = backend.optimize_plan(&plan).unwrap();
        assert_eq!(optimized, plan);
    }

    #[test]
    fn matching_invalid_stored_adt_values_raises_runtime_error() {
        let source = r#"
type Contact = Email { address: String } | Phone { number: String }
type Payment = Card { last4: String, billing: Contact } | BankTransfer { reference: String }
type Invoice = { PAYMENT: Payment }
let invoices = table<Invoice>("INVOICES")
invoices |> select {
    RESULT = match .PAYMENT {
        Card { last4 } -> last4,
        BankTransfer { reference } -> reference
    }
}
"#;
        let plan = crate::lower::lower_file(&crate::parse_file(source).unwrap())
            .unwrap()
            .remove(0);
        let sql = crate::sql::emit_sql(&plan).unwrap();
        let backend = DuckDbBackend::open(":memory:").unwrap();
        backend
            .connection
            .execute_batch(
                "CREATE TABLE INVOICES (PAYMENT_TAG VARCHAR, PAYMENT_CARD_LAST4 VARCHAR, PAYMENT_CARD_BILLING_TAG VARCHAR, PAYMENT_CARD_BILLING_EMAIL_ADDRESS VARCHAR, PAYMENT_CARD_BILLING_PHONE_NUMBER VARCHAR, PAYMENT_BANK_TRANSFER_REFERENCE VARCHAR);\
                 INSERT INTO INVOICES VALUES ('Unknown', NULL, NULL, NULL, NULL, NULL);",
            )
            .unwrap();
        let error = backend.run(&sql).unwrap_err();
        assert!(error.contains("invalid ADT value"), "{error}");
    }

    #[test]
    fn matching_row_with_missing_active_payload_raises_runtime_error() {
        let source = r#"
type Status = Pending { reason: String } | Complete { receipt: String }
type Task = { STATUS: Status }
let tasks = table<Task>("TASKS")
tasks |> select {
    VALUE = match .STATUS {
        Pending { reason } -> reason,
        Complete { receipt } -> receipt
    }
}
"#;
        let plan = crate::lower::lower_file(&crate::parse_file(source).unwrap())
            .unwrap()
            .remove(0);
        let sql = crate::sql::emit_sql(&plan).unwrap();
        let backend = DuckDbBackend::open(":memory:").unwrap();
        backend
            .connection
            .execute_batch(
                "CREATE TABLE TASKS (STATUS_TAG VARCHAR, STATUS_PENDING_REASON VARCHAR, STATUS_COMPLETE_RECEIPT VARCHAR);\
                 INSERT INTO TASKS VALUES ('Pending', NULL, NULL);",
            )
            .unwrap();
        let error = backend.run(&sql).unwrap_err();
        assert!(error.contains("invalid ADT value"), "{error}");
    }

    #[test]
    fn matching_row_with_inactive_payload_populated_raises_runtime_error() {
        let source = r#"
type Outcome = Success { value: String } | Failure { reason: String }
type Row = { RESULT: Outcome }
let rows = table<Row>("ROWS")
rows |> select {
    VALUE = match .RESULT {
        Success { value } -> value,
        Failure { reason } -> reason
    }
}
"#;
        let plan = crate::lower::lower_file(&crate::parse_file(source).unwrap())
            .unwrap()
            .remove(0);
        let sql = crate::sql::emit_sql(&plan).unwrap();
        let backend = DuckDbBackend::open(":memory:").unwrap();
        backend
            .connection
            .execute_batch(
                "CREATE TABLE ROWS (RESULT_TAG VARCHAR, RESULT_SUCCESS_VALUE VARCHAR, RESULT_FAILURE_REASON VARCHAR);\
                 INSERT INTO ROWS VALUES ('Success', 'good', 'should-be-null');",
            )
            .unwrap();
        let error = backend.run(&sql).unwrap_err();
        assert!(error.contains("invalid ADT value"), "{error}");
    }

    #[test]
    fn constructor_subject_can_be_matched_at_runtime() {
        let source = r#"
type Contact = Email { address: String } | Phone { number: String }
type Payment = Card { billing: Contact } | BankTransfer { reference: String }
type Row = { ID: Int }
let rows = table<Row>("ROWS")
rows |> select {
    VALUE = match Card { billing = Email { address = "x@example.com" } } {
        Card { billing } -> match billing {
            Email { address } -> address,
            Phone { number } -> number
        },
        BankTransfer { reference } -> reference
    }
}
"#;
        let plan = crate::lower::lower_file(&crate::parse_file(source).unwrap())
            .unwrap()
            .remove(0);
        let sql = crate::sql::emit_sql(&plan).unwrap();
        let backend = DuckDbBackend::open(":memory:").unwrap();
        backend
            .connection
            .execute_batch("CREATE TABLE ROWS (ID INTEGER); INSERT INTO ROWS VALUES (1);")
            .unwrap();
        let result = backend.run(&sql).unwrap();
        assert!(result.contains("x@example.com"), "{result}\n{sql}");
    }

    #[test]
    fn matches_expression_returning_an_adt() {
        let source = r#"
type Contact = Email { address: String } | Phone { number: String }
type Payment = Card { billing: Contact } | BankTransfer { reference: String }
type Status = Pending | Complete
type Row = { STATUS: Status }
let rows = table<Row>("ROWS")
rows |> select {
    VALUE = match (match .STATUS {
        Pending -> Card { billing = Email { address = "x@example.com" } },
        Complete -> BankTransfer { reference = "wire-1" }
    }) {
        Card { billing } -> match billing {
            Email { address } -> address,
            Phone { number } -> number
        },
        BankTransfer { reference } -> reference
    }
}
"#;
        let plan = crate::lower::lower_file(&crate::parse_file(source).unwrap())
            .unwrap()
            .remove(0);
        let sql = crate::sql::emit_sql(&plan).unwrap();
        let backend = DuckDbBackend::open(":memory:").unwrap();
        backend
            .connection
            .execute_batch("CREATE TABLE ROWS (STATUS_TAG VARCHAR); INSERT INTO ROWS VALUES ('Pending'), ('Complete');")
            .unwrap();
        let result = backend.run(&sql).unwrap();
        assert!(result.contains("x@example.com"), "{result}\n{sql}");
        assert!(result.contains("wire-1"), "{result}\n{sql}");
    }
}
