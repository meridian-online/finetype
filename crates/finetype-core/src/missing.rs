//! When the literal `NA` means a missing value.
//!
//! R and many CSV writers use `NA` for a missing value, while `NA` is also North
//! America's continent code and Namibia's country code. So `NA` is missing in a
//! column of numbers or dates and a value everywhere else. `finetype profile`,
//! `finetype validate` and the DuckDB extension all read the rule from here.

use crate::fast_path::trim_sample;

/// The token R and many CSV writers use for a missing value.
pub const NA_TOKEN: &str = "NA";

/// Whether a cell holds exactly [`NA_TOKEN`], ignoring padding.
pub fn is_na(value: &str) -> bool {
    trim_sample(value) == NA_TOKEN
}

/// Whether a type holds numbers or dates: it is stored (`broad_type`) as a
/// number, date, time or timestamp, or it is a timestamp type kept as text.
pub fn is_number_or_date_type(label: &str, broad_type: Option<&str>) -> bool {
    let stored_as_number_or_date = broad_type.is_some_and(|broad_type| {
        matches!(
            broad_type.split('(').next().unwrap_or(broad_type).trim(),
            "SMALLINT"
                | "INTEGER"
                | "BIGINT"
                | "HUGEINT"
                | "FLOAT"
                | "DOUBLE"
                | "DECIMAL"
                | "DATE"
                | "TIME"
                | "TIMESTAMP"
                | "TIMESTAMP_NS"
                | "TIMESTAMPTZ"
        )
    });
    stored_as_number_or_date || label.starts_with("datetime.timestamp.")
}

/// Whether a value is a plain finite number. A column of nothing else holds
/// numbers whatever its type is stored as: postcodes and 0/1 flags are text and
/// booleans.
pub fn is_plain_number(value: &str) -> bool {
    trim_sample(value).parse::<f64>().is_ok_and(f64::is_finite)
}

/// Whether `label` names a number or date type. Read from
/// [`NUMBER_OR_DATE_LABELS`] rather than a `Taxonomy`, because validation runs
/// from a schema alone, with no `labels/` directory to load.
pub fn is_number_or_date_label(label: &str) -> bool {
    NUMBER_OR_DATE_LABELS.binary_search(&label).is_ok()
}

