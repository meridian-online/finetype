//! Per-type discrimination detectors.
//!
//! A type's published rule (its taxonomy `validation`) is written to agree with
//! its defining source, and for some types that rule confirms a large share of
//! random input. Where it does, Sharpen and the validation veto need a stricter
//! per-value test to decide whether a column really is the type. A detector is
//! that test; it is internal and never published.
//!
//! A label with no detector falls through to its published rule.

use crate::taxonomy::{Taxonomy, Validation};
use crate::validator::{resolve_label_validator, validate_value, CompiledValidator};

/// The detector for `label`, when one exists. Stricter than the published rule.
pub fn detector_for(label: &str) -> Option<fn(&str) -> bool> {
    match label {
        "identity.person.username" => Some(is_username_shape),
        "identity.medical.npi" => Some(is_issued_npi),
        "technology.identifier.tsid" => Some(is_tsid_shape),
        "container.object.csv" => Some(is_csv_discrimination_shape),
        "container.object.yaml" => Some(is_yaml_discrimination_shape),
        "container.object.xml" => Some(is_xml_discrimination_shape),
        "container.object.json" => Some(is_json_discrimination_shape),
        "container.key_value.query_string" => Some(is_query_string_discrimination_shape),
        "geography.location.state_code" => Some(is_state_code_discrimination_shape),
        "geography.format.wkt" => Some(is_wkt_discrimination_shape),
        "geography.coordinate.plus_code" => Some(is_plus_code_discrimination_shape),
        "geography.coordinate.mgrs" => Some(is_mgrs_discrimination_shape),
        "geography.coordinate.geohash" => Some(is_geohash_discrimination_shape),
        "geography.address.street_suffix" => Some(is_street_suffix_discrimination_shape),
        "geography.transportation.hs_code" => Some(is_hs_code_discrimination_shape),
        "representation.scientific.smiles" => Some(is_smiles_discrimination_shape),
        "technology.internet.hostname" => Some(is_hostname_discrimination_shape),
        "technology.internet.ip_v6" => Some(is_ip_v6_discrimination_shape),
        "technology.development.calver" => Some(is_calver_discrimination_shape),
        "finance.securities.ticker" => Some(is_ticker_discrimination_shape),
        "finance.securities.cusip" => Some(is_cusip_discrimination_shape),
        "identity.person.gender_code" => Some(is_gender_code_discrimination_shape),
        "identity.government.ein" => Some(is_ein_discrimination_shape),
        "identity.medical.ndc" => Some(is_ndc_discrimination_shape),
        "identity.medical.icd10" => Some(is_icd10_discrimination_shape),
        "finance.currency.currency_code" => Some(is_currency_code_discrimination_shape),
        "datetime.date.abbreviated_month" => Some(is_abbreviated_month_discrimination_shape),
        "technology.cryptographic.jwt" => Some(is_jwt_discrimination_shape),
        "representation.file.mime_type" => Some(is_mime_type_discrimination_shape),
        "representation.scientific.protein_sequence" => {
            Some(is_protein_sequence_discrimination_shape)
        }
        _ => None,
    }
}

/// Whether `value` passes: the published rule, and when there is a detector, the
/// detector as well. A detector narrows the published rule and is always applied
/// on top of it, so it can never accept what the rule rejects (length bounds
/// included). The one per-value form every discrimination site shares, so a site
/// cannot grow its own reading of "detector and rule".
pub fn passes_detector_or_rule(
    detector: Option<fn(&str) -> bool>,
    rule: &CompiledValidator,
    value: &str,
) -> bool {
    rule.is_valid(value) && detector.is_none_or(|d| d(value))
}

/// As [`passes_detector_or_rule`], for a site whose taxonomy has no compiled
/// cache: the published rule is compiled per call. A rule that fails to compile
/// counts the value as passing, as `validate_value`'s callers have always read it;
/// a detector is still applied on top of it.
pub fn passes_detector_or_uncompiled_rule(
    detector: Option<fn(&str) -> bool>,
    rule: &Validation,
    value: &str,
) -> bool {
    validate_value(value, rule)
        .map(|r| r.is_valid)
        .unwrap_or(true)
        && detector.is_none_or(|d| d(value))
}

/// `username`: 3 to 32 characters of `[a-zA-Z0-9_.-]`, optionally followed by a
/// single `$`. The published rule follows useradd(8) (up to 256 characters),
/// which would confirm 36-character UUIDs and 40/64-character hashes; this
/// keeps the shape analysts meet in web-service names.
fn is_username_shape(value: &str) -> bool {
    let body = value.strip_suffix('$').unwrap_or(value);
    let n = body.chars().count();
    (3..=32).contains(&n)
        && body
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-'))
}

/// Whether `value` is one RFC 4180 record: `field(,field)*`, where a field is
/// either quoted (any text, a doubled quote standing for one) or unquoted
/// (no comma, quote or line break). The same set as the published rule.
fn is_csv_record(value: &str) -> bool {
    let b = value.as_bytes();
    let mut i = 0;
    loop {
        if b.get(i) == Some(&b'"') {
            i += 1;
            loop {
                match b.get(i) {
                    None => return false,
                    Some(b'"') if b.get(i + 1) == Some(&b'"') => i += 2,
                    Some(b'"') => break,
                    Some(_) => i += 1,
                }
            }
            i += 1;
        } else {
            while let Some(c) = b.get(i) {
                match c {
                    b',' => break,
                    b'"' | b'\r' | b'\n' => return false,
                    _ => i += 1,
                }
            }
        }
        match b.get(i) {
            None => return true,
            Some(b',') => i += 1,
            Some(_) => return false,
        }
    }
}

/// `csv`: the published rule (an RFC 4180 record, whose fields may be empty)
/// and either every field non-empty (the shape the type was first defined by)
/// or at least one quoted field. The published rule alone would confirm most
/// random text with a comma in it, since an empty field is allowed; this keeps
/// column discrimination at the rate it had.
fn is_csv_discrimination_shape(value: &str) -> bool {
    is_csv_record(value) && (value.contains('"') || value.split(',').all(|f| !f.is_empty()))
}

/// The published `container.object.xml` rule. A copy, because the library
/// cannot read `labels/` when built from the crates.io package; the test
/// `xml_rule_copy_matches_the_taxonomy` keeps it equal to the taxonomy's.
const XML_RULE: &str = "^(?:<\\?xml[^>]*\\?>)?(?:<!--[\\s\\S]*?-->|<\\?[\\s\\S]*?\\?>|\\s+)*(?:<!DOCTYPE\\s[^\\[>]*(?:\\[[\\s\\S]*?\\]\\s*)?>(?:<!--[\\s\\S]*?-->|<\\?[\\s\\S]*?\\?>|\\s+)*)?(?:<[A-Za-z_:\u{C0}-\u{D6}\u{D8}-\u{F6}\u{F8}-\u{2FF}\u{370}-\u{37D}\u{37F}-\u{1FFF}\u{200C}\u{200D}\u{2070}-\u{218F}\u{2C00}-\u{2FEF}\u{3001}-\u{D7FF}\u{F900}-\u{FDCF}\u{FDF0}-\u{FFFD}][A-Za-z_:\u{C0}-\u{D6}\u{D8}-\u{F6}\u{F8}-\u{2FF}\u{370}-\u{37D}\u{37F}-\u{1FFF}\u{200C}\u{200D}\u{2070}-\u{218F}\u{2C00}-\u{2FEF}\u{3001}-\u{D7FF}\u{F900}-\u{FDCF}\u{FDF0}-\u{FFFD}\\-.0-9\u{B7}\u{300}-\u{36F}\u{203F}-\u{2040}]*(?:\\s[^<>]*)?/>|<[A-Za-z_:\u{C0}-\u{D6}\u{D8}-\u{F6}\u{F8}-\u{2FF}\u{370}-\u{37D}\u{37F}-\u{1FFF}\u{200C}\u{200D}\u{2070}-\u{218F}\u{2C00}-\u{2FEF}\u{3001}-\u{D7FF}\u{F900}-\u{FDCF}\u{FDF0}-\u{FFFD}][A-Za-z_:\u{C0}-\u{D6}\u{D8}-\u{F6}\u{F8}-\u{2FF}\u{370}-\u{37D}\u{37F}-\u{1FFF}\u{200C}\u{200D}\u{2070}-\u{218F}\u{2C00}-\u{2FEF}\u{3001}-\u{D7FF}\u{F900}-\u{FDCF}\u{FDF0}-\u{FFFD}\\-.0-9\u{B7}\u{300}-\u{36F}\u{203F}-\u{2040}]*(?:\\s[^<>]*)?>[\\s\\S]*</[A-Za-z_:\u{C0}-\u{D6}\u{D8}-\u{F6}\u{F8}-\u{2FF}\u{370}-\u{37D}\u{37F}-\u{1FFF}\u{200C}\u{200D}\u{2070}-\u{218F}\u{2C00}-\u{2FEF}\u{3001}-\u{D7FF}\u{F900}-\u{FDCF}\u{FDF0}-\u{FFFD}][A-Za-z_:\u{C0}-\u{D6}\u{D8}-\u{F6}\u{F8}-\u{2FF}\u{370}-\u{37D}\u{37F}-\u{1FFF}\u{200C}\u{200D}\u{2070}-\u{218F}\u{2C00}-\u{2FEF}\u{3001}-\u{D7FF}\u{F900}-\u{FDCF}\u{FDF0}-\u{FFFD}\\-.0-9\u{B7}\u{300}-\u{36F}\u{203F}-\u{2040}]*\\s*>)(?:<!--[\\s\\S]*?-->|<\\?[\\s\\S]*?\\?>|\\s+)*$";

