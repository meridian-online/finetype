//! The taxonomy's Apache Ossie ontology validates against the vendored Ossie
//! ontology schema, and carries every type exactly once under a unique
//! concept name and IRI.

use finetype_core::ossie::{emit_ontology, FINETYPE_IRI_BASE};
use finetype_core::Taxonomy;
use std::collections::HashSet;
use std::path::{Path, PathBuf};

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap()
}

/// The vendored schema, with its two network references to Ossie's core
/// schema replaced by an empty schema (see `vendor/ossie/README.md`).
fn vendored_schema() -> serde_json::Value {
    let path = repo_root().join("vendor/ossie/ontology.json");
    let text = std::fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("read vendored schema {}: {e}", path.display()));
    let mut schema: serde_json::Value = serde_json::from_str(&text).expect("parse schema");
    fn strip_remote_refs(v: &mut serde_json::Value) {
        match v {
            serde_json::Value::Object(m) => {
                let remote = m
                    .get("$ref")
                    .and_then(|r| r.as_str())
                    .is_some_and(|r| r.starts_with("http"));
                if remote {
                    m.remove("$ref");
                }
                m.values_mut().for_each(strip_remote_refs);
            }
            serde_json::Value::Array(a) => a.iter_mut().for_each(strip_remote_refs),
            _ => {}
        }
    }
    strip_remote_refs(&mut schema);
    schema
}

#[test]
fn whole_taxonomy_ontology_conforms_to_the_ossie_schema() {
    let taxonomy = Taxonomy::embedded().expect("embedded taxonomy");
    let mut defs: Vec<_> = taxonomy.definitions().collect();
    defs.sort_by_key(|(k, _)| (*k).clone());
    let doc = emit_ontology(&defs, "test").expect("non-empty");

    let validator = jsonschema::validator_for(&vendored_schema()).expect("compile schema");
    let errors: Vec<String> = validator
        .iter_errors(&doc)
        .map(|e| format!("{} at {}", e, e.instance_path()))
        .collect();
    assert!(
        errors.is_empty(),
        "Ossie schema errors:\n{}",
        errors.join("\n")
    );

    // The remote references were stripped only because these keys are absent.
    assert!(doc.get("ai_context").is_none());
    assert!(doc.get("ontology_mappings").is_none());

    let concepts = doc["ontology"].as_array().unwrap();
    assert_eq!(concepts.len(), taxonomy.len(), "one concept per type");

    let builtins = [
        "Boolean", "Date", "DateTime", "Decimal", "Float", "Integer", "String",
    ];
    let mut names = HashSet::new();
    let mut iris = HashSet::new();
    for c in concepts {
        let name = c["concept"].as_str().unwrap();
        assert!(names.insert(name.to_string()), "duplicate concept {name}");
        assert!(!name.contains('.'), "dotted concept name {name}");
        assert_eq!(c["type"], "ValueType");

        let label = c["annotations"]["finetype:label"].as_str().unwrap();
        assert!(taxonomy.get(label).is_some(), "unknown label {label}");
        let iri = c["iri"].as_str().unwrap();
        assert_eq!(iri, format!("finetype:{label}"));
        assert!(iris.insert(iri.to_string()));

        // A value type must reach a built-in; every concept extends one directly.
        let extends = c["extends"].as_array().unwrap();
        assert_eq!(extends.len(), 1);
        assert!(builtins.contains(&extends[0].as_str().unwrap()));
    }
    assert_eq!(doc["prefixes"]["finetype"], FINETYPE_IRI_BASE);
}

#[test]
fn email_concept_carries_its_validation() {
    let taxonomy = Taxonomy::embedded().expect("embedded taxonomy");
    let key = "identity.person.email".to_string();
    let def = taxonomy.get(&key).expect("email type");
    let doc = emit_ontology(&[(&key, def)], "test").expect("non-empty");
    let c = &doc["ontology"][0];
    assert_eq!(c["concept"], "IdentityPersonEmail");
    assert_eq!(c["extends"], serde_json::json!(["String"]));
    assert!(
        c["annotations"]["finetype:validation"].is_object(),
        "validation travels in annotations: {c}"
    );
    assert!(c.get("requires").is_none());
}

#[test]
fn numeric_range_travels_with_the_validation() {
    let taxonomy = Taxonomy::embedded().expect("embedded taxonomy");
    let key = "geography.coordinate.latitude".to_string();
    let def = taxonomy.get(&key).expect("latitude type");
    let doc = emit_ontology(&[(&key, def)], "test").expect("non-empty");
    let v = &doc["ontology"][0]["annotations"]["finetype:validation"];
    assert_eq!(v["minimum"], serde_json::json!(-90.0), "{v}");
    assert_eq!(v["maximum"], serde_json::json!(90.0), "{v}");
    assert!(v.as_object().unwrap().values().all(|x| !x.is_null()));
}

#[test]
fn an_empty_selection_is_refused() {
    assert!(emit_ontology(&[], "test").is_err());
}