/// Every taxonomy label for which [`is_number_or_date_type`] holds, sorted. A
/// test compares it with `labels/*.yaml`.
pub const NUMBER_OR_DATE_LABELS: &[&str] = &[
    "datetime.component.year",
    "datetime.date.abbrev_month_no_comma",
    "datetime.date.abbreviated_month",
    "datetime.date.chinese_ymd",
    "datetime.date.compact_dmy",
    "datetime.date.compact_mdy",
    "datetime.date.compact_ym",
    "datetime.date.compact_ymd",
    "datetime.date.dmy_dash",
    "datetime.date.dmy_dash_abbrev",
    "datetime.date.dmy_dash_abbrev_short",
    "datetime.date.dmy_dot",
    "datetime.date.dmy_short_dot",
    "datetime.date.dmy_short_slash",
    "datetime.date.dmy_slash",
    "datetime.date.dmy_space_abbrev",
    "datetime.date.dmy_space_full",
    "datetime.date.full_month_no_comma",
    "datetime.date.iso",
    "datetime.date.iso_week",
    "datetime.date.jp_era_long",
    "datetime.date.jp_era_short",
    "datetime.date.julian",
    "datetime.date.korean_ymd",
    "datetime.date.long_full_month",
    "datetime.date.mdy_dash",
    "datetime.date.mdy_short_slash",
    "datetime.date.mdy_slash",
    "datetime.date.month_year_abbrev",
    "datetime.date.month_year_full",
    "datetime.date.month_year_slash",
    "datetime.date.ordinal",
    "datetime.date.short_dmy",
    "datetime.date.short_mdy",
    "datetime.date.short_ymd",
    "datetime.date.weekday_abbreviated_month",
    "datetime.date.weekday_dmy_full",
    "datetime.date.weekday_full_month",
    "datetime.date.year_month",
    "datetime.date.ymd_dot",
    "datetime.date.ymd_slash",
    "datetime.epoch.unix_microseconds",
    "datetime.epoch.unix_milliseconds",
    "datetime.epoch.unix_seconds",
    "datetime.period.quarter",
    "datetime.time.hm_12h",
    "datetime.time.hm_24h",
    "datetime.time.hms_12h",
    "datetime.time.hms_24h",
    "datetime.time.iso",
    "datetime.timestamp.clf",
    "datetime.timestamp.ctime",
    "datetime.timestamp.ctime_offset",
    "datetime.timestamp.ctime_tz",
    "datetime.timestamp.dmy_dash_24h",
    "datetime.timestamp.dmy_hm",
    "datetime.timestamp.dot_dmy_24h",
    "datetime.timestamp.dot_ymd_24h",
    "datetime.timestamp.epoch_nanoseconds",
    "datetime.timestamp.iso_8601",
    "datetime.timestamp.iso_8601_compact",
    "datetime.timestamp.iso_8601_micros_offset",
    "datetime.timestamp.iso_8601_microseconds",
    "datetime.timestamp.iso_8601_millis_offset",
    "datetime.timestamp.iso_8601_milliseconds",
    "datetime.timestamp.iso_8601_offset",
    "datetime.timestamp.iso_microseconds",
    "datetime.timestamp.iso_milliseconds",
    "datetime.timestamp.iso_minutes",
    "datetime.timestamp.iso_seconds",
    "datetime.timestamp.iso_space_zulu",
    "datetime.timestamp.mdy_12h",
    "datetime.timestamp.mdy_12h_seconds",
    "datetime.timestamp.mdy_24h",
    "datetime.timestamp.pg_short_offset",
    "datetime.timestamp.rfc_2822",
    "datetime.timestamp.rfc_2822_ordinal",
    "datetime.timestamp.rfc_3339",
    "datetime.timestamp.slash_ymd_24h",
    "datetime.timestamp.sql_microseconds",
    "datetime.timestamp.sql_microseconds_offset",
    "datetime.timestamp.sql_milliseconds",
    "datetime.timestamp.sql_minutes",
    "datetime.timestamp.sql_standard",
    "datetime.timestamp.sql_utc",
    "datetime.timestamp.syslog_bsd",
    "datetime.timestamp.ymd_12h",
    "finance.currency.amount",
    "finance.currency.amount_accounting",
    "finance.currency.amount_apostrophe",
    "finance.currency.amount_code_prefix",
    "finance.currency.amount_comma",
    "finance.currency.amount_comma_suffix",
    "finance.currency.amount_crypto",
    "finance.currency.amount_lakh",
    "finance.currency.amount_multisym",
    "finance.currency.amount_neg_trailing",
    "finance.currency.amount_nodecimal",
    "finance.currency.amount_space",
    "finance.rate.basis_points",
    "finance.rate.yield",
    "geography.coordinate.latitude",
    "geography.coordinate.longitude",
    "identity.person.height",
    "identity.person.weight",
    "representation.file.file_size",
    "representation.identifier.increment",
    "representation.numeric.decimal_number",
    "representation.numeric.decimal_number_comma",
    "representation.numeric.integer_number",
    "representation.numeric.percentage",
    "representation.numeric.scientific_notation",
    "representation.numeric.si_number",
    "technology.identifier.snowflake_id",
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn label_table_matches_the_taxonomy() {
        let labels = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../labels");
        let taxonomy = crate::Taxonomy::from_directory(&labels).expect("taxonomy loads");
        let mut expected: Vec<&str> = taxonomy
            .definitions()
            .filter(|(label, def)| is_number_or_date_type(label, def.broad_type.as_deref()))
            .map(|(label, _)| label.as_str())
            .collect();
        expected.sort_unstable();
        assert_eq!(
            NUMBER_OR_DATE_LABELS, expected,
            "NUMBER_OR_DATE_LABELS has drifted from labels/*.yaml"
        );
    }

    #[test]
    fn only_the_exact_token_is_na() {
        assert!(is_na("NA") && is_na(" NA\t"));
        for value in ["na", "N/A", "", "null", "None", "\u{a0}NA"] {
            assert!(!is_na(value), "{value:?}");
        }
    }

    #[test]
    fn plain_numbers_are_finite() {
        assert!(["1", "-1.5", "90210", " 2e3 "]
            .iter()
            .all(|v| is_plain_number(v)));
        assert!(!["inf", "NaN", "1,000", "A1", ""]
            .iter()
            .any(|v| is_plain_number(v)));
    }
}
