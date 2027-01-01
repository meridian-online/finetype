//! Ordered `serde_json` wire format for `finetype_detail`.
//!
//! Serialises both flat scalar verdicts and recursive nested profile trees
//! through `serde_json` (guaranteeing valid JSON escaping for arbitrary struct
//! field names containing quotes, backslashes, or `#text`) while preserving:
//!
//! 1. Deterministic field order (`"type"` first, then `"confidence"`,
//!    `"duckdb_type"`, `"samples"`, optional `"disambiguation"`, `"votes"`,
//!    `"truncated"`, `"container"`, `"array_size"`, XML `"#text"` metadata,
//!    container children, and optional `"error"`).
//! 2. `": "` and `", "` spacing matching existing `finetype_detail` tests and
//!    documentation examples.
//! 3. Declared field/member order on `STRUCT`, `TUPLE`, and `UNION` nodes.

use std::io;

use finetype_model::column::ColumnVerdict;
use serde::ser::{SerializeMap, Serializer};
use serde::Serialize;

/// A `serde_json::ser::Formatter` that emits `": "` after object keys and
/// `", "` between entries, matching `finetype_detail`'s single-line wire format.
struct SpacedFormatter;

impl serde_json::ser::Formatter for SpacedFormatter {
    fn begin_array_value<W>(&mut self, writer: &mut W, first: bool) -> io::Result<()>
    where
        W: ?Sized + io::Write,
    {
        if first {
            Ok(())
        } else {
            writer.write_all(b", ")
        }
    }

    fn begin_object_key<W>(&mut self, writer: &mut W, first: bool) -> io::Result<()>
    where
        W: ?Sized + io::Write,
    {
        if first {
            Ok(())
        } else {
            writer.write_all(b", ")
        }
    }

    fn begin_object_value<W>(&mut self, writer: &mut W) -> io::Result<()>
    where
        W: ?Sized + io::Write,
    {
        writer.write_all(b": ")
    }
}

/// Serialises a slice of `(key, value)` pairs as a JSON object in exact slice
/// order without requiring `serde_json/preserve_order`.
#[derive(Debug, Clone, PartialEq)]
pub struct OrderedEntries<V>(pub Vec<(String, V)>);

impl<V: Serialize> Serialize for OrderedEntries<V> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut map = serializer.serialize_map(Some(self.0.len()))?;
        for (k, v) in &self.0 {
            map.serialize_entry(k, v)?;
        }
        map.end()
    }
}

/// Rounds a model confidence or vote score to three decimal places for display
/// parity with the previous `format_column_result_json` output.
fn round_3dp(v: f64) -> f64 {
    if v.is_finite() {
        (v * 1000.0).round() / 1000.0
    } else {
        0.0
    }
}

/// One node in `finetype_detail`'s JSON output tree.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct DetailNode {
    #[serde(rename = "type")]
    pub label: String,
    pub confidence: f64,
    pub duckdb_type: String,
    pub samples: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub disambiguation: Option<String>,
    /// The type predicted first, when the values failed its own rule and the
    /// label was replaced.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub vetoed_type: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub votes: Option<OrderedEntries<f64>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub truncated: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub container: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub array_size: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub xml_text: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub primary_field: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub primary_type: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fields: Option<OrderedEntries<DetailNode>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub element: Option<Box<DetailNode>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub keys: Option<Box<DetailNode>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub values: Option<Box<DetailNode>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub members: Option<OrderedEntries<DetailNode>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

impl DetailNode {
    /// Base leaf/container node with only the four required fields populated.
    pub fn leaf(
        label: impl Into<String>,
        confidence: f64,
        duckdb_type: String,
        samples: u64,
    ) -> Self {
        Self {
            label: label.into(),
            confidence,
            duckdb_type,
            samples,
            disambiguation: None,
            vetoed_type: None,
            votes: None,
            truncated: None,
            container: None,
            array_size: None,
            xml_text: None,
            primary_field: None,
            primary_type: None,
            fields: None,
            element: None,
            keys: None,
            values: None,
            members: None,
            error: None,
        }
    }

    /// Builds a leaf node from a column's verdict.
    pub fn from_verdict(verdict: &ColumnVerdict, duckdb_type: String) -> Self {
        let result = &verdict.result;
        let votes = result
            .vote_distribution
            .iter()
            .take(5)
            .map(|(label, frac)| (label.clone(), round_3dp(*frac as f64)))
            .collect();
        let mut node = Self::leaf(
            result.label.clone(),
            round_3dp(result.confidence as f64),
            duckdb_type,
            result.samples_used as u64,
        );
        node.disambiguation = result.disambiguation_rule.clone();
        node.vetoed_type = verdict.vetoed_type.clone();
        node.votes = Some(OrderedEntries(votes));
        node
    }