/// The shape the type had before the rule followed XML 1.0: single line,
/// `<...>...</...>`.
const XML_OLD_SHAPE: &str = "^<.*>.*</.*>$";

fn xml_regexes() -> Option<&'static (regex::Regex, regex::Regex)> {
    static RULES: std::sync::OnceLock<Option<(regex::Regex, regex::Regex)>> =
        std::sync::OnceLock::new();
    RULES
        .get_or_init(|| {
            Some((
                regex::Regex::new(XML_RULE).ok()?,
                regex::Regex::new(XML_OLD_SHAPE).ok()?,
            ))
        })
        .as_ref()
}

/// The name of the root element: the first tag after any declaration,
/// processing instructions, comments and DOCTYPE (with its internal subset).
fn xml_root_name(value: &str) -> Option<&str> {
    let mut rest = value.trim_start();
    loop {
        let end = if rest.starts_with("<?") {
            rest.find("?>")? + 2
        } else if rest.starts_with("<!--") {
            rest.find("-->")? + 3
        } else if rest.starts_with("<!") {
            // A declaration ends at the first `>` outside an internal subset.
            let mut depth = 0usize;
            let mut end = None;
            for (i, c) in rest.char_indices() {
                match c {
                    '[' => depth += 1,
                    ']' => depth = depth.saturating_sub(1),
                    '>' if depth == 0 => {
                        end = Some(i + 1);
                        break;
                    }
                    _ => {}
                }
            }
            end?
        } else {
            break;
        };
        rest = rest[end..].trim_start();
    }
    let rest = rest.strip_prefix('<')?;
    let end = rest
        .find(|c: char| c.is_whitespace() || c == '/' || c == '>')
        .unwrap_or(rest.len());
    Some(&rest[..end])
}

/// `json`: a single-line `{...}` that is empty or holds a `:`, or, for a value
/// with line breaks, an object that parses as JSON. The published rule follows
/// RFC 8259's whitespace and checks only the braces, so it also accepts any
/// multi-line text wrapped in braces (a GraphQL query, a pretty-printed Python
/// dict, a CSS block); the type is a ceded leaf, so without this such a column
/// could be relabelled json and then cast to NULL. An object's members are
/// `name: value` pairs, so braces around anything without a colon (an ID such as
/// `{50D10B83-B032-B8D0-E063-4704A8C08D98}`, a set such as `{a, b}`) are not one.
fn is_json_discrimination_shape(value: &str) -> bool {
    // RFC 8259 whitespace only: `str::trim` would also strip NBSP and U+2028,
    // which no JSON parser accepts around a value.
    let value = value.trim_matches([' ', '\t', '\n', '\r']);
    if !(value.starts_with('{') && value.ends_with('}')) {
        return false;
    }
    if !value.contains(['\n', '\r']) {
        // A lone `{` is refused by the published rule but reaches this line.
        let inner = value.get(1..value.len() - 1).unwrap_or_default();
        return inner.trim_matches([' ', '\t']).is_empty() || inner.contains(':');
    }
    serde_json::from_str::<serde_json::Value>(value).is_ok_and(|v| v.is_object())
}

/// `xml`: the published rule, the single-line `<...>...</...>` shape the type
/// had first, and neither an `html` root element (in any case) nor a
/// `<!DOCTYPE html` declaration. The published rule is shaped by XML 1.0, so it
/// also accepts multi-line text, XHTML and any `<html>` page or HTML fragment;
/// the type is a ceded leaf, so without this a column of HTML could be
/// relabelled xml. Those forms conform but are not counted for discrimination.
fn is_xml_discrimination_shape(value: &str) -> bool {
    let Some((rule, old_shape)) = xml_regexes() else {
        return false;
    };
    rule.is_match(value)
        && old_shape.is_match(value)
        && !value
            .get(..value.len().min(2048))
            .unwrap_or(value)
            .to_ascii_lowercase()
            .contains("<!doctype html")
        && !xml_root_name(value).is_some_and(|n| n.eq_ignore_ascii_case("html"))
}

#[cfg(test)]
mod xml_rule_copy {
    #[test]
    fn xml_rule_copy_matches_the_taxonomy() {
        let doc: serde_yaml::Value =
            serde_yaml::from_str(include_str!("../../../labels/definitions_container.yaml"))
                .expect("parse container definitions");
        let published = doc["container.object.xml"]["validation"]["pattern"]
            .as_str()
            .expect("xml pattern");
        assert_eq!(super::XML_RULE, published);
    }
}

/// `yaml`: a first line of the form `key:` with a key of letters, digits and
/// underscores, the shape the type was first defined by. Every such value also
/// passes the published rule, which additionally takes `---`-opened and
/// comment-led documents and multi-line sequences; those conform but are not
/// counted for discrimination.
fn is_yaml_discrimination_shape(value: &str) -> bool {
    let mut chars = value.chars();
    if !matches!(chars.next(), Some(c) if c.is_ascii_alphabetic() || c == '_') {
        return false;
    }
    chars
        .find(|c| !(c.is_ascii_alphanumeric() || *c == '_'))
        .is_some_and(|c| c == ':')
}

/// `ip_v6`: the published rule, except that the bare unspecified address `::`
/// does not count. It is a valid address and conforms, but as a placeholder it
/// is common in columns that are not addresses, and a column of it would
/// otherwise be promoted with certainty.
fn is_ip_v6_discrimination_shape(value: &str) -> bool {
    value != "::"
}

/// `hostname`: the published rule, which takes a trailing full stop (RFC 3696),
/// with the stop counted only on a name that has a dot before it and a final
/// label of two or more characters (`example.com.`). A lone word with a stop
/// (`done.`, `inc.`, `localhost.`) or an abbreviation (`a.m.`, `e.g.`, `u.s.`)
/// conforms but is not counted: without this the stop would confirm any
/// lowercase word that ends a sentence.
fn is_hostname_discrimination_shape(value: &str) -> bool {
    match value.strip_suffix('.') {
        Some(rest) => rest
            .rsplit_once('.')
            .is_some_and(|(_, last)| last.len() >= 2),
        None => true,
    }
}

