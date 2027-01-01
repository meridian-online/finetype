//! A column's published type: the classifier's answer, checked against the
//! values it was made from.
//!
//! [`ColumnClassifier::classify_column_with_header`] says what a column looks
//! like. [`ColumnClassifier::profile_column`] is the one place that turns that
//! into the label a caller publishes. `finetype profile` and the DuckDB
//! extension's `finetype_profile` and `finetype_detail` all call it, so the same
//! values under the same column name get the same type from each. A step that can
//! change a column's label belongs here or below, never in one caller.

use super::*;
use finetype_core::missing::{is_na, is_number_or_date_type, is_plain_number};
use std::collections::HashSet;
use std::sync::OnceLock;

/// What a caller may ask of [`ColumnClassifier::profile_column`].
#[derive(Debug, Clone, Copy, Default)]
pub struct ProfileOptions<'a> {
    /// The column's declared type. It is published as given and the veto does
    /// not run.
    pub nomination: Option<&'a str>,
    /// Publish the classifier's label even when the values contradict it.
    pub skip_veto: bool,
}

/// A column's published type, and the evidence for it.
#[derive(Debug, Clone)]
pub struct ColumnVerdict {
    /// The classifier's result carrying the FINAL label, locale and rule.
    /// Confidence and votes stay the classifier's own.
    pub result: ColumnResult,
    /// Whether the label was declared by the caller rather than inferred.
    pub nominated: bool,
    /// Fraction of values passing the predicted type's validation. `None` when
    /// the type has no applicable validation or the veto did not run.
    pub validation_pass_rate: Option<f64>,
    /// The values contradicted the predicted type, so it was replaced.
    pub validation_vetoed: bool,
    /// The pass rate is below the threshold, but the type is not one whose
    /// validation is measured as safe to act on. Flagged, not replaced.
    pub validation_advisory_low: bool,
    /// The predicted type, when vetoed.
    pub vetoed_type: Option<String>,
    /// The values the verdict rests on, when `NA` cells were set aside as
    /// missing. `None` when every value was kept.
    pub kept_values: Option<Vec<String>>,
}

impl ColumnClassifier {
    /// Type a column from its non-null values and, where known, its name.
    ///
    /// `NA` is missing in a column of numbers or dates and a value everywhere
    /// else (North America, Namibia). What the column holds is decided from its
    /// other cells: typed with `NA` in it, a half-`NA` date column reads as
    /// country codes.
    pub fn profile_column(
        &self,
        values: &[String],
        header: Option<&str>,
        options: ProfileOptions<'_>,
    ) -> Result<ColumnVerdict, InferenceError> {
        let decide = |values: &[String]| -> Result<ColumnVerdict, InferenceError> {
            let result = match header {
                Some(header) => self.classify_column_with_header(values, header)?,
                None => self.classify_column(values)?,
            };
            Ok(decide_label(
                result,
                values,
                self.taxonomy.as_ref(),
                audited_safe(),
                options,
            ))
        };

        if let Some(rest) = values_without_na(values) {
            let verdict = decide(&rest)?;
            if is_number_or_date_column(&verdict.result.label, &rest, self.taxonomy.as_ref()) {
                return Ok(ColumnVerdict {
                    kept_values: Some(rest),
                    ..verdict
                });
            }
        }
        decide(values)
    }
}

/// The labels whose validation is measured as safe to veto on, parsed once.
fn audited_safe() -> &'static HashSet<String> {
    static SAFE: OnceLock<HashSet<String>> = OnceLock::new();
    SAFE.get_or_init(finetype_core::audited_safe_labels)
}

