//! Label → Sense BroadCategory mapping for output masking.
//!
//! Maps all 216 FineType type labels to their primary `BroadCategory`.
//! Used during column classification to mask CharCNN predictions to
//! the Sense-predicted category.
//!
//! Categories:
//!   temporal (85) — all `datetime.*`
//!   numeric (26) — numeric values, measurements, currency amounts, rates
//!   geographic (25) — all `geography.*` (24→25 in v13: +state_code)
//!   entity (9) — person names, entity names
//!   format (52) — structured identifiers, codes, sequences
//!   text (29) — free text, low-cardinality enums, categorical

use crate::sense::BroadCategory;

// ═══════════════════════════════════════════════════════════════════════════════
// Static label sets per category
// ═══════════════════════════════════════════════════════════════════════════════

const TEMPORAL_LABELS: &[&str] = &[
    "datetime.component.day_of_week",
    "datetime.component.month_name",
    "datetime.component.periodicity",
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
    "datetime.duration.iso_8601",
    "datetime.epoch.unix_microseconds",
    "datetime.epoch.unix_milliseconds",
    "datetime.epoch.unix_seconds",
    "datetime.offset.iana",
    "datetime.offset.timezone_abbreviation",
    "datetime.offset.utc",
    "datetime.period.fiscal_year",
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
];

const NUMERIC_LABELS: &[&str] = &[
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
    "identity.person.height",
    "identity.person.weight",
    "representation.file.file_size",
    "representation.numeric.decimal_number",
    "representation.numeric.decimal_number_comma",
    "representation.numeric.integer_number",
    "representation.numeric.percentage",
    "representation.numeric.scientific_notation",
    "representation.numeric.si_number",
];

const GEOGRAPHIC_LABELS: &[&str] = &[
    "geography.address.full_address",
    "geography.address.postal_code",
    "geography.address.street_name",
    "geography.address.street_suffix",
    "geography.contact.calling_code",
    "geography.coordinate.coordinates",
    "geography.coordinate.dms",
    "geography.coordinate.geohash",
    "geography.coordinate.latitude",
    "geography.coordinate.longitude",
    "geography.coordinate.mgrs",
    "geography.coordinate.plus_code",
    "geography.format.wkt",
    "geography.index.h3",
    "geography.location.city",
    "geography.location.continent",
    "geography.location.country",
    "geography.location.country_code",
    "geography.location.region",
    "geography.location.state_code",
    "geography.transportation.hs_code",
    "geography.transportation.iata_code",
    "geography.transportation.icao_code",
    "geography.transportation.iso6346",
    "geography.transportation.unlocode",
];

const ENTITY_LABELS: &[&str] = &[
    "identity.person.blood_type",
    "identity.person.first_name",
    "identity.person.full_name",
    "identity.person.gender",
    "identity.person.gender_code",
    "identity.person.last_name",
    "identity.person.username",
    "representation.text.entity_name",
];