/// `calver`: the published rule, which takes a one-digit month (calver.org's
/// `MM`), counted only when the month has two digits or the value has a third
/// component (`2024.02`, `2024.2.9`). `2024.1` and `2020.5` conform but are not
/// counted: they are decimals, and a column of them would otherwise be promoted
/// with certainty.
fn is_calver_discrimination_shape(value: &str) -> bool {
    let mut parts = value.split('.');
    let (Some(year), Some(month)) = (parts.next(), parts.next()) else {
        return false;
    };
    let digits = |p: &str| p.bytes().all(|b| b.is_ascii_digit());
    year.len() == 4
        && digits(year)
        && (1..=2).contains(&month.len())
        && digits(month)
        && (month.len() == 2 || parts.next().is_some_and(|third| !third.is_empty()))
}

/// `jwt`: the published rule, which also takes the unsecured form (an empty
/// signature, RFC 7519 section 6) and the five-part JWE (RFC 7516), counted only
/// when the value is the shape the type was first defined by (three segments of
/// ten or more base64url characters) or its header decodes to a JSON object with
/// an `alg` member (`structure::is_jwt`). `jwt` is a ceded leaf, so a dotted
/// name such as `internationalization.name.` or a five-part package path must not
/// be promoted on the strength of the new forms' shape alone.
fn is_jwt_discrimination_shape(value: &str) -> bool {
    let mut parts = value.split('.');
    let three_long_segments = matches!(
        (parts.next(), parts.next(), parts.next(), parts.next()),
        (Some(a), Some(b), Some(c), None) if [a, b, c].iter().all(|p| p.len() >= 10)
    );
    three_long_segments || crate::structure::is_jwt(value)
}

/// `mime_type`: requires a registered RFC 6838 top-level media type via
/// [`crate::structure::is_mime_type`], plus the strict published-rule bounds
/// (127-character names and horizontal whitespace only before `;`). The
/// published rule follows RFC 6838 section 4.2 `restricted-name` for both type
/// and subtype (allowing leading digits, underscores and token punctuation),
/// which would otherwise confirm IANA timezones (`America/New_York`) and
/// numeric ratios (`1/2`, `01/15`, `2024/01`) in `ceded_leaf_recovery` and
/// validation veto. Requiring a registered top-level media type keeps those
/// out while admitting RFC 6838 subtype characters (`application/clue_info+xml`,
/// `audio/TETRA_ACELP`) and RFC 9110 horizontal whitespace before `;`
/// (`text/html ; charset=utf-8`).
fn is_mime_type_discrimination_shape(value: &str) -> bool {
    let before_semi = value.split_once(';').map_or(value, |(head, _)| head);
    let essence = if value.contains(';') {
        before_semi.trim_end_matches([' ', '\t'])
    } else {
        before_semi
    };
    let Some((toplevel, subtype)) = essence.split_once('/') else {
        return false;
    };
    if toplevel.is_empty() || toplevel.len() > 127 || subtype.is_empty() || subtype.len() > 127 {
        return false;
    }
    if value.starts_with([' ', '\t']) || (!value.contains(';') && value.ends_with([' ', '\t'])) {
        return false;
    }
    crate::structure::is_mime_type(value)
}

/// `gender_code`: the codes the type took before the ICAO filler `<` joined the
/// published rule (M, F, X and the ISO/IEC 5218 digits, in either case). A lone
/// punctuation mark conforms without being counted, so a column of `<` is not
/// confirmed as a sex code on that character alone.
fn is_gender_code_discrimination_shape(value: &str) -> bool {
    matches!(
        value.to_ascii_uppercase().as_str(),
        "M" | "F" | "X" | "0" | "1" | "2" | "9"
    )
}

/// The ISO 4217 codes not counted as currencies: the placeholder `XXX` (no
/// currency), the testing code `XTS`, and the codes the taxonomy lists under
/// `validation_notes.historic` that were withdrawn before 2010. A copy, because
/// the library cannot read `labels/` when built from the crates.io package; the
/// test `currency_code_excluded_copy_matches_the_taxonomy` keeps it equal.
const CURRENCY_CODE_EXCLUDED: &[&str] = &[
    "XXX", "XTS", "ADP", "AFA", "AON", "AOR", "ATS", "AYM", "AZM", "BEF", "BGL", "BYB", "CHC",
    "CSD", "CYP", "DEM", "ECS", "ECV", "ESP", "FIM", "FRF", "GHC", "GHP", "GRD", "IEP", "ITL",
    "LUF", "MGF", "MTL", "MZM", "NLG", "PTE", "ROL", "RUR", "SDD", "SIT", "SKK", "SRG", "TJR",
    "TMM", "TPE", "TRL", "VEB", "XEU", "XFO", "XRE", "YUM", "ZRN", "ZWD", "ZWN", "ZWR",
];

/// Codes withdrawn on or after this month still count. Data from the years
/// before a withdrawal carries them as real currencies (`BGN` until 2026-01,
/// `HRK` until 2023-01), while the older legacy codes are the ordinary
/// three-letter tokens that collide with other vocabularies (`TRL` is also a
/// street type, `ESP` an airport and a language).
#[cfg(test)]
const CURRENCY_CODE_HISTORIC_CUTOFF: &str = "2010-01";

/// `currency_code`: a code in the published ISO 4217 list that is not the
/// placeholder, the testing code or a code withdrawn before 2010. A column of
/// those is not confirmed as currencies on that alone; the published rule still
/// conforms them.
fn is_currency_code_discrimination_shape(value: &str) -> bool {
    !CURRENCY_CODE_EXCLUDED
        .iter()
        .any(|code| value.eq_ignore_ascii_case(code))
}

#[cfg(test)]
mod currency_code_excluded_copy {
    #[test]
    fn currency_code_excluded_copy_matches_the_taxonomy() {
        let doc: serde_yaml::Value =
            serde_yaml::from_str(include_str!("../../../labels/definitions_finance.yaml"))
                .expect("parse finance definitions");
        let def = &doc["finance.currency.currency_code"];
        let mut published: Vec<String> = def["validation_notes"]["historic"]
            .as_sequence()
            .expect("historic list")
            .iter()
            .filter(|e| e["until"].as_str().expect("until") < super::CURRENCY_CODE_HISTORIC_CUTOFF)
            .map(|e| e["value"].as_str().expect("value").to_string())
            .collect();
        published.push("XXX".into());
        published.push("XTS".into());
        published.sort();
        let mut copy: Vec<String> = super::CURRENCY_CODE_EXCLUDED
            .iter()
            .map(|s| s.to_string())
            .collect();
        copy.sort();
        assert_eq!(copy, published);
        // Every excluded code is still in the published enum.
        let en: Vec<&str> = def["validation"]["enum"]
            .as_sequence()
            .expect("enum")
            .iter()
            .map(|v| v.as_str().unwrap())
            .collect();
        for code in &copy {
            assert!(en.contains(&code.as_str()), "{code} not in the enum");
        }
    }
}

// cldr-months:begin
// Generated by scripts/fetch_cldr_months.py from Unicode CLDR 47.
#[rustfmt::skip]
const CLDR_ABBREVIATED_MONTHS: &[(&str, &[&str])] = &[
    ("EN", &["apr", "aug", "dec", "feb", "jan", "jul", "jun", "mar", "may", "nov", "oct", "sep"]),
    ("EN-GB", &["apr", "aug", "dec", "feb", "jan", "jul", "jun", "mar", "may", "nov", "oct", "sept"]),
    ("FR", &["août", "avr", "déc", "févr", "janv", "juil", "juin", "mai", "mars", "nov", "oct", "sept"]),
    ("DE", &["apr", "aug", "dez", "feb", "jan", "jul", "juli", "jun", "juni", "mai", "mär", "märz", "nov", "okt", "sep", "sept"]),
    ("ES", &["abr", "ago", "dic", "ene", "feb", "jul", "jun", "mar", "may", "nov", "oct", "sept"]),
    ("IT", &["ago", "apr", "dic", "feb", "gen", "giu", "lug", "mag", "mar", "nov", "ott", "set"]),
    ("PT", &["abr", "ago", "dez", "fev", "jan", "jul", "jun", "mai", "mar", "nov", "out", "set"]),
    ("NL", &["apr", "aug", "dec", "feb", "jan", "jul", "jun", "mei", "mrt", "nov", "okt", "sep"]),
    ("SV", &["apr", "aug", "dec", "feb", "jan", "juli", "juni", "maj", "mars", "nov", "okt", "sep"]),
    ("DA", &["apr", "aug", "dec", "feb", "jan", "jul", "jun", "maj", "mar", "nov", "okt", "sep"]),
    ("NO", &["apr", "aug", "des", "feb", "jan", "jul", "juli", "jun", "juni", "mai", "mar", "mars", "nov", "okt", "sep"]),
    ("PL", &["cze", "gru", "kwi", "lip", "lis", "lut", "maj", "mar", "paź", "sie", "sty", "wrz"]),
    ("CS", &["bře", "dub", "kvě", "led", "lis", "pro", "srp", "zář", "úno", "čvc", "čvn", "říj"]),
];
// cldr-months:end