/// Decide a column's final label.
///
/// **A nomination is taken as given.** With one, the label is the nominated one
/// and the validation-as-veto does not run: the veto's job is to stop the model
/// asserting a type the data contradicts, and there is no model assertion here
/// to stop. A person who declares a column's type has said what it IS; data
/// that has drifted from it is a `finetype_validate` finding against the schema, not
/// grounds for FineType to publish a different type than the one it was told.
/// Any locale inferred against the discarded classifier label is dropped for
/// the same reason, and likewise when the veto overturns a prediction.
///
/// Without one, the veto is evaluated against the predicted label, and a hard
/// veto resolves into a residual.
fn decide_label(
    mut result: ColumnResult,
    values: &[String],
    taxonomy: Option<&Taxonomy>,
    safe: &HashSet<String>,
    options: ProfileOptions<'_>,
) -> ColumnVerdict {
    if let Some(label) = options.nomination {
        result.label = label.to_string();
        result.detected_locale = None;
        return ColumnVerdict {
            result,
            nominated: true,
            validation_pass_rate: None,
            validation_vetoed: false,
            validation_advisory_low: false,
            vetoed_type: None,
            kept_values: None,
        };
    }

    let veto = taxonomy.filter(|_| !options.skip_veto).map(|taxonomy| {
        let present: Vec<Option<&str>> = values.iter().map(|v| Some(v.as_str())).collect();
        let veto = finetype_core::evaluate_validation_veto(&result.label, &present, taxonomy, safe);
        let fallback = veto
            .vetoed
            .then(|| veto_fallback(&result.label, &present, taxonomy))
            .flatten();
        (veto, fallback)
    });
    let Some((veto, fallback)) = veto else {
        return ColumnVerdict {
            result,
            nominated: false,
            validation_pass_rate: None,
            validation_vetoed: false,
            validation_advisory_low: false,
            vetoed_type: None,
            kept_values: None,
        };
    };

    let mut vetoed_type = None;
    if veto.vetoed {
        result.detected_locale = None;
        let label = match fallback {
            Some((label, rule)) => {
                result.disambiguation_applied = true;
                result.disambiguation_rule = Some(rule.to_string());
                label
            }
            None => "unknown",
        };
        vetoed_type = Some(std::mem::replace(&mut result.label, label.to_string()));
    }
    ColumnVerdict {
        result,
        nominated: false,
        validation_pass_rate: veto.pass_rate,
        validation_vetoed: veto.vetoed,
        validation_advisory_low: veto.advisory_low,
        vetoed_type,
        kept_values: None,
    }
}

/// The label a HARD-vetoed column falls back to, with the rule's name. `None`
/// leaves it `unknown`.
///
/// The value shape decides between the residual labels (generic id, vocabulary,
/// plain number), the precedence decision the flat Sense head cannot express.
/// `FINETYPE_NO_VETO_FALLBACK=1` turns the fallback off. A column vetoed off a
/// date or time label whose values still pass another date or time label, or
/// carry a valid clock time beside a delimited date or an English month name
/// even when no taxonomy leaf matches, is a date or timestamp rather than an
/// identifier or word, so it stays `unknown`.
fn veto_fallback(
    vetoed: &str,
    values: &[Option<&str>],
    taxonomy: &Taxonomy,
) -> Option<(&'static str, &'static str)> {
    if std::env::var("FINETYPE_NO_VETO_FALLBACK").is_ok_and(|v| v == "1")
        || finetype_core::reads_as_other_datetime(vetoed, values, taxonomy)
    {
        return None;
    }
    let fallback = finetype_core::veto_shape_fallback(values)?;
    // Re-asserting the SAME label the veto rejected is normally circular, so a
    // fallback equal to it is refused. The one exception is the
    // `alphanumeric_id` id residual: its validation pattern requires a LETTER,
    // so it hard-vetoes columns the shape detector independently confirms are
    // ids (`CONV_FWD…<…>`, out of the pattern's charset). The shape signal and
    // the strict pattern legitimately disagree, so the shape detector's id
    // verdict is allowed to stand.
    if fallback.ends_with("alphanumeric_id") {
        Some((fallback, "veto_fallback:id"))
    } else if fallback != vetoed {
        Some((fallback, "veto_fallback:vocab"))
    } else {
        None
    }
}

/// The column's values without its `NA` cells, when `NA` could mean missing
/// there: some cell is `NA`, and at least 90% of the others contain a digit, as
/// numbers and dates do. `None` keeps `NA` as a value without classifying the
/// column a second time, which is the answer for a column of continent or
/// country codes.
fn values_without_na(values: &[String]) -> Option<Vec<String>> {
    // Counted before anything is cloned: most columns hold no `NA`.
    if !values.iter().any(|v| is_na(v)) {
        return None;
    }
    let (mut others, mut with_digit) = (0usize, 0usize);
    for value in values.iter().filter(|v| !is_na(v)) {
        others += 1;
        with_digit += usize::from(value.chars().any(char::is_numeric));
    }
    if others == 0 || with_digit * 10 < others * 9 {
        return None;
    }
    Some(values.iter().filter(|v| !is_na(v)).cloned().collect())
}