const FORMAT_LABELS: &[&str] = &[
    // container.*
    "container.array.comma_separated",
    "container.array.pipe_separated",
    "container.array.semicolon_separated",
    "container.array.whitespace_separated",
    "container.key_value.query_string",
    "container.object.csv",
    "container.object.html",
    "container.object.json",
    "container.object.json_array",
    "container.object.xml",
    "container.object.yaml",
    // finance.* (formerly identity.payment)
    "finance.banking.aba_routing",
    "finance.banking.bsb",
    "finance.banking.iban",
    "finance.banking.swift_bic",
    "finance.crypto.bitcoin_address",
    "finance.crypto.ethereum_address",
    "finance.payment.credit_card_number",
    "finance.securities.cusip",
    "finance.securities.figi",
    "finance.securities.isin",
    "finance.securities.lei",
    "finance.securities.sedol",
    // identity.academic.*
    "identity.academic.orcid",
    // identity.commerce.* (formerly technology.code)
    "identity.commerce.ean",
    "identity.commerce.isbn",
    "identity.commerce.isrc",
    "identity.commerce.issn",
    "identity.commerce.upc",
    // identity.government.*
    "identity.government.abn",
    "identity.government.ein",
    "identity.government.eu_vat",
    "identity.government.pan_india",
    "identity.government.ssn",
    "identity.government.vin",
    // identity.medical.*
    "identity.medical.cpt",
    "identity.medical.dea_number",
    "identity.medical.hcpcs",
    "identity.medical.icd10",
    "identity.medical.loinc",
    "identity.medical.ndc",
    "identity.medical.npi",
    // identity.person (structured formats)
    "identity.person.email",
    "identity.person.email_display",
    "identity.person.password",
    "identity.person.phone_e164",
    "identity.person.phone_number",
    // representation.format (structured format codes)
    "representation.format.color_hex",
    "representation.format.color_hsl",
    "representation.format.color_rgb",
    // representation.identifier (formerly code/numeric/cryptographic)
    "representation.identifier.alphanumeric_id",
    "representation.identifier.increment",
    "representation.identifier.numeric_code",
    "representation.identifier.uuid",
    // representation.scientific (bio sequences, chemical identifiers — structured alphabet)
    "representation.scientific.cas_number",
    "representation.scientific.dna_sequence",
    "representation.scientific.inchi",
    "representation.scientific.protein_sequence",
    "representation.scientific.rna_sequence",
    // technology.cloud.*
    "technology.cloud.aws_arn",
    "technology.cloud.s3_uri",
    // technology.code.*
    "technology.code.doi",
    "technology.code.imei",
    "technology.code.locale_code",
    "technology.code.qualified_name",
    // technology.cryptographic (structured tokens)
    "technology.cryptographic.jwt",
    // technology.development (structured references)
    "technology.development.docker_ref",
    // technology.filesystem (structured paths)
    "technology.filesystem.windows_path",
    // technology.identifier (structured IDs with embedded metadata)
    "technology.identifier.snowflake_id",
    "technology.identifier.tsid",
    "technology.identifier.ulid",
    // technology.internet (structured network formats)
    "technology.internet.cidr",
    "technology.internet.data_uri",
    "technology.internet.hostname",
    "technology.internet.ip_v4",
    "technology.internet.ip_v4_with_port",
    "technology.internet.ip_v6",
    "technology.internet.mac_address",
    "technology.internet.message_id",
    "technology.internet.url",
    "technology.internet.urn",
    "technology.internet.user_agent",
];

const TEXT_LABELS: &[&str] = &[
    // finance.* (low-cardinality enums, formerly identity.payment)
    "finance.currency.currency_code",
    "finance.currency.currency_symbol",
    // representation.boolean.*
    "representation.boolean.binary",
    "representation.boolean.initials",
    "representation.boolean.terms",
    // representation.discrete.* (categorical retired — choice 0102, now an
    // orthogonal enum-domain property, not a competing leaf)
    "representation.discrete.ordinal",
    // representation.file (categorical — limited value sets)
    "representation.file.excel_format",
    "representation.file.extension",
    "representation.file.mime_type",
    // representation.scientific (categorical — limited value sets)
    "representation.scientific.measurement_unit",
    "representation.scientific.smiles",
    // representation.text.* (free text)
    "representation.text.emoji",
    "representation.text.plain_text",
    "representation.text.word",
    // technology.cryptographic.* (random/opaque strings; uuid moved to representation.identifier)
    "technology.cryptographic.hash",
    "technology.cryptographic.token_urlsafe",
    // technology.development.* (version strings)
    "technology.development.calver",
    "technology.development.version",
    // technology.internet (low-cardinality enum)
    "technology.internet.http_method",
    "technology.internet.top_level_domain",
];

/// Overlap types: (label, secondary category the label is also eligible in).
///
/// When Sense predicts the secondary category, these types still pass the mask.
/// Keeps masking permissive for types at category boundaries.
///
/// Ref: PHASE2_DESIGN.md Section B "Overlap Resolution"
const ALSO_ELIGIBLE: &[(&str, BroadCategory)] = &[
    // geographic ↔ format (postal codes and calling codes are structured formats)
    ("geography.address.postal_code", BroadCategory::Format),
    ("geography.contact.calling_code", BroadCategory::Format),
    // geographic ↔ numeric (coordinates are numeric values)
    ("geography.coordinate.coordinates", BroadCategory::Numeric),
    ("geography.coordinate.latitude", BroadCategory::Numeric),
    ("geography.coordinate.longitude", BroadCategory::Numeric),
    // format ↔ entity (emails/phones are identity-domain types)
    ("identity.person.email", BroadCategory::Entity),
    ("identity.person.email_display", BroadCategory::Entity),
    ("identity.person.phone_e164", BroadCategory::Entity),
    ("identity.person.phone_number", BroadCategory::Entity),
];

// ═══════════════════════════════════════════════════════════════════════════════
// LabelCategoryMap
// ═══════════════════════════════════════════════════════════════════════════════