/// `abbreviated_month`: the month token is a CLDR abbreviated month for one of
/// the type's Latin-script locales (month-first `Feb 4, 2023` or day-first
/// `4 Feb 2023`), compared case-insensitively and without its full stop. The
/// published rule takes any run of three or more letters in the month slot, so
/// `4 February 2023` and `Room 12, 2023` conform to it; neither is a CLDR
/// abbreviation, so they are not counted for discrimination.
fn is_abbreviated_month_discrimination_shape(value: &str) -> bool {
    let mut parts = value.split_whitespace();
    let token = match (parts.next(), parts.next()) {
        (Some(first), _) if first.chars().next().is_some_and(char::is_alphabetic) => first,
        (Some(_), Some(second)) => second,
        _ => return false,
    };
    let token = token.trim_end_matches('.').to_lowercase();
    CLDR_ABBREVIATED_MONTHS
        .iter()
        .any(|(_, months)| months.contains(&token.as_str()))
}

#[cfg(test)]
mod abbreviated_month_locales {
    /// The table covers exactly the Latin-script locales the type lists, plus
    /// en-GB; the generator script owns the abbreviations themselves (CLDR
    /// data is not readable from this crate).
    #[test]
    fn cldr_month_table_covers_the_types_latin_script_locales() {
        let doc: serde_yaml::Value =
            serde_yaml::from_str(include_str!("../../../labels/definitions_datetime.yaml"))
                .expect("parse datetime definitions");
        let non_latin = ["RU", "JA", "ZH"];
        let mut listed: Vec<String> = doc["datetime.date.abbreviated_month"]["locales"]
            .as_sequence()
            .expect("locales")
            .iter()
            .map(|l| l.as_str().expect("locale").to_string())
            .filter(|l| !non_latin.contains(&l.as_str()))
            .collect();
        listed.push("EN-GB".into());
        listed.sort();
        let mut table: Vec<String> = super::CLDR_ABBREVIATED_MONTHS
            .iter()
            .map(|(l, _)| l.to_string())
            .collect();
        table.sort();
        assert_eq!(table, listed);
        for (locale, months) in super::CLDR_ABBREVIATED_MONTHS {
            assert!(months.len() >= 12, "{locale} lists fewer than 12 months");
            assert!(
                months
                    .iter()
                    .all(|m| *m == m.to_lowercase() && !m.ends_with('.')),
                "{locale} entries are lower-case without a full stop"
            );
        }
    }
}

/// `icd10`: a code written with its dot (`E11.9`, `U07.1`, `QA0.0`), or a bare
/// 3-character category outside `U` and `QA` (`I10`, `C4A`). The published rule
/// also admits codes without their dot (`S0000XA`), as NCHS's code files and US
/// claims write them; those are any short alphanumeric string that opens with a
/// letter and a digit (a legal-form code, a seat, a part number), so they conform
/// without being counted. Nor are bare `U` and `QA` categories, which the shape
/// the type was first defined by left out.
fn is_icd10_discrimination_shape(value: &str) -> bool {
    match value.as_bytes() {
        [_, _, _, b'.', ..] => true,
        [first, second, _] => *first != b'U' && second.is_ascii_digit(),
        _ => false,
    }
}

/// `hs_code`: 6-, 8- or 10-digit codes with chapter 01 to 99 and optional dot
/// separators between 2-digit groups after the 4-digit heading (the shape the
/// type was first defined by, excluding chapter `00`). The published rule also
/// admits 2-digit chapters (`01`) and 4-digit headings (`0101`), which are any
/// 2- or 4-digit integer or year, so they conform without being counted for
/// discrimination.
fn is_hs_code_discrimination_shape(value: &str) -> bool {
    let b = value.as_bytes();
    // Chapter 01-99 plus 2 heading digits (4 digits total), then at least one
    // 2-digit subheading group.
    if b.len() < 6 || !b[..4].iter().all(u8::is_ascii_digit) {
        return false;
    }
    if b[0] == b'0' && b[1] == b'0' {
        return false;
    }
    // Remaining tail: 1 to 3 groups of optional '.' followed by 2 digits.
    let mut i = 4;
    let mut groups = 0u8;
    while i < b.len() {
        if groups == 3 {
            return false;
        }
        if b[i] == b'.' {
            i += 1;
        }
        if i + 2 > b.len() || !b[i].is_ascii_digit() || !b[i + 1].is_ascii_digit() {
            return false;
        }
        i += 2;
        groups += 1;
    }
    groups >= 1
}

/// `ein`: the hyphenated `NN-NNNNNNN`. The published rule also takes the bare
/// nine digits (IRS extracts drop the hyphen), which are any nine-digit integer,
/// so only the hyphenated form counts for discrimination.
fn is_ein_discrimination_shape(value: &str) -> bool {
    let b = value.as_bytes();
    b.len() == 10
        && b[2] == b'-'
        && b.iter()
            .enumerate()
            .all(|(i, c)| i == 2 || c.is_ascii_digit())
}

/// `ndc`: the shapes the type took before the six-digit-labeler forms joined the
/// published rule (4-4-2, 5-3-2, 5-4-1 and eleven bare digits). `ndc` is an
/// attractor leaf, so a form the published rule added does not count here.
fn is_ndc_discrimination_shape(value: &str) -> bool {
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|c| c.is_ascii_digit());
    let parts: Vec<&str> = value.split('-').collect();
    match parts.as_slice() {
        [all] => all.len() == 11 && digits(all),
        [a, b, c] => {
            matches!(
                (a.len(), b.len(), c.len()),
                (4, 4, 2) | (5, 3, 2) | (5, 4, 1)
            ) && parts.iter().all(|p| digits(p))
        }
        _ => false,
    }
}

/// `cusip`: the published rule, which takes the private-placement characters
/// `*`, `@` and `#`, counted only when the check digit is right. The rule alone
/// is shape-only, so `ABC*12345` would conform; with a reserved character the
/// check digit (which values them 36 to 38) is what separates a placement
/// number from any other nine-character code. A value with none of the three
/// is counted as before.
fn is_cusip_discrimination_shape(value: &str) -> bool {
    !value.contains(['*', '@', '#']) || crate::checksum::cusip(value)
}

/// `ticker`: the alphabetic shape the type was first defined by, one to seven
/// upper-case letters with an optional class suffix (`AAPL`, `BRK-B`, `BF.B`).
/// The published rule also takes one to six digits, the numeric tickers of the
/// Hong Kong, Tokyo and Shanghai exchanges, but a bare `5` or `0005` is just as
/// much a quantity or a code, so it conforms without being counted.
fn is_ticker_discrimination_shape(value: &str) -> bool {
    let upper = |p: &str, max: usize| {
        (1..=max).contains(&p.len()) && p.bytes().all(|b| b.is_ascii_uppercase())
    };
    match value.split_once(['.', '/', '-']) {
        Some((head, suffix)) => upper(head, 7) && upper(suffix, 4),
        None => upper(value, 7),
    }
}

