//! The taxonomy as an Apache Ossie ontology of value types.
//!
//! Apache Ossie's ontology specification has a concept kind, `ValueType`, for
//! "a datatype with additional semantics": a concept that extends one of
//! Ossie's built-in value types (`String`, `Integer`, `Date`, ...) and narrows
//! it. A FineType label is exactly that, so each label becomes one `ValueType`
//! concept. An Ossie semantic model (for example the one dovetail writes) can
//! then point a field at its FineType type through a standard ontology mapping.
//!
//! How a label maps onto a concept:
//!
//! - **`concept`** is the label in PascalCase (`identity.person.email` →
//!   `IdentityPersonEmail`). Ossie expressions navigate relationships with a
//!   dot, so a dotted concept name would read as a path.
//! - **`iri`** is `finetype:<label>`, with the `finetype` prefix declared as
//!   `https://meridian.online/schemas/`. That is the `$id` the type's own JSON
//!   Schema carries (`taxonomy -o json-schema`), so both documents name the
//!   type with one identifier.
//! - **`extends`** is the built-in concept for the label's DuckDB target type
//!   ([`builtin_for_broad_type`]). DuckDB types Ossie has no built-in for (TIME,
//!   INTERVAL, UUID, JSON, STRUCT) extend `String`.
//! - **`requires`** is left out. Ossie writes constraints as ANSI SQL
//!   expressions, and FineType's rules are JSON Schema patterns, enums,
//!   check digits and code lists; a partial translation would claim a
//!   constraint narrower or wider than the one FineType enforces. The rules
//!   travel whole in `annotations` instead.
//! - **`annotations`** carries what Ossie has no field for, keyed
//!   `finetype:*`: the dotted label, the DuckDB target type, the designation,
//!   the validation rule as the taxonomy states it, numeric range included
//!   (and per-locale rules), the DuckDB
//!   transform, and the names of any check-digit scheme or code list a value
//!   must also pass.

use crate::taxonomy::{Definition, Validation};
use serde_json::{json, Map, Value};

/// A validation rule as the taxonomy states it, unset keywords left out.
/// Unlike [`Validation::to_json_schema`], which keeps only the keywords a
/// string-typed JSON Schema validator can apply, this keeps `type`,
/// `minimum` and `maximum`, the numeric range FineType checks on the value
/// a string parses to.
fn validation_as_stated(v: &Validation) -> Value {
    match serde_json::to_value(v) {
        Ok(Value::Object(m)) => {
            Value::Object(m.into_iter().filter(|(_, x)| !x.is_null()).collect())
        }
        _ => Value::Null,
    }
}

/// The Ossie ontology specification version this emitter writes. The
/// schema pins `version` to a single value, so a new Ossie release means
/// re-checking the mapping and bumping this.
pub const OSSIE_ONTOLOGY_VERSION: &str = "0.3.0.dev0";

/// Namespace the `finetype:` prefix abbreviates. Matches the `$id` base of the
/// per-type JSON Schemas, and is that constant.
pub const FINETYPE_IRI_BASE: &str = crate::json_schema::TYPE_SCHEMA_ID_BASE;

/// Ossie built-in value type for a DuckDB target type.
pub fn builtin_for_broad_type(broad_type: Option<&str>) -> &'static str {
    match broad_type.map(|s| s.trim().to_ascii_uppercase()).as_deref() {
        Some("BOOLEAN") => "Boolean",
        Some("DATE") => "Date",
        Some("TIMESTAMP") | Some("TIMESTAMPTZ") | Some("TIMESTAMP_NS") => "DateTime",
        Some("DECIMAL") => "Decimal",
        Some("DOUBLE") | Some("FLOAT") | Some("REAL") => "Float",
        Some("BIGINT") | Some("INTEGER") | Some("SMALLINT") | Some("TINYINT") | Some("HUGEINT") => {
            "Integer"
        }
        _ => "String",
    }
}

/// Concept name for a dotted label: each dot- or underscore-separated part
/// capitalised and joined (`datetime.date.dmy_slash` → `DatetimeDateDmySlash`).
pub fn concept_name(label: &str) -> String {
    label
        .split(['.', '_'])
        .filter(|p| !p.is_empty())
        .map(|p| {
            let mut c = p.chars();
            match c.next() {
                Some(first) => first.to_uppercase().chain(c).collect::<String>(),
                None => String::new(),
            }
        })
        .collect()
}

