//! A specific type stands only when the column's values support it.
//!
//! The model can state a specific type with high confidence on values that could
//! not be that type: airport names as addresses, clinical trial numbers as VAT
//! numbers. Each check here says what counts as support for one type, and a
//! column without it falls back to the generic type its values fit. The checks
//! only ever demote. They run after the header hints and every guard, and the two
//! rules that follow (compact dates, usernames) restore no label refused here.
//! What each one asks for, and why, is in `docs/REAL_FILE_LOOP.md`.
//!
//! A header may keep a city, country or region, because a right column can fail
//! those checks: no list holds every town, or names in every language. It never
//! supplies support for the other types.

use super::guards::value_is_place;
use super::*;
use finetype_core::missing::is_plain_number;
use std::collections::HashSet;
use std::sync::LazyLock;

/// Prefixes an EU VAT number can carry: the member states' codes, with `EL` for
/// Greece and `XI` for Northern Ireland (Directive 2006/112/EC, Article 215).
const EU_VAT_PREFIXES: [&str; 28] = [
    "AT", "BE", "BG", "CY", "CZ", "DE", "DK", "EE", "EL", "ES", "FI", "FR", "HR", "HU", "IE", "IT",
    "LT", "LU", "LV", "MT", "NL", "PL", "PT", "RO", "SE", "SI", "SK", "XI",
];

/// Words a region's name carries, for the one-value column no list can settle
/// (`ST JOHNS COUNTY`, `London Borough of Barnet`).
const PLACE_WORDS: [&str; 16] = [
    "borough",
    "canton",
    "city",
    "council",
    "county",
    "department",
    "district",
    "governorate",
    "oblast",
    "parish",
    "prefecture",
    "province",
    "region",
    "state",
    "territory",
    "valley",
];

impl ColumnClassifier {
    /// Demote a specific label the values do not support.
    pub(crate) fn specific_type_support(
        &self,
        result: &mut ColumnResult,
        header: &str,
        sample: &[String],
    ) {
        let values = non_empty_trimmed(sample);
        if values.len() < 3 {
            return;
        }
        let (rule, supported) = match result.label.as_str() {
            "geography.address.full_address" => (
                "address_support",
                at_least_half(&values, supports_full_address),
            ),
            "geography.address.postal_code" => {
                ("postal_support", self.postal_code_supported(&values))
            }
            "geography.location.city" => ("city_support", city_supported(header, &values)),
            "geography.location.country" => ("country_support", country_supported(header, &values)),
            "geography.location.region" => ("region_support", region_supported(header, &values)),
            "geography.coordinate.geohash" => ("geohash_support", self.geohash_supported(&values)),
            "identity.government.eu_vat" => (
                "eu_vat_support",
                at_least_half(&values, |v| {
                    v.get(..2).is_some_and(|p| EU_VAT_PREFIXES.contains(&p))
                }),
            ),
            "identity.person.full_name" => (
                "full_name_support",
                !at_least_half(&values, is_species_name_shaped),
            ),
            "identity.person.blood_type" => ("blood_type_support", blood_type_supported(&values)),
            "datetime.component.month_name" => (
                "month_name_support",
                at_least_half(&values, |v| v.chars().any(char::is_alphabetic)),
            ),
            "representation.boolean.terms" => (
                "boolean_terms_support",
                self.boolean_terms_supported(&values),
            ),
            _ => return,
        };
        if supported || rhh::is_disabled(rule) {
            return;
        }
        let from = std::mem::replace(&mut result.label, generic_type_for(&values).to_string());
        result.confidence = result.confidence.min(0.6);
        result.disambiguation_applied = true;
        result.disambiguation_rule = Some(format!("{rule}:{from}"));
        result.detected_locale = None;
    }

    /// At least half the values fit some country's postal code format.
    fn postal_code_supported(&self, values: &[&str]) -> bool {
        let Some(formats) = self
            .taxonomy
            .as_ref()
            .and_then(|tax| tax.get_locale_validators("geography.address.postal_code"))
        else {
            return true;
        };
        // The formats are in capitals, and people type `sw1a 1aa`. A ZIP code
        // column with gaps is often stored as decimals: `26250.0`.
        at_least_half(values, |v| {
            let code = v.strip_suffix(".0").unwrap_or(v).to_ascii_uppercase();
            formats.values().any(|f| f.is_valid(&code))
        })
    }

    /// Nine in ten values keep to the geohash alphabet. It leaves out only four
    /// letters, so a value breaking it says more than one keeping to it.
    fn geohash_supported(&self, values: &[&str]) -> bool {
        let Some(alphabet) = self
            .taxonomy
            .as_ref()
            .and_then(|tax| tax.get_validator("geography.coordinate.geohash"))
        else {
            return true;
        };
        let valid = values.iter().filter(|v| alphabet.is_valid(v)).count();
        valid * 10 >= values.len() * 9
    }