/// `query_string`: only `name=value` pairs joined by `&`, every name non-empty
/// and every sequence present (the shape the type was first defined by), with
/// no character a query percent-encodes (below). Every
/// such value also passes the published rule, which additionally takes bare
/// names and empty sequences; those conform but are not counted for
/// discrimination.
///
/// A value holding, raw, a character of the URL Standard's query percent-encode
/// set is refused: C0 controls, DEL, space, `"`, `#`, `<` and `>`. A URL's query
/// never carries them unencoded, and they are what code, markup, LaTeX and log
/// lines bring, which otherwise pass as long as they hold an `=` and no `&`.
/// A decoded query with a raw space (`q=red shoes&page=2`) is refused too: it
/// is no longer the query a URL carries. Non-ASCII stays counted (the set covers
/// it too), since an IRI (RFC 3987) carries it unencoded in a query (`q=café`).
///
/// A web address that carries a query (`https://example.com/a?b=1`, `/a?b=1`) is
/// refused as well: it passes the rule only because everything before its first
/// `=` reads as a parameter name.
fn is_query_string_discrimination_shape(value: &str) -> bool {
    !opens_with_web_address(value)
        && !value
            .bytes()
            .any(|b| b.is_ascii_control() || matches!(b, b' ' | b'"' | b'#' | b'<' | b'>'))
        && value.split('&').all(|seq| {
            seq.split_once('=')
                .is_some_and(|(name, _)| !name.is_empty())
        })
}

/// True when the text before the first `=` holds an address rather than a
/// parameter name: a `?` after the first character, a `://`, or a leading `//`.
/// A `?` in front only introduces the query (`?q=rust`).
fn opens_with_web_address(value: &str) -> bool {
    let name = value.split('=').next().unwrap_or(value);
    name.starts_with("//") || name.contains("://") || name.chars().skip(1).any(|c| c == '?')
}

/// The published `plus_code` rule, copied because the library cannot read
/// `labels/` when built from the crates.io package; the test
/// `plus_code_rule_copy_matches_the_taxonomy` keeps it equal to the taxonomy's.
const PLUS_CODE_RULE: &str = r"^[2-9Cc][2-9CcFfGgHhJjMmPpQqRrVv](?:[23456789CFGHJMPQRVWXcfghjmpqrvwx]{6}\+(?:[23456789CFGHJMPQRVWXcfghjmpqrvwx]{2,7})?|[23456789CFGHJMPQRVWXcfghjmpqrvwx]{4}00\+|[23456789CFGHJMPQRVWXcfghjmpqrvwx]{2}0{4}\+|0{6}\+)$";

/// The shape `plus_code` was first defined by: upper case, eight characters,
/// `+`, then two or more.
const PLUS_CODE_OLD_SHAPE: &str = r"^[23456789CFGHJMPQRVWX]{8}\+[23456789CFGHJMPQRVWX]{2,}$";

fn plus_code_regexes() -> Option<&'static (regex::Regex, regex::Regex)> {
    static RULES: std::sync::OnceLock<Option<(regex::Regex, regex::Regex)>> =
        std::sync::OnceLock::new();
    RULES
        .get_or_init(|| {
            Some((
                regex::Regex::new(PLUS_CODE_RULE).ok()?,
                regex::Regex::new(PLUS_CODE_OLD_SHAPE).ok()?,
            ))
        })
        .as_ref()
}

/// `plus_code`: the published rule and the shape the type was first defined by
/// (upper case, eight characters before the `+`, two to seven after). The
/// published rule follows the Open Location Code specification, which also takes
/// lower case, padded codes and a bare `+`; those conform but are not counted for
/// discrimination, because the type is a ceded leaf and a figure such as
/// `22000000+` is a padded code.
fn is_plus_code_discrimination_shape(value: &str) -> bool {
    let Some((rule, old_shape)) = plus_code_regexes() else {
        return false;
    };
    rule.is_match(value) && old_shape.is_match(value)
}

/// The published `mgrs` rule, copied for the same reason as [`PLUS_CODE_RULE`];
/// `mgrs_rule_copy_matches_the_taxonomy` keeps it equal to the taxonomy's.
const MGRS_RULE: &str = r"^(?:\d{1,2}[C-HJ-NP-X]|[ABYZ])[A-HJ-NP-Z]{2}(?:\d\d){1,8}$";

/// The shape `mgrs` was first defined by: a zone number, a band letter and two to
/// ten digits.
const MGRS_OLD_SHAPE: &str = r"^\d{1,2}[C-X][A-HJ-NP-Z]{2}\d{2,10}$";

fn mgrs_regexes() -> Option<&'static (regex::Regex, regex::Regex)> {
    static RULES: std::sync::OnceLock<Option<(regex::Regex, regex::Regex)>> =
        std::sync::OnceLock::new();
    RULES
        .get_or_init(|| {
            Some((
                regex::Regex::new(MGRS_RULE).ok()?,
                regex::Regex::new(MGRS_OLD_SHAPE).ok()?,
            ))
        })
        .as_ref()
}

/// `mgrs`: the published rule and the shape the type was first defined by (a
/// zone number, and two to ten digits). The published rule also takes polar UPS
/// references, which have no zone number, and twelve to sixteen digits; those
/// conform but are not counted for discrimination, because the type is a ceded
/// leaf and a UPS reference's shape (a letter, two letters, digits) is also that
/// of a product code such as `ABC1234`.
fn is_mgrs_discrimination_shape(value: &str) -> bool {
    let Some((rule, old_shape)) = mgrs_regexes() else {
        return false;
    };
    rule.is_match(value) && old_shape.is_match(value)
}

/// The published `geohash` rule, copied for the same reason as [`PLUS_CODE_RULE`];
/// `geohash_rule_copy_matches_the_taxonomy` keeps it equal to the taxonomy's.
const GEOHASH_RULE: &str = r"^[0-9b-hjkmnp-z]{1,20}$";

/// The rule the type was first defined by: six to twelve characters.
const GEOHASH_OLD_SHAPE: &str = r"^[0-9b-hjkmnp-z]{6,12}$";

fn geohash_regexes() -> Option<&'static (regex::Regex, regex::Regex)> {
    static RULES: std::sync::OnceLock<Option<(regex::Regex, regex::Regex)>> =
        std::sync::OnceLock::new();
    RULES
        .get_or_init(|| {
            Some((
                regex::Regex::new(GEOHASH_RULE).ok()?,
                regex::Regex::new(GEOHASH_OLD_SHAPE).ok()?,
            ))
        })
        .as_ref()
}

/// `geohash`: the published rule and the rule the type was first defined by (six
/// to twelve characters). The published rule follows PostGIS and BigQuery (one to
/// twenty), which would confirm short lowercase words and 13- to 20-digit
/// numbers (epoch milliseconds, card numbers); those conform but are not counted
/// for discrimination.
fn is_geohash_discrimination_shape(value: &str) -> bool {
    let Some((rule, old_shape)) = geohash_regexes() else {
        return false;
    };
    rule.is_match(value) && old_shape.is_match(value)
}

#[cfg(test)]
mod coordinate_rule_copies {
    fn published(label: &str) -> String {
        let doc: serde_yaml::Value =
            serde_yaml::from_str(include_str!("../../../labels/definitions_geography.yaml"))
                .expect("parse geography definitions");
        doc[label]["validation"]["pattern"]
            .as_str()
            .expect("pattern")
            .to_string()
    }

    #[test]
    fn plus_code_rule_copy_matches_the_taxonomy() {
        assert_eq!(
            super::PLUS_CODE_RULE,
            published("geography.coordinate.plus_code")
        );
    }

    #[test]
    fn mgrs_rule_copy_matches_the_taxonomy() {
        assert_eq!(super::MGRS_RULE, published("geography.coordinate.mgrs"));
    }

    #[test]
    fn geohash_rule_copy_matches_the_taxonomy() {
        assert_eq!(
            super::GEOHASH_RULE,
            published("geography.coordinate.geohash")
        );
    }
}