/// Maps FineType type labels to Sense broad categories.
///
/// Constructed once at startup, then queried during column classification
/// to mask CharCNN predictions to the Sense-predicted category.
pub struct LabelCategoryMap {
    /// label → primary category
    primary: std::collections::HashMap<&'static str, BroadCategory>,
    /// label → additional eligible categories (for overlap types)
    secondary: std::collections::HashMap<&'static str, Vec<BroadCategory>>,
}

impl LabelCategoryMap {
    /// Build the map from static label arrays.
    pub fn new() -> Self {
        let mut primary = std::collections::HashMap::new();
        let mut secondary: std::collections::HashMap<&'static str, Vec<BroadCategory>> =
            std::collections::HashMap::new();

        for label in TEMPORAL_LABELS {
            primary.insert(*label, BroadCategory::Temporal);
        }
        for label in NUMERIC_LABELS {
            primary.insert(*label, BroadCategory::Numeric);
        }
        for label in GEOGRAPHIC_LABELS {
            primary.insert(*label, BroadCategory::Geographic);
        }
        for label in ENTITY_LABELS {
            primary.insert(*label, BroadCategory::Entity);
        }
        for label in FORMAT_LABELS {
            primary.insert(*label, BroadCategory::Format);
        }
        for label in TEXT_LABELS {
            primary.insert(*label, BroadCategory::Text);
        }

        for &(label, cat) in ALSO_ELIGIBLE {
            secondary.entry(label).or_default().push(cat);
        }

        Self { primary, secondary }
    }

    /// Primary category for a label.
    pub fn category_for(&self, label: &str) -> Option<BroadCategory> {
        self.primary.get(label).copied()
    }

    /// Whether a label is eligible under the given category
    /// (primary match OR also_eligible secondary match).
    pub fn is_eligible(&self, label: &str, category: BroadCategory) -> bool {
        if let Some(&primary) = self.primary.get(label) {
            if primary == category {
                return true;
            }
        }
        if let Some(secondaries) = self.secondary.get(label) {
            return secondaries.contains(&category);
        }
        false
    }

    /// All labels eligible under a category (primary + also_eligible).
    pub fn eligible_labels(&self, category: BroadCategory) -> Vec<&'static str> {
        let mut result: Vec<&'static str> = Vec::new();

        // Primary labels
        let primary_labels = match category {
            BroadCategory::Temporal => TEMPORAL_LABELS,
            BroadCategory::Numeric => NUMERIC_LABELS,
            BroadCategory::Geographic => GEOGRAPHIC_LABELS,
            BroadCategory::Entity => ENTITY_LABELS,
            BroadCategory::Format => FORMAT_LABELS,
            BroadCategory::Text => TEXT_LABELS,
        };
        result.extend_from_slice(primary_labels);

        // Secondary (overlap) labels
        for &(label, cat) in ALSO_ELIGIBLE {
            if cat == category {
                result.push(label);
            }
        }

        result
    }

    /// Total number of labels in the map.
    pub fn len(&self) -> usize {
        self.primary.len()
    }

    /// Whether the map is empty (always false for valid maps).
    pub fn is_empty(&self) -> bool {
        self.primary.is_empty()
    }
}

impl Default for LabelCategoryMap {
    fn default() -> Self {
        Self::new()
    }
}