fn concept(label: &str, def: &Definition) -> Value {
    let mut c = Map::new();
    c.insert("concept".into(), json!(concept_name(label)));
    c.insert("type".into(), json!("ValueType"));

    let description = match (def.title.as_deref(), def.description.as_deref()) {
        (Some(t), Some(d)) if !d.trim().is_empty() => format!("{}. {}", t.trim(), d.trim()),
        (Some(t), _) => t.trim().to_string(),
        (None, Some(d)) => d.trim().to_string(),
        (None, None) => String::new(),
    };
    if !description.is_empty() {
        c.insert("description".into(), json!(description));
    }

    c.insert(
        "extends".into(),
        json!([builtin_for_broad_type(def.broad_type.as_deref())]),
    );
    c.insert("iri".into(), json!(format!("finetype:{label}")));

    let mut a = Map::new();
    a.insert("finetype:label".into(), json!(label));
    if let Some(bt) = &def.broad_type {
        a.insert("finetype:broad_type".into(), json!(bt));
    }
    if let Ok(d) = serde_json::to_value(&def.designation) {
        a.insert("finetype:designation".into(), d);
    }
    if let Some(v) = &def.validation {
        a.insert("finetype:validation".into(), validation_as_stated(v));
    }
    if let Some(by_locale) = &def.validation_by_locale {
        let mut locales: Vec<_> = by_locale.iter().collect();
        locales.sort_by(|x, y| x.0.cmp(y.0));
        let m: Map<String, Value> = locales
            .into_iter()
            .map(|(loc, v)| (loc.clone(), validation_as_stated(v)))
            .collect();
        a.insert("finetype:validation_by_locale".into(), Value::Object(m));
    }
    if let Some(cs) = &def.checksum {
        a.insert("finetype:checksum".into(), json!(cs));
    }
    if let Some(m) = &def.membership {
        a.insert("finetype:membership".into(), json!(m));
    }
    if let Some(t) = &def.transform {
        a.insert("finetype:transform".into(), json!(t));
    }
    c.insert("annotations".into(), Value::Object(a));

    Value::Object(c)
}

/// Emit an Ossie ontology document with one `ValueType` per definition, in
/// the order given. `finetype_version` is recorded in the root annotations.
///
/// Ossie requires at least one concept, so an empty `defs` is an error.
pub fn emit_ontology(
    defs: &[(&String, &Definition)],
    finetype_version: &str,
) -> Result<Value, &'static str> {
    if defs.is_empty() {
        return Err("an Ossie ontology needs at least one type, and the selection matched none");
    }
    let concepts: Vec<Value> = defs.iter().map(|(k, d)| concept(k, d)).collect();
    Ok(json!({
        "version": OSSIE_ONTOLOGY_VERSION,
        "name": "FineType",
        "description": "FineType's taxonomy of value types: each concept is one FineType type, \
                        a built-in Ossie value type narrowed by the validation FineType applies.",
        "prefixes": { "finetype": FINETYPE_IRI_BASE },
        "annotations": { "finetype:version": finetype_version },
        "ontology": concepts,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn concept_names_are_pascal_case_without_dots() {
        assert_eq!(concept_name("identity.person.email"), "IdentityPersonEmail");
        assert_eq!(
            concept_name("datetime.date.dmy_slash"),
            "DatetimeDateDmySlash"
        );
    }

    #[test]
    fn broad_types_map_to_ossie_builtins() {
        assert_eq!(builtin_for_broad_type(Some("BIGINT")), "Integer");
        assert_eq!(builtin_for_broad_type(Some("SMALLINT")), "Integer");
        assert_eq!(builtin_for_broad_type(Some("DOUBLE")), "Float");
        assert_eq!(builtin_for_broad_type(Some("DECIMAL")), "Decimal");
        assert_eq!(builtin_for_broad_type(Some("DATE")), "Date");
        assert_eq!(builtin_for_broad_type(Some("TIMESTAMPTZ")), "DateTime");
        assert_eq!(builtin_for_broad_type(Some("TIMESTAMP_NS")), "DateTime");
        assert_eq!(builtin_for_broad_type(Some("BOOLEAN")), "Boolean");
        // No Ossie built-in for these: the value stays a string.
        assert_eq!(builtin_for_broad_type(Some("TIME")), "String");
        assert_eq!(builtin_for_broad_type(Some("UUID")), "String");
        assert_eq!(builtin_for_broad_type(Some("STRUCT")), "String");
        assert_eq!(builtin_for_broad_type(None), "String");
    }
}