/// What `street_suffix` counts for discrimination: the English forms the type was
/// first defined with, plus the full words added from the national sheets. A copy,
/// because the library cannot read `labels/` when built from the crates.io package;
/// `street_suffix_counted_words_match_the_taxonomy` keeps it inside the taxonomy's
/// enum and the remainder equal to the abbreviations left out on purpose.
const STREET_SUFFIX_COUNTED: [&str; 23] = [
    "Street",
    "St",
    "Avenue",
    "Ave",
    "Boulevard",
    "Blvd",
    "Road",
    "Rd",
    "Lane",
    "Ln",
    "Way",
    "Court",
    "Ct",
    "Drive",
    "Dr",
    "Circle",
    "Place",
    "Plaza",
    "Square",
    "Rue",
    "Crescent",
    "Terrace",
    "Close",
];

/// The published entries that conform but are not counted: two- to four-letter
/// national abbreviations that are also country, currency and airport codes, and
/// the German `str` and `Str.`.
#[cfg(test)]
const STREET_SUFFIX_NOT_COUNTED: [&str; 7] = ["CRT", "AV", "BOUL", "BVD", "BD", "str", "Str."];

/// `street_suffix`: the English suffix words and abbreviations, `Rue`, `Crescent`,
/// `Terrace` and `Close`, in any ASCII case. The published rule also takes the
/// national abbreviations (`BD`, `AV`, `CRT`, `BVD`, `BOUL`) and `str` / `Str.`,
/// which would confirm country, currency and airport codes; those conform but are
/// not counted for discrimination. Every counted word is in the published enum.
fn is_street_suffix_discrimination_shape(value: &str) -> bool {
    STREET_SUFFIX_COUNTED
        .iter()
        .any(|w| w.eq_ignore_ascii_case(value))
}

#[cfg(test)]
mod street_suffix_copy {
    #[test]
    fn street_suffix_counted_words_match_the_taxonomy() {
        let doc: serde_yaml::Value =
            serde_yaml::from_str(include_str!("../../../labels/definitions_geography.yaml"))
                .expect("parse geography definitions");
        let published: Vec<String> = doc["geography.address.street_suffix"]["validation"]["enum"]
            .as_sequence()
            .expect("street_suffix enum")
            .iter()
            .map(|v| v.as_str().expect("enum string").to_lowercase())
            .collect();
        for w in super::STREET_SUFFIX_COUNTED {
            assert!(published.contains(&w.to_lowercase()), "{w} is published");
        }
        for w in super::STREET_SUFFIX_NOT_COUNTED {
            assert!(published.contains(&w.to_lowercase()), "{w} is published");
            assert!(
                !super::is_street_suffix_discrimination_shape(w),
                "{w} is not counted"
            );
        }
        // Every published entry is either counted or deliberately left out
        // (LANE is the case-folded twin of Lane).
        for p in &published {
            let counted = super::STREET_SUFFIX_COUNTED
                .iter()
                .any(|w| w.to_lowercase() == *p);
            let left_out = super::STREET_SUFFIX_NOT_COUNTED
                .iter()
                .any(|w| w.to_lowercase() == *p);
            assert!(
                counted || left_out,
                "{p} is neither counted nor listed as left out"
            );
        }
    }
}

/// The published `smiles` rule, copied because the library cannot read `labels/`
/// when built from the crates.io package; `smiles_rule_copy_matches_the_taxonomy`
/// keeps it equal to the taxonomy's.
const SMILES_RULE: &str = r"^[A-Za-z0-9@+\-\[\]\(\)\\/#=%.:*$]+$";

/// The class `smiles` was first defined by, without `*` and `$`.
const SMILES_OLD_SHAPE: &str = r"^[A-Za-z0-9@+\-\[\]\(\)\\/#=%.:]+$";

fn smiles_regexes() -> Option<&'static (regex::Regex, regex::Regex)> {
    static RULES: std::sync::OnceLock<Option<(regex::Regex, regex::Regex)>> =
        std::sync::OnceLock::new();
    RULES
        .get_or_init(|| {
            Some((
                regex::Regex::new(SMILES_RULE).ok()?,
                regex::Regex::new(SMILES_OLD_SHAPE).ok()?,
            ))
        })
        .as_ref()
}

/// `smiles`: the published rule and the class the type was first defined by.
/// OpenSMILES adds the wildcard atom `*` and the quadruple bond `$`; values with
/// them conform but are not counted for discrimination, because the rule
/// already confirms a tenth of random printable ASCII and these two characters
/// raise that.
fn is_smiles_discrimination_shape(value: &str) -> bool {
    let Some((rule, old_shape)) = smiles_regexes() else {
        return false;
    };
    rule.is_match(value) && old_shape.is_match(value)
}

#[cfg(test)]
mod smiles_rule_copy {
    #[test]
    fn smiles_rule_copy_matches_the_taxonomy() {
        let doc: serde_yaml::Value = serde_yaml::from_str(include_str!(
            "../../../labels/definitions_representation.yaml"
        ))
        .expect("parse representation definitions");
        let published = doc["representation.scientific.smiles"]["validation"]["pattern"]
            .as_str()
            .expect("smiles pattern");
        assert_eq!(super::SMILES_RULE, published);
    }
}

/// The published `protein_sequence` rule, copied because the library cannot read
/// `labels/` when built from the crates.io package;
/// `protein_sequence_rule_copy_matches_the_taxonomy` keeps it equal to the
/// taxonomy's.
const PROTEIN_SEQUENCE_RULE: &str = r"^[ABCDEFGHIKLMNOPQRSTUVWXYZ*-]+$";

/// The class `protein_sequence` was first defined by: the 20 standard letters, `X`
/// and `*`.
const PROTEIN_SEQUENCE_OLD_SHAPE: &str = r"^[ACDEFGHIKLMNPQRSTVWXY*]+$";

fn protein_sequence_regexes() -> Option<&'static (regex::Regex, regex::Regex)> {
    static RULES: std::sync::OnceLock<Option<(regex::Regex, regex::Regex)>> =
        std::sync::OnceLock::new();
    RULES
        .get_or_init(|| {
            Some((
                regex::Regex::new(PROTEIN_SEQUENCE_RULE).ok()?,
                regex::Regex::new(PROTEIN_SEQUENCE_OLD_SHAPE).ok()?,
            ))
        })
        .as_ref()
}

/// `protein_sequence`: the published rule and the class the type was first
/// defined by (the 20 standard letters, `X` and `*`). The published rule follows
/// the IUPAC one-letter code and NCBI BLAST, which add `B`, `Z`, `U`, `O` and the
/// gap `-`; those conform but are not counted for discrimination, because
/// uppercase words such as `HELLO` or `BOOK` are made of those letters.
fn is_protein_sequence_discrimination_shape(value: &str) -> bool {
    let Some((rule, old_shape)) = protein_sequence_regexes() else {
        return false;
    };
    rule.is_match(value) && old_shape.is_match(value)
}

#[cfg(test)]
mod protein_sequence_rule_copy {
    #[test]
    fn protein_sequence_rule_copy_matches_the_taxonomy() {
        let doc: serde_yaml::Value = serde_yaml::from_str(include_str!(
            "../../../labels/definitions_representation.yaml"
        ))
        .expect("parse representation definitions");
        let published = doc["representation.scientific.protein_sequence"]["validation"]["pattern"]
            .as_str()
            .expect("protein_sequence pattern");
        assert_eq!(super::PROTEIN_SEQUENCE_RULE, published);
    }
}

/// The three-letter `EN_AU` state and territory codes of `state_code`'s
/// `validation_by_locale`. A copy, because the library cannot read `labels/`
/// when built from the crates.io package; the test
/// `state_code_au_codes_match_the_taxonomy` keeps it equal to the taxonomy's.
const STATE_CODE_AU_THREE_LETTER: [&str; 5] = ["ACT", "NSW", "QLD", "TAS", "VIC"];