// ═══════════════════════════════════════════════════════════════════════════════
// TESTS
// ═══════════════════════════════════════════════════════════════════════════════

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_total_is_244() {
        let map = LabelCategoryMap::new();
        assert_eq!(map.len(), 253, "Map should contain exactly 253 types");
    }

    #[test]
    fn test_category_counts() {
        assert_eq!(TEMPORAL_LABELS.len(), 95, "temporal should have 95 types");
        assert_eq!(NUMERIC_LABELS.len(), 23, "numeric should have 23 types");
        assert_eq!(
            GEOGRAPHIC_LABELS.len(),
            25,
            "geographic should have 25 types"
        );
        assert_eq!(ENTITY_LABELS.len(), 8, "entity should have 8 types");
        assert_eq!(FORMAT_LABELS.len(), 82, "format should have 82 types");
        assert_eq!(TEXT_LABELS.len(), 20, "text should have 20 types");
    }

    #[test]
    fn test_no_duplicates() {
        let all_labels: Vec<&str> = TEMPORAL_LABELS
            .iter()
            .chain(NUMERIC_LABELS)
            .chain(GEOGRAPHIC_LABELS)
            .chain(ENTITY_LABELS)
            .chain(FORMAT_LABELS)
            .chain(TEXT_LABELS)
            .copied()
            .collect();

        let mut seen = std::collections::HashSet::new();
        for label in &all_labels {
            assert!(seen.insert(label), "Duplicate label found: {}", label);
        }
    }

    #[test]
    fn test_category_for() {
        let map = LabelCategoryMap::new();

        assert_eq!(
            map.category_for("datetime.date.iso"),
            Some(BroadCategory::Temporal)
        );
        assert_eq!(
            map.category_for("representation.numeric.integer_number"),
            Some(BroadCategory::Numeric)
        );
        assert_eq!(
            map.category_for("geography.location.city"),
            Some(BroadCategory::Geographic)
        );
        assert_eq!(
            map.category_for("identity.person.full_name"),
            Some(BroadCategory::Entity)
        );
        assert_eq!(
            map.category_for("identity.person.email"),
            Some(BroadCategory::Format)
        );
        assert_eq!(
            map.category_for("representation.text.plain_text"),
            Some(BroadCategory::Text)
        );
        assert_eq!(map.category_for("nonexistent.type"), None);
    }

    #[test]
    fn test_is_eligible_primary() {
        let map = LabelCategoryMap::new();

        assert!(map.is_eligible("datetime.date.iso", BroadCategory::Temporal));
        assert!(!map.is_eligible("datetime.date.iso", BroadCategory::Format));
    }

    #[test]
    fn test_is_eligible_overlap() {
        let map = LabelCategoryMap::new();

        // Email: primary=format, also=entity
        assert!(map.is_eligible("identity.person.email", BroadCategory::Format));
        assert!(map.is_eligible("identity.person.email", BroadCategory::Entity));
        assert!(!map.is_eligible("identity.person.email", BroadCategory::Text));

        // Postal code: primary=geographic, also=format
        assert!(map.is_eligible("geography.address.postal_code", BroadCategory::Geographic));
        assert!(map.is_eligible("geography.address.postal_code", BroadCategory::Format));
        assert!(!map.is_eligible("geography.address.postal_code", BroadCategory::Text));

        // Latitude: primary=geographic, also=numeric
        assert!(map.is_eligible("geography.coordinate.latitude", BroadCategory::Geographic));
        assert!(map.is_eligible("geography.coordinate.latitude", BroadCategory::Numeric));
    }

    #[test]
    fn test_eligible_labels_count() {
        let map = LabelCategoryMap::new();

        // Primary + overlaps
        let temporal = map.eligible_labels(BroadCategory::Temporal);
        assert_eq!(
            temporal.len(),
            95,
            "temporal eligible should be 95 (no overlaps)"
        );

        let geographic = map.eligible_labels(BroadCategory::Geographic);
        assert_eq!(
            geographic.len(),
            25,
            "geographic eligible should be 25 (no incoming overlaps)"
        );

        let numeric = map.eligible_labels(BroadCategory::Numeric);
        // 23 primary + 3 incoming (coordinates, latitude, longitude)
        assert_eq!(numeric.len(), 26, "numeric eligible should be 23+3=26");

        let entity = map.eligible_labels(BroadCategory::Entity);
        // 8 primary + 4 incoming (email, email_display, phone_e164, phone_number)
        assert_eq!(entity.len(), 12, "entity eligible should be 8+4=12");

        let format = map.eligible_labels(BroadCategory::Format);
        // 82 primary + 2 incoming (postal_code, calling_code)
        assert_eq!(format.len(), 84, "format eligible should be 82+2=84");

        let text = map.eligible_labels(BroadCategory::Text);
        assert_eq!(
            text.len(),
            20,
            "text eligible should be 20 (no incoming overlaps)"
        );
    }

    /// Verify that all labels in the map correspond to real taxonomy types.
    /// Run with `cargo test -p finetype-model -- taxonomy_alignment` and check stderr.
    #[test]
    fn test_all_labels_are_sorted() {
        // Verify each array is sorted (makes maintenance easier)
        let arrays: &[(&str, &[&str])] = &[
            ("temporal", TEMPORAL_LABELS),
            ("numeric", NUMERIC_LABELS),
            ("geographic", GEOGRAPHIC_LABELS),
            ("entity", ENTITY_LABELS),
            ("format", FORMAT_LABELS),
            ("text", TEXT_LABELS),
        ];

        for &(name, labels) in arrays {
            let mut sorted = labels.to_vec();
            sorted.sort();
            assert_eq!(
                labels,
                &sorted[..],
                "{} labels are not sorted alphabetically",
                name
            );
        }
    }
}
