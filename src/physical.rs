//! Backend-independent logical-to-portable-physical schema lowering.
//!
//! The logical IR keeps ADT declarations separate from their storage layout.
//! This module defines the default portable layout used by backends unless an
//! explicit backend optimization replaces it.

use std::collections::HashSet;

use crate::ir;

/// Flatten a logical ADT field into the canonical portable columns.
///
/// A field named `PAYMENT` produces `PAYMENT_TAG`, followed by one nullable
/// payload column per variant field. Nested ADTs are recursively flattened.
pub fn flatten_adt_field(
    relation: &str,
    logical_name: &str,
    adt: &ir::AdtDefinition,
    definitions: &[ir::AdtDefinition],
) -> Result<ir::PhysicalFieldMapping, String> {
    let mut columns = vec![ir::Field {
        relation: relation.to_string(),
        name: format!("{logical_name}_TAG"),
        ty: ir::Type::Enum(adt.name.clone()),
    }];
    for variant in &adt.variants {
        for field in &variant.fields {
            let name = format!(
                "{logical_name}_{}_{}",
                upper_snake(&variant.name),
                upper_snake(&field.name)
            );
            match field.ty.base() {
                ir::Type::Adt(nested_name) => {
                    let nested = definitions
                        .iter()
                        .find(|definition| definition.name == *nested_name)
                        .ok_or_else(|| format!("unknown nested ADT `{nested_name}`"))?;
                    let nested_mapping = flatten_adt_field(relation, &name, nested, definitions)?;
                    columns.extend(nested_mapping.columns.into_iter().map(|mut column| {
                        if field.ty.is_nullable() {
                            column.ty = column.ty.nullable();
                        }
                        column
                    }));
                }
                ty => columns.push(ir::Field {
                    relation: relation.to_string(),
                    name,
                    ty: if field.ty.is_nullable() {
                        ty.clone().nullable()
                    } else {
                        ty.clone()
                    },
                }),
            }
        }
    }
    validate_unique_physical_names(&columns)?;
    Ok(ir::PhysicalFieldMapping {
        logical_name: logical_name.to_string(),
        columns,
        representation: ir::PhysicalRepresentation::PortableFlattened,
    })
}

/// Reject physical names that collide under SQL's usual case-insensitive
/// identifier comparison.
pub fn validate_unique_physical_names(fields: &[ir::Field]) -> Result<(), String> {
    let mut names = HashSet::new();
    for field in fields {
        if !names.insert(field.name.to_ascii_lowercase()) {
            return Err(format!("physical schema column collision `{}`", field.name));
        }
    }
    Ok(())
}

pub fn upper_snake(name: &str) -> String {
    let chars = name.chars().collect::<Vec<_>>();
    let mut result = String::new();
    for (index, ch) in chars.iter().enumerate() {
        if ch.is_ascii_uppercase()
            && index > 0
            && (chars[index - 1].is_ascii_lowercase()
                || (chars[index - 1].is_ascii_uppercase()
                    && chars
                        .get(index + 1)
                        .is_some_and(|next| next.is_ascii_lowercase())))
            && !result.ends_with('_')
        {
            result.push('_');
        }
        result.push(ch.to_ascii_uppercase());
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flattens_payload_fields_with_stable_names() {
        let adt = ir::AdtDefinition {
            name: "Payment".into(),
            variants: vec![ir::AdtVariant {
                name: "BankTransfer".into(),
                fields: vec![ir::Field {
                    relation: String::new(),
                    name: "reference".into(),
                    ty: ir::Type::String,
                }],
            }],
        };
        let schema = flatten_adt_field("t0", "PAYMENT", &adt, &[]).unwrap();
        assert_eq!(schema.columns[0].name, "PAYMENT_TAG");
        assert_eq!(schema.columns[1].name, "PAYMENT_BANK_TRANSFER_REFERENCE");
    }

    #[test]
    fn catches_case_insensitive_physical_name_collisions() {
        let fields = vec![
            ir::Field {
                relation: "t".into(),
                name: "PAYMENT_TAG".into(),
                ty: ir::Type::String,
            },
            ir::Field {
                relation: "t".into(),
                name: "payment_tag".into(),
                ty: ir::Type::String,
            },
        ];
        assert!(validate_unique_physical_names(&fields).is_err());
    }
}