/// `state_code`: two uppercase letters, or one of the `EN_AU` three-letter codes.
/// The published rule takes any two or three uppercase letters (ISO 3166-2:AU
/// codes run to three), which would confirm three-letter airport and currency
/// codes; this keeps column discrimination at the shapes state codes take. Every
/// such value also passes the published rule.
fn is_state_code_discrimination_shape(value: &str) -> bool {
    let b = value.as_bytes();
    (b.len() == 2 && b.iter().all(u8::is_ascii_uppercase))
        || STATE_CODE_AU_THREE_LETTER.contains(&value)
}

#[cfg(test)]
mod state_code_copy {
    #[test]
    fn state_code_au_codes_match_the_taxonomy() {
        let doc: serde_yaml::Value =
            serde_yaml::from_str(include_str!("../../../labels/definitions_geography.yaml"))
                .expect("parse geography definitions");
        let au = doc["geography.location.state_code"]["validation_by_locale"]["EN_AU"]["enum"]
            .as_sequence()
            .expect("EN_AU enum");
        let mut three: Vec<&str> = au
            .iter()
            .filter_map(|c| c.as_str())
            .filter(|c| c.len() == 3)
            .collect();
        three.sort_unstable();
        assert_eq!(three, super::STATE_CODE_AU_THREE_LETTER);
    }
}

/// The published `geography.format.wkt` rule. A copy, because the library cannot
/// read `labels/` when built from the crates.io package; the test
/// `wkt_rule_copy_matches_the_taxonomy` keeps it equal to the taxonomy's.
const WKT_RULE: &str = "^(?:[Pp][Oo][Ii][Nn][Tt]|[Ll][Ii][Nn][Ee][Ss][Tt][Rr][Ii][Nn][Gg]|[Pp][Oo][Ll][Yy][Gg][Oo][Nn]|[Mm][Uu][Ll][Tt][Ii][Pp][Oo][Ii][Nn][Tt]|[Mm][Uu][Ll][Tt][Ii][Ll][Ii][Nn][Ee][Ss][Tt][Rr][Ii][Nn][Gg]|[Mm][Uu][Ll][Tt][Ii][Pp][Oo][Ll][Yy][Gg][Oo][Nn]|[Gg][Ee][Oo][Mm][Ee][Tt][Rr][Yy][Cc][Oo][Ll][Ll][Ee][Cc][Tt][Ii][Oo][Nn]|[Tt][Rr][Ii][Aa][Nn][Gg][Ll][Ee]|[Pp][Oo][Ll][Yy][Hh][Ee][Dd][Rr][Aa][Ll][Ss][Uu][Rr][Ff][Aa][Cc][Ee]|[Tt][Ii][Nn])\\s*(?:[Zz][Mm]|[Zz]|[Mm])?\\s*(?:\\(|[Ee][Mm][Pp][Tt][Yy])[\\s\\S]*$";

/// What `wkt` counts beyond the published rule (which fixes the keyword, ASCII
/// only): `EMPTY` straight after the keyword, or a `(` followed, before the first
/// `)`, by a coordinate pair (a number, white space, a number) or a geometry
/// keyword then `EMPTY`. The
/// case-insensitive part is ASCII-only (`(?i-u:...)`).
const WKT_BODY: &str = "(?s)^(?:[A-Za-z]+\\s*[ZMzm]{0,2}\\s*(?i-u:empty)\\s*$|[^(]*\\([^)]*?(?:[-+]?[0-9]+(?:\\.[0-9]+)?\\s+[-+]?[.0-9]|(?i-u:\\b(?:point|linestring|polygon|multipoint|multilinestring|multipolygon|geometrycollection|triangle|polyhedralsurface|tin)\\s*(?:zm|z|m)?\\s*empty\\b)))";

/// `wkt`: the published rule and a body that is `EMPTY` or holds a coordinate pair
/// or `EMPTY` inside the parentheses. The published rule checks nothing past the opening
/// parenthesis, so `Triangle (1999)` and `Point (of sale)` conform; with no
/// coordinate pair they do not count for discrimination or for a ceded recovery.
fn is_wkt_discrimination_shape(value: &str) -> bool {
    static RULES: std::sync::OnceLock<(regex::Regex, regex::Regex)> = std::sync::OnceLock::new();
    let (rule, body) = RULES.get_or_init(|| {
        (
            regex::Regex::new(WKT_RULE).expect("wkt published rule"),
            regex::Regex::new(WKT_BODY).expect("wkt detector body"),
        )
    });
    rule.is_match(value) && body.is_match(value)
}

#[cfg(test)]
mod wkt_rule_copy {
    #[test]
    fn wkt_rule_copy_matches_the_taxonomy() {
        let doc: serde_yaml::Value =
            serde_yaml::from_str(include_str!("../../../labels/definitions_geography.yaml"))
                .expect("parse geography definitions");
        let published = doc["geography.format.wkt"]["validation"]["pattern"]
            .as_str()
            .expect("wkt pattern");
        assert_eq!(super::WKT_RULE, published);
    }
}

/// `tsid`: the published rule (13 Crockford base32 characters, first character
/// at most F) and at least one letter. The published rule is source-shaped, so it
/// accepts every 13-digit number (the first character may be any hex digit),
/// which covers every 13-digit Unix-millisecond timestamp, 2001 to 2286; a real
/// TSID is all digits about one time in a million, so requiring a letter keeps
/// column discrimination off those.
fn is_tsid_shape(value: &str) -> bool {
    let b = value.as_bytes();
    b.len() == 13
        && b[0].is_ascii_hexdigit()
        && b[1..].iter().all(|c| {
            c.is_ascii_digit()
                || (c.is_ascii_alphabetic()
                    && !matches!(c.to_ascii_uppercase(), b'I' | b'L' | b'O' | b'U'))
        })
        && b.iter().any(u8::is_ascii_alphabetic)
}

/// `npi`: a number in the issued range (first digit 1 or 2) whose check digit
/// passes. The published rule follows the CMS check-digit document, which leaves
/// other first digits reserved rather than invalid, so it accepts any ten digits;
/// this keeps column discrimination at the range NPIs are issued from.
fn is_issued_npi(value: &str) -> bool {
    let b = value.as_bytes();
    b.len() == 10
        && matches!(b[0], b'1' | b'2')
        && b.iter().all(u8::is_ascii_digit)
        && crate::checksum::npi(value)
}