    /// Two states at most, beyond marks for a missing answer. A status column
    /// (`ACTIVE`, `CEASED`, `ON LEAVE`) shares words with a boolean but is not one.
    fn boolean_terms_supported(&self, values: &[&str]) -> bool {
        let Some(terms) = self
            .taxonomy
            .as_ref()
            .and_then(|tax| tax.get_validator("representation.boolean.terms"))
        else {
            return true;
        };
        let others: HashSet<String> = values
            .iter()
            .filter(|v| !terms.is_valid(v))
            .map(|v| v.to_lowercase())
            .filter(|v| {
                !matches!(
                    v.as_str(),
                    "na" | "n/a" | "none" | "null" | "nan" | "unknown" | "-" | "?"
                )
            })
            .collect();
        others.len() < 2
    }
}

fn at_least_half(values: &[&str], supports: impl Fn(&str) -> bool) -> bool {
    values.iter().filter(|v| supports(v)).count() * 2 >= values.len()
}

/// The generic type a column falls back to, from the shape of its values.
fn generic_type_for(values: &[&str]) -> &'static str {
    const WORD: &str = "representation.text.word";
    if values.iter().all(|v| v.parse::<i64>().is_ok()) {
        let zero_padded = |v: &&str| v.len() > 1 && v.starts_with('0');
        return if values.iter().any(zero_padded) {
            "representation.identifier.numeric_code"
        } else {
            "representation.numeric.integer_number"
        };
    }
    if values.iter().all(|v| is_plain_number(v)) {
        return "representation.numeric.decimal_number";
    }
    // The veto's own reading of a small, repeated vocabulary, so such a column is
    // `word` whichever of the two refuses its label.
    let present: Vec<Option<&str>> = values.iter().map(|v| Some(*v)).collect();
    if finetype_core::veto_shape_fallback(&present) == Some(WORD) {
        return WORD;
    }
    if at_least_half(values, |v| v.contains(char::is_whitespace)) {
        "representation.text.plain_text"
    } else if at_least_half(values, |v| v.contains(|c: char| c.is_ascii_digit())) {
        "representation.identifier.alphanumeric_id"
    } else {
        WORD
    }
}

/// What an address has and a name of a place or a street does not, beside a
/// letter: a number that
/// is not a distance (`31 km NW of Rincón`), or parts set apart by commas. Text in
/// a script other than Latin is not judged.
fn supports_full_address(v: &str) -> bool {
    if in_other_script(v) {
        return true;
    }
    if !v.contains(char::is_alphabetic) {
        return false;
    }
    let mut words = v.split_whitespace();
    match words.find(|w| w.contains(|c: char| c.is_ascii_digit())) {
        Some(number) => {
            // The unit is joined to the number (`5km`) or is the next word.
            // The number may be `1,200`, `10-15`, `1/2` or `~5`.
            let joined = number.trim_start_matches(|c: char| !c.is_alphabetic());
            let unit = if joined.is_empty() {
                words.next().unwrap_or("")
            } else {
                joined
            };
            !matches!(
                unit.to_lowercase().as_str(),
                "km" | "mi" | "miles" | "kilometers" | "kilometres"
            )
        }
        None => v.contains(','),
    }
}

/// Whether a value is written in a script other than Latin.
fn in_other_script(v: &str) -> bool {
    v.chars()
        .any(|c| c.is_alphabetic() && c >= '\u{0370}' && !('\u{1E00}'..='\u{1EFF}').contains(&c))
}

fn header_names(header: &str, names: &[&str]) -> bool {
    header_word_tokens(header)
        .iter()
        .any(|w| names.contains(&w.as_str()))
}

/// The languages FineType holds place names in, besides English. The lists have
/// few names in them: `Deutschland` and `東京都` are in neither.
const LOCALES: [&str; 12] = [
    "DE", "FR", "ES", "IT", "NL", "PL", "RU", "JA", "ZH", "KO", "AR", "HI",
];

fn local_names(tables: &[fn(&str) -> &'static [&'static str]]) -> HashSet<String> {
    LOCALES
        .iter()
        .flat_map(|l| tables.iter().flat_map(move |names| names(l)))
        // A language without a table falls back to English, state codes included.
        .filter(|name| !(name.is_ascii() && name.len() <= 3))
        .map(|name| name.to_lowercase())
        .collect()
}

static LOCAL_PLACES: LazyLock<HashSet<String>> = LazyLock::new(|| {
    use finetype_core::locale_data::{cities, states, states_or_regions};
    local_names(&[cities, states, states_or_regions])
});
static LOCAL_COUNTRIES: LazyLock<HashSet<String>> =
    LazyLock::new(|| local_names(&[finetype_core::locale_data::countries]));

/// A city or region whose name in its own language FineType holds.
pub(crate) fn is_local_place(v: &str) -> bool {
    LOCAL_PLACES.contains(&v.to_lowercase())
}

/// A listed place, or a name ending in the kind of region (`青森県`, `四川省`,
/// `Томская область`). The region veto counts by it too, so a column is judged
/// alike with and without a header. Cities do not: a column of provinces is not one.
pub(crate) fn is_region_name(v: &str) -> bool {
    const ENDINGS: [&str; 6] = ["県", "縣", "省", "自治区", " область", " край"];
    value_is_place(v) || ENDINGS.iter().any(|e| v.ends_with(e))
}