/// Whether a column typed `label` holds numbers or dates, so that an `NA`
/// beside its `values` means missing. True when the type is stored as a number,
/// date, time or timestamp, when it is a timestamp type kept as text, or when
/// every value is a plain number (digit codes such as postcodes are typed as
/// text).
fn is_number_or_date_column(label: &str, values: &[String], taxonomy: Option<&Taxonomy>) -> bool {
    let broad_type = taxonomy
        .and_then(|t| t.get(label))
        .and_then(|def| def.broad_type.as_deref());
    is_number_or_date_type(label, broad_type) || values.iter().all(|v| is_plain_number(v))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::inference::MockClassifier;

    fn strings(values: &[&str]) -> Vec<String> {
        values.iter().map(|v| v.to_string()).collect()
    }

    fn labels_taxonomy() -> Taxonomy {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../labels");
        let mut taxonomy = Taxonomy::from_directory(dir).expect("load labels");
        taxonomy.compile_validators();
        taxonomy.compile_locale_validators();
        taxonomy
    }

    fn predicted(label: &str) -> ColumnResult {
        ColumnResult {
            label: label.to_string(),
            confidence: 0.9,
            vote_distribution: vec![(label.to_string(), 0.9)],
            disambiguation_applied: false,
            disambiguation_rule: Some("multi-branch".to_string()),
            samples_used: 4,
            detected_locale: Some("EN_US".to_string()),
            is_generic: false,
            column_features: None,
        }
    }

    /// The verdict on a column the classifier called `label`.
    fn decide(label: &str, values: &[&str], options: ProfileOptions<'_>) -> ColumnVerdict {
        decide_label(
            predicted(label),
            &strings(values),
            Some(&labels_taxonomy()),
            audited_safe(),
            options,
        )
    }

    const NOT_BLOOD_TYPES: [&str; 6] = [
        "per Annum",
        "per Day",
        "per Annum",
        "per Hour",
        "per Annum",
        "per Day",
    ];

    #[test]
    fn a_label_every_value_fails_becomes_the_residual_the_values_fit() {
        let blood_type = "identity.person.blood_type";
        let verdict = decide(blood_type, &NOT_BLOOD_TYPES, ProfileOptions::default());
        assert_eq!(verdict.result.label, "representation.text.word");
        assert_eq!(
            verdict.result.disambiguation_rule.as_deref(),
            Some("veto_fallback:vocab")
        );
        assert_eq!(verdict.result.detected_locale, None);
        assert!(verdict.validation_vetoed);
        assert_eq!(verdict.vetoed_type.as_deref(), Some(blood_type));
        assert_eq!(verdict.validation_pass_rate, Some(0.0));

        let kept = decide(
            blood_type,
            &NOT_BLOOD_TYPES,
            ProfileOptions {
                skip_veto: true,
                ..Default::default()
            },
        );
        assert_eq!(kept.result.label, blood_type);
        assert!(!kept.validation_vetoed);
        assert_eq!(kept.result.detected_locale.as_deref(), Some("EN_US"));
    }

    #[test]
    fn a_label_the_values_fit_stands() {
        let verdict = decide(
            "identity.person.email",
            &["ada@example.com", "grace@example.org"],
            ProfileOptions::default(),
        );
        assert_eq!(verdict.result.label, "identity.person.email");
        assert!(!verdict.nominated && !verdict.validation_vetoed);
        assert_eq!(verdict.vetoed_type, None);
        assert_eq!(verdict.result.detected_locale.as_deref(), Some("EN_US"));
    }

    #[test]
    fn a_date_vetoed_off_another_format_stays_unknown() {
        let predicted = "datetime.date.dmy_space_full";
        let verdict = decide(
            predicted,
            &["Aug 10, 2020", "Aug 9, 2020", "Aug 8, 2020", "Aug 7, 2020"],
            ProfileOptions::default(),
        );
        assert_eq!(verdict.result.label, "unknown");
        assert_eq!(verdict.vetoed_type.as_deref(), Some(predicted));
        assert_eq!(
            verdict.result.disambiguation_rule.as_deref(),
            Some("multi-branch")
        );
        // Eight-digit figures parse as no date, so they keep the integer fallback.
        let verdict = decide(
            "datetime.date.compact_dmy",
            &["17250000", "71132000", "25012600", "21601092"],
            ProfileOptions::default(),
        );
        assert_eq!(
            verdict.result.label,
            "representation.numeric.integer_number"
        );
    }

    #[test]
    fn the_data_cannot_overturn_a_nomination() {
        // Inferred, this column is vetoed (the first test above). Nominated, it
        // keeps the label, and the nominated label is not the predicted one, so
        // this cannot pass by publishing the prediction.
        let verdict = decide(
            "representation.text.plain_text",
            &NOT_BLOOD_TYPES,
            ProfileOptions {
                nomination: Some("identity.person.blood_type"),
                ..Default::default()
            },
        );
        assert_eq!(verdict.result.label, "identity.person.blood_type");
        assert!(verdict.nominated);
        // A locale inferred against the discarded prediction goes with it.
        assert_eq!(verdict.result.detected_locale, None);
        assert!(!verdict.validation_vetoed && !verdict.validation_advisory_low);
        assert_eq!(verdict.validation_pass_rate, None);
        assert_eq!(verdict.vetoed_type, None);
    }

    /// IDs in braces stay IDs through the Sharpen stage and the veto after it,
    /// however often each repeats.
    #[test]
    fn braced_ids_stay_ids_through_the_veto() {
        const ID: &str = "representation.identifier.alphanumeric_id";
        let ids: Vec<String> = (0..100)
            .map(|i| format!("{{50D10B83-B032-B8D0-E063-4704A8C08D{i:02}}}"))
            .collect();
        let mut c = ColumnClassifier::with_defaults(Box::new(MockClassifier::new("unknown")));
        c.set_taxonomy(labels_taxonomy());
        for sense in [ID, "geography.coordinate.coordinates"] {
            for distinct in [100, 20, 3, 1] {
                let column: Vec<String> = (0..100).map(|i| ids[i % distinct].clone()).collect();
                let sharpened = c
                    .compose_from_sense("transaction_id", &column, sense, 1.0)
                    .expect("sharpen");
                let verdict = decide_label(
                    sharpened,
                    &column,
                    c.taxonomy.as_ref(),
                    audited_safe(),
                    ProfileOptions::default(),
                );
                assert_eq!(verdict.result.label, ID, "{distinct} distinct from {sense}");
            }
        }
    }

    #[test]
    fn profile_column_sets_na_aside_and_applies_the_veto() {
        let classifier = |label: &str| {
            let mut c = ColumnClassifier::with_defaults(Box::new(MockClassifier::new(label)));
            c.set_taxonomy(labels_taxonomy());
            c
        };
        let dates = strings(&["2024-01-05", "NA", "2024-01-06", "2024-01-07"]);
        let verdict = classifier("datetime.date.iso")
            .profile_column(&dates, None, ProfileOptions::default())
            .expect("profile");
        assert_eq!(verdict.result.label, "datetime.date.iso");
        assert_eq!(
            verdict.kept_values,
            Some(strings(&["2024-01-05", "2024-01-06", "2024-01-07"]))
        );
        assert_eq!(verdict.result.samples_used, 3);

        // Continent codes keep `NA`: it is North America.
        let verdict = classifier("geography.location.continent")
            .profile_column(
                &strings(&["EU", "NA", "AS", "EU"]),
                None,
                ProfileOptions::default(),
            )
            .expect("profile");
        assert_eq!(verdict.kept_values, None);
    }

    #[test]
    fn na_is_set_aside_only_beside_values_with_digits() {
        assert_eq!(
            values_without_na(&strings(&["2024-01-05", "NA", "2024-01-06"])),
            Some(strings(&["2024-01-05", "2024-01-06"]))
        );
        // Continent codes: `NA` is North America.
        assert_eq!(values_without_na(&strings(&["EU", "NA", "AS"])), None);
        // Nothing but `NA`, and no `NA` at all.
        assert_eq!(values_without_na(&strings(&["NA", "NA"])), None);
        assert_eq!(values_without_na(&strings(&["1", "2"])), None);
        // Only the exact token counts.
        assert_eq!(values_without_na(&strings(&["1", "N/A", "na"])), None);
    }

    #[test]
    fn number_and_date_columns_are_recognised_by_type_or_by_value() {
        let taxonomy = labels_taxonomy();
        let is = |label: &str, values: &[&str]| {
            is_number_or_date_column(label, &strings(values), Some(&taxonomy))
        };
        assert!(is("datetime.date.iso", &["2024-01-05"]));
        assert!(is("representation.numeric.decimal_number", &["1.5"]));
        // Digit codes and one timestamp type are stored as text.
        assert!(is("geography.address.postal_code", &["90210", "10001"]));
        // 0/1 flags are numbers; true/false flags are not.
        assert!(is("representation.boolean.binary", &["0", "1"]));
        assert!(!is("representation.boolean.terms", &["true", "false"]));
        assert!(is(
            "datetime.timestamp.ctime_tz",
            &["Mon Jan 15 10:30:00 PDT 2024"]
        ));
        assert!(!is(
            "representation.identifier.alphanumeric_id",
            &["A1", "B2"]
        ));
        assert!(!is("geography.location.country_code", &["DE", "ZA"]));
    }
}