/// Whether `value` passes for `label`: the published rule, and the detector as
/// well when there is one. A label with no published rule (or an unknown one) never
/// passes, detector or not, matching the veto. The rule is resolved from the taxonomy's compiled cache or compiled on a
/// miss (the same resolution `resolve_label_validator` gives `ceded_leaf_recovery`).
///
/// The profile call sites keep their own validator lookup and call `detector_for`
/// for the detector, but they still apply the published rule through
/// `passes_detector_or_rule` (or its uncompiled twin), so a failed lookup behaves
/// at each as it did before; this form serves callers with no lookup of their own.
pub fn value_passes_for_discrimination(value: &str, label: &str, tax: &Taxonomy) -> bool {
    let Some(rule) = resolve_label_validator(label, tax) else {
        return false;
    };
    passes_detector_or_rule(detector_for(label), &rule, value)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn taxonomy(compiled: bool) -> Taxonomy {
        let mut dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        dir.pop();
        dir.pop();
        let mut tax = Taxonomy::from_directory(dir.join("labels")).expect("load labels");
        if compiled {
            tax.compile_validators();
        }
        tax
    }

    #[test]
    fn detector_never_widens_the_published_rule() {
        let tax = taxonomy(true);
        let label = "representation.scientific.smiles";
        let rule = tax.get_validator(label).expect("smiles rule");
        let detector = detector_for(label);
        assert!(passes_detector_or_rule(detector, rule, "CC(=O)O"));
        let long = "C".repeat(1001);
        assert!(!rule.is_valid(&long), "the rule's maxLength rejects it");
        assert!(!passes_detector_or_rule(detector, rule, &long));
        let validation = tax.get(label).unwrap().validation.as_ref().unwrap();
        assert!(!passes_detector_or_uncompiled_rule(
            detector, validation, &long
        ));
        assert!(passes_detector_or_uncompiled_rule(
            detector, validation, "CC(=O)O"
        ));
    }

    #[test]
    fn cusip_detector_counts_a_placement_number_only_with_its_check_digit() {
        let tax = taxonomy(true);
        let detect = detector_for("finance.securities.cusip").expect("cusip detector");
        let with_check = |body: &str| {
            (0..=9)
                .map(|d| format!("{body}{d}"))
                .find(|c| crate::checksum::cusip(c))
                .expect("one digit completes it")
        };
        let rule = resolve_label_validator("finance.securities.cusip", &tax).expect("rule");
        for body in ["12345*10", "12345@10", "12345#10"] {
            let good = with_check(body);
            assert!(detect(&good) && rule.is_valid(&good), "{good}");
            let bad = (0..=9)
                .map(|d| format!("{body}{d}"))
                .find(|c| !crate::checksum::cusip(c))
                .unwrap();
            assert!(rule.is_valid(&bad) && !detect(&bad), "{bad}");
        }
        // Values with no reserved character are counted as the rule counts them.
        for v in ["037833100", "037833101", "17275R102"] {
            assert!(detect(v), "{v}");
        }
        assert!(!rule.is_valid("12345678*"));
    }

    #[test]
    fn ticker_detector_keeps_the_alphabetic_shape_and_not_bare_digits() {
        let tax = taxonomy(true);
        let detect = detector_for("finance.securities.ticker").expect("ticker detector");
        for ok in [
            "AAPL",
            "A",
            "BRK-B",
            "BF.B",
            "BRK/B",
            "ABCDEFG",
            "ABCD.WXYZ",
        ] {
            assert!(detect(ok), "{ok}");
        }
        for bad in [
            "5",
            "0005",
            "000001",
            "aapl",
            "AAPL1",
            "ABCDEFGH",
            "BRK-",
            "-B",
            "BRK-b",
            "A.B.C",
            "ABCD.VWXYZ",
            "",
        ] {
            assert!(!detect(bad), "{bad}");
        }
        // The published rule takes the digits the detector does not count, and
        // the detector never accepts what the rule rejects.
        let rule = resolve_label_validator("finance.securities.ticker", &tax).expect("rule");
        for v in ["5", "0005", "123456", "AAPL", "BRK-B"] {
            assert!(rule.is_valid(v), "{v}");
        }
        for v in ["5", "0005", "123456"] {
            assert!(!passes_detector_or_rule(Some(detect), &rule, v), "{v}");
        }
        for v in ["1234567", "aapl"] {
            assert!(!rule.is_valid(v) && !detect(v), "{v}");
        }
    }

    #[test]
    fn username_detector_keeps_the_old_shape_and_allows_trailing_dollar() {
        let detect = detector_for("identity.person.username").expect("username detector");
        for ok in ["alice", "bob.smith", "svc$", "abc", &"a".repeat(32)] {
            assert!(detect(ok), "{ok}");
        }
        for bad in [
            "ab",
            "ab$",
            "a$b",
            "$alice",
            "al ice",
            "123e4567-e89b-12d3-a456-426614174000",
            &"a".repeat(40),
            &"a".repeat(33),
        ] {
            assert!(!detect(bad), "{bad}");
        }
    }

    /// The locale branches of the attractor sites consult only the published
    /// rule, so a detector label must never reach them.
    #[test]
    fn detector_labels_have_no_locale_rules_the_detector_could_contradict() {
        let tax = taxonomy(false);
        let labels = [
            "identity.person.username",
            "identity.medical.npi",
            "technology.identifier.tsid",
            "container.object.csv",
            "container.object.yaml",
            "container.key_value.query_string",
            "container.object.xml",
            "container.object.json",
            "geography.location.state_code",
            "geography.format.wkt",
            "geography.coordinate.plus_code",
            "geography.coordinate.mgrs",
            "geography.coordinate.geohash",
            "geography.address.street_suffix",
            "geography.transportation.hs_code",
            "representation.scientific.protein_sequence",
            "representation.scientific.smiles",
            "technology.internet.hostname",
            "technology.internet.ip_v6",
            "technology.development.calver",
            "technology.cryptographic.jwt",
            "representation.file.mime_type",
            "finance.securities.ticker",
            "finance.securities.cusip",
            "identity.government.ein",
            "identity.medical.ndc",
            "identity.medical.icd10",
            "identity.person.gender_code",
            "finance.currency.currency_code",
            "datetime.date.abbreviated_month",
        ];
        // `state_code` has locale rules. Its locale enums hold only shapes its
        // detector counts (two letters, or an EN_AU three-letter code), so the
        // locale branches, which consult the enums alone, cannot disagree.
        let with_locale_rules = ["geography.location.state_code"];
        for label in labels {
            assert!(detector_for(label).is_some(), "{label} has a detector");
            let def = tax.get(label).expect("label in taxonomy");
            if with_locale_rules.contains(&label) {
                let by_locale = def.validation_by_locale.as_ref().expect("locale rules");
                for (locale, rule) in by_locale {
                    assert!(
                        rule.pattern.is_none(),
                        "{label} {locale} has a pattern the detector could contradict"
                    );
                    for code in rule.enum_values.as_ref().expect("locale enum") {
                        assert!(
                            detector_for(label).expect("detector")(code),
                            "{label} {locale} code {code} not counted by the detector"
                        );
                    }
                }
                continue;
            }
            assert!(
                def.validation_by_locale.is_none()
                    || def
                        .validation_by_locale
                        .as_ref()
                        .is_some_and(|m| m.is_empty()),
                "{label} has validation_by_locale"
            );
            // The fast path reads `detector_for` (xml and wkt are fast-path
            // leaves), so only the locale branches need the check above.
        }
        // Every registered detector is covered by the list above.
        for (id, _) in tax.definitions() {
            if detector_for(id).is_some() {
                assert!(labels.contains(&id.as_str()), "{id} not listed");
            }
        }
    }

    #[test]
    fn tsid_detector_is_the_published_rule_plus_a_letter() {
        let tax = taxonomy(true);
        let detect = detector_for("technology.identifier.tsid").expect("tsid detector");
        for ok in ["0JMVQ049NFN6K", "0jmvq049nfn6k", "000000000000A"] {
            assert!(detect(ok), "{ok}");
        }
        for bad in [
            "1700000000000",
            "0000000000000",
            "GAWE5HZP3SKTK",
            "0AWE5HZP3SKTU",
            "0JMVQ049NFN6",
            "0190a1b2c3d4e5f6a7b8c9d0e1f2a3b4",
        ] {
            assert!(!detect(bad), "{bad}");
        }
        // A detector never accepts what the published rule rejects.
        let rule = resolve_label_validator("technology.identifier.tsid", &tax).expect("rule");
        for v in [
            "GAWE5HZP3SKTK",
            "0AWE5HZP3SKTU",
            "0JMVQ049NFN6",
            "0JMVQ049NFN6KK",
        ] {
            assert!(!detect(v) && !rule.is_valid(v), "{v}");
        }
    }

    #[test]
    fn no_detector_means_published_rule() {
        let label = "representation.identifier.uuid";
        assert!(detector_for(label).is_none());
        let samples = [
            "123e4567-e89b-12d3-a456-426614174000",
            "00000000-0000-0000-0000-000000000000",
            "123e4567e89b12d3a456426614174000",
            "not-a-uuid",
            "",
        ];
        for compiled in [true, false] {
            let tax = taxonomy(compiled);
            let rule = tax
                .get(label)
                .and_then(|d| d.validation.as_ref())
                .map(|v| crate::validator::CompiledValidator::new(v).unwrap())
                .expect("uuid has a validation");
            for s in samples {
                assert_eq!(
                    value_passes_for_discrimination(s, label, &tax),
                    rule.is_valid(s),
                    "{s:?} (compiled cache: {compiled})"
                );
            }
        }
    }
}