/// The distinct values, and how many of them are listed places.
fn distinct_places<'a>(values: &[&'a str]) -> (HashSet<&'a str>, usize) {
    let distinct: HashSet<&str> = values.iter().copied().collect();
    let places = distinct.iter().filter(|v| value_is_place(v)).count();
    (distinct, places)
}

/// A third of the distinct values are listed places, or the header says city. The
/// list stops at towns of 15,000 people, so right columns of small towns fall
/// well under half. One repeated value is judged only on holding a digit.
fn city_supported(header: &str, values: &[&str]) -> bool {
    const CITY: [&str; 14] = [
        "city",
        "cities",
        "town",
        "municipality",
        "locality",
        "village",
        "suburb",
        "commune",
        "ciudad",
        "ville",
        "stadt",
        "ort",
        "cidade",
        "gemeinde",
    ];
    if header_names(header, &CITY) {
        return true;
    }
    let (distinct, places) = distinct_places(values);
    if distinct.len() == 1 {
        return places == 1 || !values[0].contains(|c: char| c.is_ascii_digit());
    }
    // Chinese and Japanese names end in the kind of place: `基隆市`, `彰化縣`.
    let named = distinct
        .iter()
        .filter(|v| !value_is_place(v) && v.ends_with(['市', '縣', '县']))
        .count();
    (places + named) * 3 >= distinct.len()
}

/// Half the distinct values are names of countries or short forms (`USA`, `U.K.`),
/// or the header says country, which keeps names no list holds. `Land` is
/// German for it only as the whole header: `land_use` is not about countries.
fn country_supported(header: &str, values: &[&str]) -> bool {
    const COUNTRY: [&str; 8] = [
        "country",
        "countries",
        "nation",
        "nationality",
        "pays",
        "pais",
        "país",
        "paese",
    ];
    if header_names(header, &COUNTRY) || header_word_tokens(header) == ["land"] {
        return true;
    }
    let distinct: HashSet<&str> = values.iter().copied().collect();
    let countries = distinct
        .iter()
        .filter(|v| is_country_name(v) || LOCAL_COUNTRIES.contains(&v.to_lowercase()))
        .count();
    countries * 2 >= distinct.len()
}

/// A country's name, whole or before a qualifier (`Egypt, Arab Rep.`), with or
/// without full stops (`U.K.`).
fn is_country_name(v: &str) -> bool {
    use finetype_core::membership::country_names;
    let name = v.split([',', '(']).next().unwrap_or(v);
    country_names(v) || country_names(name) || country_names(&v.replace('.', ""))
}

/// Whether a header says region, state, county or similar. `region_nonmembership_veto`
/// runs first on a column of several values, and asks for the word on its own:
/// under `regionId` and `Name_ClimateRegion` it refuses labels that are wrong.
fn header_names_region(header: &str) -> bool {
    // The English words are here as well as in the two functions below, which do not
    // split `RegionName`.
    const REGION: [&str; 13] = [
        "region",
        "county",
        "district",
        "borough",
        "state",
        "province",
        "regione",
        "región",
        "região",
        "provincia",
        "província",
        "bundesland",
        "departamento",
    ];
    header_corroborates_region(header)
        || header_corroborates_state(header)
        || header_names(header, &REGION)
}

/// Codes count as places only when four in five of them are state codes: seismic
/// networks (`us`, `ak`, `nc`, `uw`) share some. One repeated value needs to be a
/// listed place or to hold a word for one. Of longer
/// names half must be listed, as `region_nonmembership_veto` asks of a column with
/// a header.
fn region_supported(header: &str, values: &[&str]) -> bool {
    if header_names_region(header) {
        return true;
    }
    let distinct: HashSet<&str> = values.iter().copied().collect();
    let places = distinct.iter().filter(|v| is_region_name(v)).count();
    if distinct.len() == 1 {
        return places == 1
            || values[0]
                .split_whitespace()
                .any(|w| PLACE_WORDS.contains(&w.to_lowercase().as_str()));
    }
    if distinct.iter().all(|v| v.len() == 2) {
        return places * 5 >= distinct.len() * 4;
    }
    places * 2 >= distinct.len()
}

/// Genus and species: a capitalised word, then one or two in lower case
/// (`Escherichia coli`).
fn is_species_name_shaped(v: &str) -> bool {
    let words: Vec<&str> = v.split_whitespace().collect();
    let lower = |w: &str| w.len() >= 3 && w.bytes().all(|b| b.is_ascii_lowercase());
    (2..=3).contains(&words.len())
        && words[0].starts_with(|c: char| c.is_ascii_uppercase())
        && lower(&words[0][1..])
        && words[1..].iter().all(|w| lower(w))
}

/// A sign, an `AB`, or both `O` and another group. `A` and `B` alone are any
/// two-way code.
fn blood_type_supported(values: &[&str]) -> bool {
    let distinct: HashSet<&str> = values.iter().copied().collect();
    distinct.contains("AB")
        || (distinct.contains("O") && distinct.len() > 1)
        || distinct.iter().any(|v| v.ends_with(['+', '-', '\u{2212}']))
}
