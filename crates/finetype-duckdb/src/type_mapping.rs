//! Maps finetype semantic labels to recommended DuckDB types.
//!
//! This module provides the `to_duckdb_type()` function which maps each of the
//! 151 finetype labels to the most appropriate DuckDB logical type. These mappings
//! represent the optimal CAST target for each detected type.

/// Map a finetype label to the recommended DuckDB logical type.
///
/// Returns the DuckDB type name (e.g., "INET", "UUID", "TIMESTAMP") that best
/// represents the semantic type. Falls back to "VARCHAR" for unrecognized labels.
pub fn to_duckdb_type(label: &str) -> &'static str {
    match label {
        // ── datetime.date ──────────────────────────────────────────────
        "datetime.date.iso"
        | "datetime.date.mdy_slash"
        | "datetime.date.dmy_slash"
        | "datetime.date.dmy_dot"
        | "datetime.date.long_full_month"
        | "datetime.date.abbreviated_month"
        | "datetime.date.weekday_full_month"
        | "datetime.date.weekday_abbreviated_month"
        | "datetime.date.ordinal"
        | "datetime.date.julian"
        | "datetime.date.iso_week"
        | "datetime.date.compact_ymd"
        | "datetime.date.compact_mdy"
        | "datetime.date.compact_dmy"
        | "datetime.date.short_ymd"
        | "datetime.date.short_mdy"
        | "datetime.date.short_dmy" => "DATE",

        // ── datetime.time ──────────────────────────────────────────────
        "datetime.time.hm_24h"
        | "datetime.time.hms_24h"
        | "datetime.time.hm_12h"
        | "datetime.time.hms_12h"
        | "datetime.time.iso" => "TIME",

        // ── datetime.timestamp ─────────────────────────────────────────
        "datetime.timestamp.iso_8601"
        | "datetime.timestamp.iso_8601_compact"
        | "datetime.timestamp.iso_8601_microseconds"
        | "datetime.timestamp.iso_microseconds"
        | "datetime.timestamp.mdy_12h"
        | "datetime.timestamp.mdy_12h_seconds"
        | "datetime.timestamp.mdy_24h"
        | "datetime.timestamp.dmy_hm"
        | "datetime.timestamp.dmy_dash_24h"
        | "datetime.timestamp.ymd_12h"
        | "datetime.timestamp.sql_standard" => "TIMESTAMP",

        "datetime.timestamp.iso_8601_offset"
        | "datetime.timestamp.rfc_2822"
        | "datetime.timestamp.rfc_2822_ordinal"
        | "datetime.timestamp.rfc_3339"
        | "datetime.timestamp.sql_utc"
        | "datetime.timestamp.ctime_offset" => "TIMESTAMPTZ",
        "datetime.timestamp.ctime_tz" => "VARCHAR",
        "datetime.timestamp.epoch_nanoseconds" => "TIMESTAMP_NS",

        // ── datetime.epoch ─────────────────────────────────────────────
        "datetime.epoch.unix_seconds"
        | "datetime.epoch.unix_milliseconds"
        | "datetime.epoch.unix_microseconds" => "TIMESTAMPTZ",

        // ── datetime.duration ──────────────────────────────────────────
        "datetime.duration.iso_8601" => "INTERVAL",

        // ── datetime.component ─────────────────────────────────────────
        "datetime.component.year" => "INTEGER",
        "datetime.component.day_of_month" => "INTEGER",
        // century removed in taxonomy revision v0.5.1
        "datetime.component.day_of_week" => "VARCHAR",
        "datetime.component.month_name" => "VARCHAR",
        "datetime.component.periodicity" => "VARCHAR",

        // ── datetime.offset ────────────────────────────────────────────
        "datetime.offset.utc" | "datetime.offset.iana" => "VARCHAR",

        // ── technology.internet ────────────────────────────────────────
        "technology.internet.ip_v4"
        | "technology.internet.ip_v6"
        | "technology.internet.ip_v4_with_port" => "INET",
        "technology.internet.mac_address" => "VARCHAR",
        "technology.internet.url"
        | "technology.internet.uri"
        | "technology.internet.slug"
        | "technology.internet.hostname"
        | "technology.internet.top_level_domain"
        | "technology.internet.user_agent" => "VARCHAR",
        "technology.internet.http_method" => "VARCHAR",

        // ── technology.cryptographic ───────────────────────────────────
        "technology.cryptographic.hash" | "technology.cryptographic.token_urlsafe" => "VARCHAR",

        // ── technology.development ─────────────────────────────────────
        "technology.development.boolean" => "BOOLEAN", // legacy label
        "technology.development.version"
        | "technology.development.calver"
        | "technology.development.programming_language"
        | "technology.development.software_license"
        | "technology.development.os"
        | "technology.development.stage" => "VARCHAR",

        // ── technology.hardware ────────────────────────────────────────
        "technology.hardware.cpu" | "technology.hardware.generation" => "VARCHAR",

        // ── identity.commerce (moved from technology.code in v0.5.1) ──
        "identity.commerce.ean" | "identity.commerce.isbn" | "identity.commerce.issn" => "VARCHAR",

        // ── technology.code / identifier ───────────────────────────────
        "technology.code.imei" | "technology.code.locale_code" | "technology.code.pin" => "VARCHAR",
        "technology.identifier.snowflake_id" => "TIMESTAMP",

        // ── geography.format ───────────────────────────────────────────
        "geography.format.geometry" => "GEOMETRY",

        // ── geography.coordinate ───────────────────────────────────────
        "geography.coordinate.latitude" | "geography.coordinate.longitude" => "DOUBLE",
        "geography.coordinate.coordinates" => "STRUCT",

        // ── geography.location ─────────────────────────────────────────
        "geography.location.city"
        | "geography.location.country"
        | "geography.location.country_code"
        | "geography.location.continent"
        | "geography.location.region" => "VARCHAR",

        // ── geography.address ──────────────────────────────────────────
        "geography.address.full_address" | "geography.address.street_name" => "VARCHAR",
        "geography.address.postal_code" | "geography.address.street_suffix" => "VARCHAR",

        // ── geography.contact ──────────────────────────────────────────
        "geography.contact.calling_code" => "VARCHAR",

        // ── geography.transportation ───────────────────────────────────
        "geography.transportation.iata_code" | "geography.transportation.icao_code" => "VARCHAR",

        // ── identity.person ────────────────────────────────────────────
        "identity.person.first_name"
        | "identity.person.last_name"
        | "identity.person.full_name"
        | "identity.person.username"
        | "identity.person.email"
        | "identity.person.phone_number"
        | "identity.person.password"
        | "identity.person.gender"
        | "identity.person.gender_code"
        | "identity.person.nationality"
        | "identity.person.occupation"
        | "identity.person.blood_type" => "VARCHAR",
        "identity.person.height" | "identity.person.weight" => "DOUBLE",

        // ── identity.academic ──────────────────────────────────────────
        "identity.academic.degree" | "identity.academic.university" => "VARCHAR",

        // ── finance.* (moved from identity.payment in v0.5.1) ─────────
        "finance.banking.swift_bic"
        | "finance.banking.iban"
        | "finance.payment.credit_card_number"
        | "finance.payment.credit_card_network"
        | "finance.securities.cusip"
        | "finance.securities.isin"
        | "finance.securities.sedol"
        | "finance.securities.lei"
        | "finance.crypto.bitcoin_address"
        | "finance.crypto.ethereum_address"
        | "finance.currency.currency_code"
        | "finance.currency.currency_symbol" => "VARCHAR",

        // ── representation.numeric ─────────────────────────────────────
        "representation.numeric.integer_number" => "BIGINT",
        "representation.numeric.decimal_number"
        | "representation.numeric.percentage"
        | "representation.numeric.scientific_notation" => "DOUBLE",

        // ── representation.text ────────────────────────────────────────
        "representation.text.word"
        | "representation.text.plain_text"
        | "representation.text.emoji"
        | "representation.text.color_hex"
        | "representation.text.color_rgb" => "VARCHAR",

        // ── representation.file ────────────────────────────────────────
        "representation.file.file_size" => "BIGINT",
        "representation.file.extension" | "representation.file.mime_type" => "VARCHAR",

        // ── representation.scientific ──────────────────────────────────
        "representation.scientific.dna_sequence"
        | "representation.scientific.rna_sequence"
        | "representation.scientific.protein_sequence"
        | "representation.scientific.measurement_unit" => "VARCHAR",

        // ── representation.boolean ───────────────────────────────────
        "representation.boolean.binary"
        | "representation.boolean.initials"
        | "representation.boolean.terms" => "BOOLEAN",

        // ── representation.discrete ────────────────────────────────
        // ENUM broad_type in taxonomy, but extension can't CREATE TYPE
        "representation.discrete.categorical" | "representation.discrete.ordinal" => "VARCHAR",

        // ── representation.identifier ────────────────────────────────
        "representation.identifier.uuid" => "UUID",
        "representation.identifier.alphanumeric_id" | "representation.identifier.numeric_code" => {
            "VARCHAR"
        }
        "representation.identifier.increment" => "BIGINT",

        // ── container.object ───────────────────────────────────────────
        "container.object.json" | "container.object.json_array" => "JSON",
        "container.object.struct" => "STRUCT",
        "container.object.variant" => "VARIANT",
        "container.object.union" => "UNION",
        "container.object.xml" | "container.object.yaml" | "container.object.csv" => "VARCHAR",

        // ── container.array ────────────────────────────────────────────
        "container.array.list" => "LIST",
        "container.array.comma_separated"
        | "container.array.pipe_separated"
        | "container.array.semicolon_separated"
        | "container.array.whitespace_separated" => "VARCHAR",

        // ── container.key_value ────────────────────────────────────────
        "container.key_value.map" => "MAP",
        "container.key_value.query_string" => "VARCHAR",

        // ── Fallback ───────────────────────────────────────────────────
        _ => "VARCHAR",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_known_types() {
        assert_eq!(to_duckdb_type("technology.internet.ip_v4"), "INET");
        assert_eq!(to_duckdb_type("representation.identifier.uuid"), "UUID");
        assert_eq!(to_duckdb_type("datetime.date.iso"), "DATE");
        assert_eq!(to_duckdb_type("datetime.timestamp.rfc_3339"), "TIMESTAMPTZ");
        assert_eq!(to_duckdb_type("container.object.json"), "JSON");
        assert_eq!(
            to_duckdb_type("representation.numeric.integer_number"),
            "BIGINT"
        );
        assert_eq!(to_duckdb_type("geography.coordinate.latitude"), "DOUBLE");
        assert_eq!(to_duckdb_type("technology.development.boolean"), "BOOLEAN");
        // new boolean subtypes
        assert_eq!(to_duckdb_type("representation.boolean.binary"), "BOOLEAN");
        assert_eq!(to_duckdb_type("representation.boolean.initials"), "BOOLEAN");
        assert_eq!(to_duckdb_type("representation.boolean.terms"), "BOOLEAN");
        assert_eq!(to_duckdb_type("representation.file.file_size"), "BIGINT");
        assert_eq!(
            to_duckdb_type("technology.identifier.snowflake_id"),
            "TIMESTAMP"
        );
        assert_eq!(to_duckdb_type("datetime.epoch.unix_seconds"), "TIMESTAMPTZ");
        assert_eq!(
            to_duckdb_type("datetime.epoch.unix_milliseconds"),
            "TIMESTAMPTZ"
        );
        assert_eq!(
            to_duckdb_type("datetime.epoch.unix_microseconds"),
            "TIMESTAMPTZ"
        );
        assert_eq!(
            to_duckdb_type("datetime.timestamp.epoch_nanoseconds"),
            "TIMESTAMP_NS"
        );
        assert_eq!(to_duckdb_type("geography.coordinate.coordinates"), "STRUCT");
        assert_eq!(to_duckdb_type("container.object.struct"), "STRUCT");
        assert_eq!(to_duckdb_type("container.array.list"), "LIST");
        assert_eq!(to_duckdb_type("container.key_value.map"), "MAP");
        assert_eq!(to_duckdb_type("container.object.variant"), "VARIANT");
        assert_eq!(to_duckdb_type("container.object.union"), "UNION");
        assert_eq!(to_duckdb_type("geography.format.geometry"), "GEOMETRY");
    }

    #[test]
    fn test_unknown_fallback() {
        assert_eq!(to_duckdb_type("some.unknown.type"), "VARCHAR");
        assert_eq!(to_duckdb_type(""), "VARCHAR");
    }
}
