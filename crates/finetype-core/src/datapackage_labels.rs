//! Reads back the labels a Frictionless Data Package records for its fields.
//!
//! The emitter in [`crate::datapackage`] writes each field's label as
//! `x-finetype-label`, and marks a label the caller declared rather than one
//! the classifier inferred with `x-finetype-nominated: true`. Other tools
//! write the same two keys when an analyst accepts a label. This module is the
//! reading half: given a parsed descriptor, it lists every field of every
//! resource with the label it carries and whether that label was nominated, so
//! a caller can use an accepted label instead of inferring the column again.
//!
//! It does no I/O. A resource whose `schema` is a path to a separate Table
//! Schema file is resolved through a loader the caller supplies, which keeps
//! this crate free of filesystem access.

use serde_json::Value;

/// One field of one resource, as the descriptor records it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FieldLabel {
    /// The resource's `name`, or `None` when the resource has none.
    pub resource: Option<String>,
    /// The field's `name`.
    pub field: String,
    /// The field's `x-finetype-label`, or `None` when it carries none.
    pub label: Option<String>,
    /// Whether the field carries `x-finetype-nominated: true`. Absent or
    /// `false` reads as not nominated.
    pub nominated: bool,
}

/// Every field of every resource in a Data Package descriptor, in descriptor
/// order.
///
/// `load_schema` is called with a resource's `schema` when that is a string (a
/// path or URL to a Table Schema file, as Frictionless allows) and returns the
/// parsed schema.
///
/// A malformed marker is an error rather than a guess: a `x-finetype-label`
/// that is not a string, or a `x-finetype-nominated` that is not a boolean,
/// stops the read. Reading a malformed nomination as "not nominated" would
/// have the caller infer a column someone already decided.
pub fn field_labels(
    descriptor: &Value,
    mut load_schema: impl FnMut(&str) -> Result<Value, String>,
) -> Result<Vec<FieldLabel>, String> {
    let resources = descriptor
        .get("resources")
        .and_then(Value::as_array)
        .ok_or("the descriptor has no `resources` array, so it is not a Data Package")?;

    let mut out = Vec::new();
    for (ri, resource) in resources.iter().enumerate() {
        let resource_name = match resource.get("name") {
            None | Some(Value::Null) => None,
            Some(Value::String(s)) => Some(s.clone()),
            Some(_) => return Err(format!("resource {ri} has a `name` that is not a string")),
        };
        let at = || match &resource_name {
            Some(n) => format!("resource `{n}`"),
            None => format!("resource {ri}"),
        };

        let loaded;
        let schema = match resource.get("schema") {
            // A resource without a schema describes no fields.
            None | Some(Value::Null) => continue,
            Some(Value::String(reference)) => {
                loaded = load_schema(reference)
                    .map_err(|e| format!("{}: could not read schema `{reference}`: {e}", at()))?;
                &loaded
            }
            Some(inline) => inline,
        };
        let fields = schema
            .get("fields")
            .and_then(Value::as_array)
            .ok_or_else(|| format!("{}: its schema has no `fields` array", at()))?;

        for (fi, field) in fields.iter().enumerate() {
            let name = field
                .get("name")
                .and_then(Value::as_str)
                .ok_or_else(|| format!("{}: field {fi} has no string `name`", at()))?;
            let label = match field.get("x-finetype-label") {
                None | Some(Value::Null) => None,
                Some(Value::String(s)) => Some(s.clone()),
                Some(_) => {
                    return Err(format!(
                        "{}: field `{name}` has an `x-finetype-label` that is not a string",
                        at()
                    ))
                }
            };
            let nominated = match field.get("x-finetype-nominated") {
                None | Some(Value::Null) => false,
                Some(Value::Bool(b)) => *b,
                Some(_) => {
                    return Err(format!(
                    "{}: field `{name}` has an `x-finetype-nominated` that is not true or false",
                    at()
                ))
                }
            };
            out.push(FieldLabel {
                resource: resource_name.clone(),
                field: name.to_string(),
                label,
                nominated,
            });
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn no_loader(r: &str) -> Result<Value, String> {
        panic!("no external schema expected, asked for {r}")
    }

    #[test]
    fn lists_each_field_with_its_label_and_nomination() {
        let d = json!({"resources": [{
            "name": "people",
            "schema": {"fields": [
                {"name": "email", "type": "string",
                 "x-finetype-label": "identity.person.email", "x-finetype-confidence": 0.9},
                {"name": "joined", "type": "date",
                 "x-finetype-label": "datetime.date.iso", "x-finetype-nominated": true},
                {"name": "notes", "type": "string"}
            ]}
        }]});
        let got = field_labels(&d, no_loader).unwrap();
        assert_eq!(
            got,
            vec![
                FieldLabel {
                    resource: Some("people".into()),
                    field: "email".into(),
                    label: Some("identity.person.email".into()),
                    nominated: false,
                },
                FieldLabel {
                    resource: Some("people".into()),
                    field: "joined".into(),
                    label: Some("datetime.date.iso".into()),
                    nominated: true,
                },
                FieldLabel {
                    resource: Some("people".into()),
                    field: "notes".into(),
                    label: None,
                    nominated: false,
                },
            ]
        );
    }

    #[test]
    fn reads_what_the_emitter_writes_for_a_nominated_column() {
        use crate::datapackage::{emit_datapackage, DatapackageColumn, ResourceMeta};
        let taxonomy = crate::Taxonomy::from_yaml(
            r#"
representation.text.plain_text:
  broad_type: VARCHAR
  frictionless:
    type: string
"#,
        )
        .expect("taxonomy parses");
        let values = vec!["first note".to_string(), "second note".to_string()];
        let cols = [
            DatapackageColumn {
                name: "declared",
                label: "representation.text.plain_text",
                values: &values,
                confidence: Some(0.5),
                locale: None,
                nominated: true,
            },
            DatapackageColumn {
                name: "inferred",
                label: "representation.text.plain_text",
                values: &values,
                confidence: Some(0.5),
                locale: None,
                nominated: false,
            },
        ];
        let meta = ResourceMeta::for_path(std::path::Path::new("people.csv"), b"x\n");
        let descriptor = emit_datapackage(&cols, &meta, &taxonomy, 0);
        let got = field_labels(&descriptor, no_loader).unwrap();
        let read: Vec<_> = got
            .iter()
            .map(|f| {
                (
                    f.resource.as_deref(),
                    f.field.as_str(),
                    f.label.as_deref(),
                    f.nominated,
                )
            })
            .collect();
        assert_eq!(
            read,
            vec![
                (
                    Some("people"),
                    "declared",
                    Some("representation.text.plain_text"),
                    true
                ),
                (
                    Some("people"),
                    "inferred",
                    Some("representation.text.plain_text"),
                    false
                ),
            ]
        );
    }

    #[test]
    fn resolves_a_schema_given_as_a_path() {
        let d = json!({"resources": [{"name": "t", "schema": "t.schema.json"}]});
        let got = field_labels(&d, |r| {
            assert_eq!(r, "t.schema.json");
            Ok(json!({"fields": [{"name": "a", "x-finetype-label": "representation.numeric.integer_number", "x-finetype-nominated": false}]}))
        })
        .unwrap();
        assert_eq!(got.len(), 1);
        assert!(!got[0].nominated);
    }

    #[test]
    fn a_resource_without_a_schema_has_no_fields() {
        let d = json!({"resources": [{"name": "t", "path": "t.csv"}]});
        assert!(field_labels(&d, no_loader).unwrap().is_empty());
    }

    #[test]
    fn refuses_what_is_not_a_package() {
        let err = field_labels(&json!({"fields": []}), no_loader).unwrap_err();
        assert!(err.contains("resources"), "{err}");
    }

    #[test]
    fn refuses_a_malformed_nomination() {
        let d = json!({"resources": [{"name": "t", "schema": {"fields": [
            {"name": "a", "x-finetype-nominated": "yes"}
        ]}}]});
        let err = field_labels(&d, no_loader).unwrap_err();
        assert!(
            err.contains("`a`") && err.contains("x-finetype-nominated"),
            "{err}"
        );
    }

    #[test]
    fn refuses_a_label_that_is_not_a_string() {
        let d = json!({"resources": [{"name": "t", "schema": {"fields": [
            {"name": "a", "x-finetype-label": 3}
        ]}}]});
        assert!(field_labels(&d, no_loader).is_err());
    }

    #[test]
    fn names_the_resource_when_a_schema_will_not_load() {
        let d = json!({"resources": [{"name": "t", "schema": "missing.json"}]});
        let err = field_labels(&d, |_| Err("not found".into())).unwrap_err();
        assert!(
            err.contains("resource `t`") && err.contains("missing.json"),
            "{err}"
        );
    }
}