    /// Builds an error-bearing `unknown` leaf node.
    pub fn failed(duckdb_type: String, message: String) -> Self {
        let mut node = Self::leaf("unknown", 0.0, duckdb_type, 0);
        node.error = Some(message);
        node
    }
}

/// Serialises `node` to a valid JSON string with deterministic key order and
/// `": "` / `", "` spacing.
pub fn to_json_string(node: &DetailNode) -> String {
    let mut buf = Vec::with_capacity(256);
    let mut ser = serde_json::Serializer::with_formatter(&mut buf, SpacedFormatter);
    if node.serialize(&mut ser).is_ok() {
        String::from_utf8(buf).unwrap_or_else(|_| {
            r#"{"type": "unknown", "confidence": 0.0, "duckdb_type": "VARCHAR", "samples": 0}"#
                .to_string()
        })
    } else {
        r#"{"type": "unknown", "confidence": 0.0, "duckdb_type": "VARCHAR", "samples": 0}"#
            .to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flat_leaf_preserves_key_order_and_spacing() {
        let mut node = DetailNode::leaf("datetime.date.mdy_slash", 0.833, "DATE".into(), 4);
        node.disambiguation = Some("date_slash_disambiguation".into());
        node.votes = Some(OrderedEntries(vec![(
            "datetime.date.mdy_slash".into(),
            0.833,
        )]));
        let json = to_json_string(&node);
        assert!(
            json.starts_with(r#"{"type": "datetime.date.mdy_slash", "#),
            "{json}"
        );
        assert!(json.contains(r#""samples": 4, "#), "{json}");
        let parsed: serde_json::Value = serde_json::from_str(&json).expect("valid JSON");
        assert_eq!(parsed["type"], "datetime.date.mdy_slash");
        assert_eq!(parsed["samples"], 4);
        assert_eq!(parsed["disambiguation"], "date_slash_disambiguation");
    }

    #[test]
    fn nested_list_of_struct_and_special_field_names_round_trip() {
        let mut inner = DetailNode::leaf(
            "container.object.struct",
            1.0,
            r#"STRUCT("a""b" VARCHAR, "c\d" DATE)"#.into(),
            12,
        );
        inner.container = Some("struct");
        inner.fields = Some(OrderedEntries(vec![
            (
                r#"a"b"#.to_string(),
                DetailNode::leaf("identity.person.email", 0.99, "VARCHAR".into(), 12),
            ),
            (
                r#"c\d"#.to_string(),
                DetailNode::leaf("datetime.date.iso", 1.0, "DATE".into(), 12),
            ),
        ]));
        let mut outer = DetailNode::leaf(
            "container.array.list",
            1.0,
            r#"STRUCT("a""b" VARCHAR, "c\d" DATE)[]"#.into(),
            5,
        );
        outer.container = Some("list");
        outer.element = Some(Box::new(inner));

        let json = to_json_string(&outer);
        let parsed: serde_json::Value = serde_json::from_str(&json).expect("valid JSON");
        assert_eq!(parsed["container"], "list");
        assert_eq!(parsed["samples"], 5);
        assert_eq!(parsed["element"]["container"], "struct");
        assert_eq!(parsed["element"]["samples"], 12);
        assert_eq!(
            parsed["element"]["fields"][r#"a"b"#]["type"],
            "identity.person.email"
        );
        assert_eq!(
            parsed["element"]["fields"][r#"c\d"#]["type"],
            "datetime.date.iso"
        );
    }

    #[test]
    fn xml_text_and_truncated_fields_serialise_cleanly() {
        let mut node = DetailNode::leaf(
            "container.object.struct",
            1.0,
            r##"STRUCT("#text" VARCHAR, "@unit" VARCHAR)"##.into(),
            3,
        );
        node.container = Some("struct");
        node.xml_text = Some(true);
        node.primary_field = Some("#text");
        node.primary_type = Some("finance.currency.amount".into());
        node.truncated = Some(true);
        let json = to_json_string(&node);
        let parsed: serde_json::Value = serde_json::from_str(&json).expect("valid JSON");
        assert_eq!(parsed["xml_text"], true);
        assert_eq!(parsed["primary_field"], "#text");
        assert_eq!(parsed["primary_type"], "finance.currency.amount");
        assert_eq!(parsed["truncated"], true);
    }

    #[test]
    fn failed_node_carries_error_key() {
        let json = to_json_string(&DetailNode::failed(
            "VARCHAR".into(),
            "boom \"here\"".into(),
        ));
        let parsed: serde_json::Value = serde_json::from_str(&json).expect("valid JSON");
        assert_eq!(parsed["type"], "unknown");
        assert_eq!(parsed["confidence"], 0.0);
        assert_eq!(parsed["error"], "boom \"here\"");
    }
}
