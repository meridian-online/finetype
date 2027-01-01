//! Deterministic datetime format detection (spec 2026-06-19-deterministic-datetime-parser).
//!
//! A delimited datetime string resolves to exactly ONE taxonomy leaf by its shape and
//! field ranges — there is nothing to learn. The Sense model, a flat softmax over 240
//! labels, instead *guesses* between near-identical datetime sub-formats (iso_8601 vs
//! iso_8601_milliseconds vs sql_standard vs rfc_3339) and is routinely wrong on the
//! sub-leaf even when it correctly sees "this is a timestamp". This module replaces that
//! guess with a deterministic value-based reading.
//!
//! ## Anchored regexes, precision tie-breaking, and regional disambiguation
//!
//! Every format below is anchored `^…$` and field-range checked, so most formats are
//! mutually exclusive per value. Two deliberate refinements sit on top of that:
//!
//! - **Millisecond vs microsecond overlap:** `*_millis*` (exact 3-digit fraction) and
//!   `*_micros*` (1..=6-digit fraction) overlap on 3-digit fractions. Pass 1 breaks
//!   hit-count ties in favour of the earlier table entry via strict `hits > b`, so each
//!   `*_millis*` entry precedes its `*_micros*` sibling: a pure 3-digit column wins
//!   `*_millis*`, while a 1, 2, 4, 5, 6-digit or mixed-precision fractional column wins
//!   `*_micros*`. A column mixing fractional and non-fractional values (e.g. millis and
//!   plain seconds) still clears no single format at threshold and asserts nothing.
//! - **Column-wide locale disambiguation:** Pass 2 resolves two-sided slash/dash dates
//!   (`dmy_slash`/`mdy_slash`, `dmy_short_slash`/`mdy_short_slash`,
//!   `dmy_dash`/`mdy_dash`), and Pass 3 resolves single-sided
//!   regional slash/dash timestamps (`dmy_hm`, `mdy_24h`, `dmy_dash_24h`,
//!   `mdy_12h_seconds`, `mdy_12h`), both requiring at least one value with a field above
//!   12 and zero contradictions so locale is never guessed.
//!
//! ## Over-emission safety
//!
//! Delimited formats (separators, `T`, offsets) are unmistakably datetime — a string of
//! the shape `2020-01-03 14:22:09` with valid field ranges cannot be anything else, so
//! they are reported with `delimited = true` and the caller asserts unconditionally.
//! Bare-integer formats (epoch seconds/millis/…, a 4-digit year) are reported with
//! `delimited = false`: a 10-digit integer is honestly epoch-or-id-or-phone, so the
//! caller asserts those ONLY when the model already predicted a `datetime.*` leaf
//! (corroboration). Two-digit-year slash dates are reported the same way: three short
//! numbers joined by slashes (`10/15/12`) are also scores and ratios. This module reports
//! the reading; the corroboration gate lives at the call site.

use regex::Regex;
use std::sync::OnceLock;

/// A deterministic datetime reading of a column.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DetectedDatetime {
    /// The taxonomy leaf the values parse as (e.g. `datetime.timestamp.sql_standard`).
    pub leaf: &'static str,
    /// `true` when the format carries unambiguous datetime separators (delimiters / `T` /
    /// offset / letters). A delimited reading is safe to assert regardless of the model's
    /// prediction. `false` for bare-integer formats (epoch, year) and two-digit-year slash
    /// dates, which the caller must gate on a corroborating `datetime.*` model prediction.
    pub delimited: bool,
}

/// Fraction of non-null sample values that must match a single format for it to win.
const MATCH_THRESHOLD: f64 = 0.95;
/// Minimum non-null values required to make a deterministic call at all.
const MIN_VALUES: usize = 1;

/// A single exact-anchored datetime format: a structural regex plus a field-range check.
struct Format {
    leaf: &'static str,
    delimited: bool,
    re: Regex,
    /// Range validation over the regex captures. The regex guarantees shape; this
    /// rejects e.g. month `13` or hour `25`. Group indices are format-specific.
    check: fn(&regex::Captures) -> bool,
}

fn n(c: &regex::Captures, i: usize) -> u32 {
    c.get(i).and_then(|m| m.as_str().parse().ok()).unwrap_or(0)
}
fn ok_month(m: u32) -> bool {
    (1..=12).contains(&m)
}
fn ok_day(d: u32) -> bool {
    (1..=31).contains(&d)
}
fn ok_hour(h: u32) -> bool {
    h <= 23
}
fn ok_hour12(h: u32) -> bool {
    (1..=12).contains(&h)
}
fn ok_minsec(x: u32) -> bool {
    x <= 60 // allow leap second 60
}
fn ok_year4(y: u32) -> bool {
    (1000..=9999).contains(&y)
}

// Field-range checks. Capture-group layout is documented per regex below.
fn chk_ymd(c: &regex::Captures) -> bool {
    ok_year4(n(c, 1)) && ok_month(n(c, 2)) && ok_day(n(c, 3))
}
fn chk_ymd_hms(c: &regex::Captures) -> bool {
    ok_year4(n(c, 1))
        && ok_month(n(c, 2))
        && ok_day(n(c, 3))
        && ok_hour(n(c, 4))
        && ok_minsec(n(c, 5))
        && ok_minsec(n(c, 6))
}
fn chk_ymd_hm(c: &regex::Captures) -> bool {
    ok_year4(n(c, 1))
        && ok_month(n(c, 2))
        && ok_day(n(c, 3))
        && ok_hour(n(c, 4))
        && ok_minsec(n(c, 5))
}
fn chk_ymd_hm12_opt_s(c: &regex::Captures) -> bool {
    ok_year4(n(c, 1))
        && ok_month(n(c, 2))
        && ok_day(n(c, 3))
        && ok_hour12(n(c, 4))
        && ok_minsec(n(c, 5))
        && c.get(6)
            .is_none_or(|m| m.as_str().parse::<u32>().is_ok_and(ok_minsec))
}
fn chk_ctime_offset(c: &regex::Captures) -> bool {
    let day_ok = c
        .get(1)
        .and_then(|m| m.as_str().trim().parse::<u32>().ok())
        .is_some_and(ok_day);
    day_ok
        && ok_hour(n(c, 2))
        && ok_minsec(n(c, 3))
        && ok_minsec(n(c, 4))
        && ok_hour(n(c, 5))
        && n(c, 6) <= 59
        && ok_year4(n(c, 7))
}
fn chk_ctime_tz(c: &regex::Captures) -> bool {
    let day_ok = c
        .get(1)
        .and_then(|m| m.as_str().trim().parse::<u32>().ok())
        .is_some_and(ok_day);
    day_ok && ok_hour(n(c, 2)) && ok_minsec(n(c, 3)) && ok_minsec(n(c, 4)) && ok_year4(n(c, 5))
}
fn chk_ym(c: &regex::Captures) -> bool {
    ok_year4(n(c, 1)) && ok_month(n(c, 2))
}
fn chk_hms(c: &regex::Captures) -> bool {
    ok_hour(n(c, 1)) && ok_minsec(n(c, 2)) && ok_minsec(n(c, 3))
}
fn chk_hm(c: &regex::Captures) -> bool {
    ok_hour(n(c, 1)) && ok_minsec(n(c, 2))
}
fn chk_true(_c: &regex::Captures) -> bool {
    true
}

/// The ordered format table. Most entries are mutually exclusive per value, EXCEPT the
/// `*_millis*` (exact 3-digit fraction) and `*_micros*` (1..=6-digit fraction) siblings,
/// which overlap on 3-digit fractions. `detect_datetime_format` breaks hit-count ties in
/// favour of the earlier entry via strict `hits > b`, so every `*_millis*` entry MUST
/// stay before its `*_micros*` sibling.
fn formats() -> &'static [Format] {
    static FORMATS: OnceLock<Vec<Format>> = OnceLock::new();
    FORMATS.get_or_init(|| {
        let f = |leaf, delimited, pat: &str, check: fn(&regex::Captures) -> bool| Format {
            leaf,
            delimited,
            re: Regex::new(pat).expect("static datetime regex compiles"),
            check,
        };
        let ymd = r"(\d{4})-(\d{2})-(\d{2})";
        let ymd_t = r"(\d{4})-(\d{2})-(\d{2})T(\d{2}):(\d{2}):(\d{2})";
        let ymd_sp = r"(\d{4})-(\d{2})-(\d{2}) (\d{2}):(\d{2}):(\d{2})";
        // Minute-precision (no seconds). Mutually exclusive with the seconds
        // forms above by the anchored `$` — a `…:SS` value never matches these.
        let ymd_t_hm = r"(\d{4})-(\d{2})-(\d{2})T(\d{2}):(\d{2})";
        let ymd_sp_hm = r"(\d{4})-(\d{2})-(\d{2}) (\d{2}):(\d{2})";
        vec![
            // ── ISO-8601 with `T` separator ──
            // Exact 3-digit millisecond forms precede 1..=6-digit microsecond forms:
            // detect_datetime_format breaks ties in favour of the earlier entry, so a
            // pure 3-digit column wins `*_millis*`, while 1, 2, 4, 5, 6-digit or
            // mixed-precision fractional columns win `*_micros*`.
            f(
                "datetime.timestamp.iso_8601_millis_offset",
                true,
                &format!(r"^{ymd_t}\.\d{{3}}[+-]\d{{2}}(?::?\d{{2}})?$"),
                chk_ymd_hms,
            ),
            f(
                "datetime.timestamp.iso_8601_micros_offset",
                true,
                &format!(r"^{ymd_t}\.\d{{1,6}}[+-]\d{{2}}(?::?\d{{2}})?$"),
                chk_ymd_hms,
            ),
            f(
                "datetime.timestamp.iso_8601_offset",
                true,
                &format!(r"^{ymd_t}[+-]\d{{2}}:?\d{{2}}$"),
                chk_ymd_hms,
            ),
            // Zoned ISO leaves REQUIRE a trailing Z (match the taxonomy
            // patterns, whose transforms emit `…%fZ`). Zoneless values fall
            // through to the iso_seconds/_milliseconds/_microseconds siblings
            // below — spec 2026-06-19-zoneless-iso-datetime-leaves.
            f(
                "datetime.timestamp.iso_8601_milliseconds",
                true,
                &format!(r"^{ymd_t}\.\d{{3}}Z$"),
                chk_ymd_hms,
            ),
            f(
                "datetime.timestamp.iso_8601_microseconds",
                true,
                &format!(r"^{ymd_t}\.\d{{1,6}}Z$"),
                chk_ymd_hms,
            ),
            f(
                "datetime.timestamp.iso_8601",
                true,
                &format!(r"^{ymd_t}Z$"),
                chk_ymd_hms,
            ),
            // Zoneless ISO siblings (no trailing Z, mutually exclusive with the
            // zoned leaves above by the absence of Z).
            f(
                "datetime.timestamp.iso_milliseconds",
                true,
                &format!(r"^{ymd_t}\.\d{{3}}$"),
                chk_ymd_hms,
            ),
            f(
                "datetime.timestamp.iso_microseconds",
                true,
                &format!(r"^{ymd_t}\.\d{{1,6}}$"),
                chk_ymd_hms,
            ),
            f(
                "datetime.timestamp.iso_seconds",
                true,
                &format!(r"^{ymd_t}$"),
                chk_ymd_hms,
            ),
            // Zoneless ISO minute precision (no seconds) — the minute rung of
            // the iso_seconds/_milliseconds/_microseconds ladder.
            f(
                "datetime.timestamp.iso_minutes",
                true,
                &format!(r"^{ymd_t_hm}$"),
                chk_ymd_hm,
            ),
            // ── SQL / space-separated ──
            f(
                "datetime.timestamp.iso_space_zulu",
                true,
                &format!(r"^{ymd_sp}Z$"),
                chk_ymd_hms,
            ),
            f(
                "datetime.timestamp.sql_utc",
                true,
                &format!(r"^{ymd_sp}(?:\.\d{{1,6}})? (?:UTC|GMT)$"),
                chk_ymd_hms,
            ),
            f(
                "datetime.timestamp.sql_microseconds_offset",
                true,
                &format!(r"^{ymd_sp}\.\d{{6}}[+-]\d{{2}}:?\d{{2}}$"),
                chk_ymd_hms,
            ),
            f(
                // rfc_3339 space form carries a four-digit (or colon) offset;
                // pg_short_offset, below, is the two-digit-offset sibling.
                "datetime.timestamp.rfc_3339",
                true,
                &format!(r"^{ymd_sp} ?[+-]\d{{2}}:?\d{{2}}$"),
                chk_ymd_hms,
            ),
            // PostgreSQL ISO output: a two-digit offset (`+03`), with a fraction of
            // one to six digits or none. The offset is exactly two digits to the
            // end, so it never matches the four-digit offsets above.
            f(
                "datetime.timestamp.pg_short_offset",
                true,
                &format!(r"^{ymd_sp}(?:\.\d{{1,6}})?[+-]\d{{2}}$"),
                chk_ymd_hms,
            ),
            f(
                "datetime.timestamp.sql_milliseconds",
                true,
                &format!(r"^{ymd_sp}\.\d{{3}}$"),
                chk_ymd_hms,
            ),
            f(
                "datetime.timestamp.sql_microseconds",
                true,
                &format!(r"^{ymd_sp}\.\d{{1,6}}$"),
                chk_ymd_hms,
            ),
            f(
                "datetime.timestamp.sql_standard",
                true,
                &format!(r"^{ymd_sp}$"),
                chk_ymd_hms,
            ),
            // Space-separated minute precision (no seconds) — DuckDB parses
            // this natively as a TIMESTAMP; the minute sibling of sql_standard.
            f(
                "datetime.timestamp.sql_minutes",
                true,
                &format!(r"^{ymd_sp_hm}$"),
                chk_ymd_hm,
            ),
            // Year-first 12-hour datetime (minute or second precision).
            f(
                "datetime.timestamp.ymd_12h",
                true,
                r"^(\d{4})-(\d{2})-(\d{2}) (\d{1,2}):(\d{2})(?::(\d{2}))? [APap][Mm]$",
                chk_ymd_hm12_opt_s,
            ),
            // ── Slash / dot / dash regional timestamps ──
            f(
                "datetime.timestamp.slash_ymd_24h",
                true,
                r"^(\d{4})/(\d{2})/(\d{2}) (\d{2}):(\d{2}):(\d{2})$",
                chk_ymd_hms,
            ),
            f(
                "datetime.timestamp.dot_ymd_24h",
                true,
                r"^(\d{4})\.(\d{2})\.(\d{2}) (\d{2}):(\d{2}):(\d{2})$",
                chk_ymd_hms,
            ),
            // ── ctime with offset or zone abbreviation ──
            f(
                "datetime.timestamp.ctime_offset",
                true,
                r"^(?:Mon|Tue|Wed|Thu|Fri|Sat|Sun) (?:Jan|Feb|Mar|Apr|May|Jun|Jul|Aug|Sep|Oct|Nov|Dec) ([\s\d]?\d) (\d{2}):(\d{2}):(\d{2}) [+-](\d{2}):?(\d{2}) (\d{4})$",
                chk_ctime_offset,
            ),
            f(
                "datetime.timestamp.ctime_tz",
                true,
                r"^(?:Mon|Tue|Wed|Thu|Fri|Sat|Sun) (?:Jan|Feb|Mar|Apr|May|Jun|Jul|Aug|Sep|Oct|Nov|Dec) ([\s\d]?\d) (\d{2}):(\d{2}):(\d{2}) [A-Z]{2,5} (\d{4})$",
                chk_ctime_tz,
            ),
            // ── Dates ──
            f("datetime.date.iso", true, &format!(r"^{ymd}$"), chk_ymd),
            f(
                "datetime.date.ymd_slash",
                true,
                r"^(\d{4})/(\d{2})/(\d{2})$",
                chk_ymd,
            ),
            f(
                "datetime.date.ymd_dot",
                true,
                r"^(\d{4})\.(\d{2})\.(\d{2})$",
                chk_ymd,
            ),
            f(
                "datetime.date.year_month",
                true,
                r"^(\d{4})-(\d{2})$",
                chk_ym,
            ),
            // ── Times ──
            f(
                "datetime.time.iso",
                true,
                r"^(\d{2}):(\d{2}):(\d{2})\.\d{1,9}$",
                chk_hms,
            ),
            f(
                "datetime.time.hms_24h",
                true,
                r"^(\d{1,2}):(\d{2}):(\d{2})$",
                chk_hms,
            ),
            f("datetime.time.hm_24h", true, r"^(\d{2}):(\d{2})$", chk_hm),
            // ── Bare integers (NOT delimited — caller gates on a datetime.* model call) ──
            f("datetime.epoch.unix_seconds", false, r"^\d{10}$", chk_true),
            f(
                "datetime.epoch.unix_milliseconds",
                false,
                r"^\d{13}$",
                chk_true,
            ),
            f(
                "datetime.epoch.unix_microseconds",
                false,
                r"^\d{16}$",
                chk_true,
            ),
            f(
                "datetime.timestamp.epoch_nanoseconds",
                false,
                r"^\d{19}$",
                chk_true,
            ),
            f("datetime.component.year", false, r"^(\d{4})$", |c| {
                // A plausible calendar year, not any 4-digit integer.
                (1700..=2200).contains(&n(c, 1))
            }),
        ]
    })
}

/// Does this single value match this exact format (shape + field ranges)?
fn matches(fmt: &Format, value: &str) -> bool {
    match fmt.re.captures(value) {
        Some(caps) => (fmt.check)(&caps),
        None => false,
    }
}

/// The locale-ambiguous `dd/mm/yyyy` ↔ `mm/dd/yyyy` (and dash) families. Structurally one
/// shape; the leaf is decided by which positional field exceeds 12 ACROSS the column.
/// Returns `None` when undecidable (every value's first two fields ≤ 12) or contradictory
/// (evidence for both) — we never guess locale.
struct AmbiguousFamily {
    re: Regex,
    /// See [`DetectedDatetime::delimited`].
    delimited: bool,
    /// leaf when field 1 is the day (day-first)
    day_first_leaf: &'static str,
    /// leaf when field 2 is the day (month-first)
    month_first_leaf: &'static str,
}

fn ambiguous_families() -> &'static [AmbiguousFamily] {
    static FAMS: OnceLock<Vec<AmbiguousFamily>> = OnceLock::new();
    FAMS.get_or_init(|| {
        vec![
            AmbiguousFamily {
                re: Regex::new(r"^(\d{1,2})/(\d{1,2})/(\d{4})$").unwrap(),
                delimited: true,
                day_first_leaf: "datetime.date.dmy_slash",
                month_first_leaf: "datetime.date.mdy_slash",
            },
            AmbiguousFamily {
                re: Regex::new(r"^(\d{1,2})/(\d{1,2})/(\d{2})$").unwrap(),
                delimited: false,
                day_first_leaf: "datetime.date.dmy_short_slash",
                month_first_leaf: "datetime.date.mdy_short_slash",
            },
            AmbiguousFamily {
                re: Regex::new(r"^(\d{2})-(\d{2})-(\d{4})$").unwrap(),
                delimited: true,
                day_first_leaf: "datetime.date.dmy_dash",
                month_first_leaf: "datetime.date.mdy_dash",
            },
        ]
    })
}

/// Resolve an ambiguous family over a whole column. Returns the leaf when ≥ threshold of
/// values fit the shape AND the column carries one-directional disambiguating evidence.
fn resolve_ambiguous(fam: &AmbiguousFamily, values: &[&str]) -> Option<&'static str> {
    let mut matched = 0usize;
    let mut day_first = false; // saw field1 in 13..=31 (and field2 a valid month)
    let mut month_first = false; // saw field2 in 13..=31 (and field1 a valid month)
    for v in values {
        let caps = match fam.re.captures(v) {
            Some(c) => c,
            None => continue,
        };
        let f1 = n(&caps, 1);
        let f2 = n(&caps, 2);
        // Both fields must be a plausible day or month, and a four-digit year plausible.
        let ok_year = caps[3].len() == 2 || ok_year4(n(&caps, 3));
        if !ok_year || !(1..=31).contains(&f1) || !(1..=31).contains(&f2) {
            continue;
        }
        matched += 1;
        if f1 > 12 && f2 <= 12 {
            day_first = true;
        }
        if f2 > 12 && f1 <= 12 {
            month_first = true;
        }
    }
    if values.is_empty() || (matched as f64) < (values.len() as f64) * MATCH_THRESHOLD {
        return None;
    }
    match (day_first, month_first) {
        (true, false) => Some(fam.day_first_leaf),
        (false, true) => Some(fam.month_first_leaf),
        // Undecidable (no field > 12) or contradictory (both) — never guess locale.
        _ => None,
    }
}

/// Deterministically read a column's datetime format from its sample values.
///
/// Returns `Some` when ≥95% of the non-null values parse as exactly one format. Delimited
/// readings (`delimited = true`) are safe to assert unconditionally; the others
/// (`delimited = false`) must be gated by the caller on a corroborating `datetime.*` model
/// prediction. Returns `None` for empty, mixed, or non-datetime columns.
pub fn detect_datetime_format<S: AsRef<str>>(samples: &[S]) -> Option<DetectedDatetime> {
    let values: Vec<&str> = samples
        .iter()
        .map(|s| s.as_ref().trim())
        .filter(|s| !s.is_empty())
        .collect();
    if values.len() < MIN_VALUES {
        return None;
    }
    let total = values.len() as f64;

    // Pass 1: per-value-unambiguous formats (plus overlapping `*_millis*`/`*_micros*`
    // pairs where table order decides ties via strict `hits > b`, so exact 3-digit
    // columns stay on `*_millis*` while 1, 2, 4, 5, 6-digit or mixed columns win
    // `*_micros*`).
    let mut best: Option<(&Format, usize)> = None;
    for fmt in formats() {
        let hits = values.iter().filter(|v| matches(fmt, v)).count();
        if hits as f64 >= total * MATCH_THRESHOLD && best.map(|(_, b)| hits > b).unwrap_or(true) {
            best = Some((fmt, hits));
        }
    }
    if let Some((fmt, _)) = best {
        return Some(DetectedDatetime {
            leaf: fmt.leaf,
            delimited: fmt.delimited,
        });
    }

    // Pass 2: locale-ambiguous slash/dash families, resolved by column-wide field ranges.
    for fam in ambiguous_families() {
        if let Some(leaf) = resolve_ambiguous(fam, &values) {
            return Some(DetectedDatetime {
                leaf,
                delimited: fam.delimited,
            });
        }
    }

    // Pass 3: single-sided regional slash/dash timestamps (`dmy_hm`, `mdy_24h`,
    // `dmy_dash_24h`, `mdy_12h_seconds`, `mdy_12h`), resolved only when column-wide
    // field ranges prove the day/month order so locale is never guessed.
    if let Some(leaf) = resolve_unambiguous_regional_timestamp(&values) {
        return Some(DetectedDatetime {
            leaf,
            delimited: true,
        });
    }

    None
}

/// Whether every non-empty value is a calendar-valid `YYYYMMDD` date (year 1000 or
/// later), with at least one value present.
///
/// Stricter than [`detect_datetime_format`] on purpose: eight bare digits are as easily a
/// key or a figure as a date, so one value that is not a real date (`17250000`,
/// `20230230`) answers for the whole column. The digits still cannot prove a date, so the
/// caller must also hold a `datetime.*` model prediction.
pub fn all_compact_ymd<S: AsRef<str>>(values: &[S]) -> bool {
    let mut seen = false;
    for v in values {
        // As ingestion trims: DuckDB's strptime rejects NBSP padding, so it stays.
        let v = crate::fast_path::trim_sample(v.as_ref());
        if v.is_empty() {
            continue;
        }
        if v.len() != 8 || !v.bytes().all(|b| b.is_ascii_digit()) {
            return false;
        }
        let year: i32 = v[..4].parse().unwrap_or(0);
        let month: u32 = v[4..6].parse().unwrap_or(0);
        let day: u32 = v[6..].parse().unwrap_or(0);
        if year < 1000 || chrono::NaiveDate::from_ymd_opt(year, month, day).is_none() {
            return false;
        }
        seen = true;
    }
    seen
}

/// A regional timestamp whose taxonomy has only one day/month side (`day_first = true`
/// for DMY, `false` for MDY). Capture groups 1, 2, 3 are always `(f1, f2, year)`; `check_time`
/// validates the trailing time capture groups.
struct SingleSidedTimestamp {
    leaf: &'static str,
    re: Regex,
    day_first: bool,
    check_time: fn(&regex::Captures) -> bool,
}

fn single_sided_timestamps() -> &'static [SingleSidedTimestamp] {
    static FAMS: OnceLock<Vec<SingleSidedTimestamp>> = OnceLock::new();
    FAMS.get_or_init(|| {
        let chk_hm24 = |c: &regex::Captures| ok_hour(n(c, 4)) && ok_minsec(n(c, 5));
        let chk_hms24 =
            |c: &regex::Captures| ok_hour(n(c, 4)) && ok_minsec(n(c, 5)) && ok_minsec(n(c, 6));
        let chk_hm24_opt_s = |c: &regex::Captures| {
            ok_hour(n(c, 4))
                && ok_minsec(n(c, 5))
                && c.get(6)
                    .is_none_or(|m| m.as_str().parse::<u32>().is_ok_and(ok_minsec))
        };
        let chk_hm12 = |c: &regex::Captures| ok_hour12(n(c, 4)) && ok_minsec(n(c, 5));
        let chk_hms12 =
            |c: &regex::Captures| ok_hour12(n(c, 4)) && ok_minsec(n(c, 5)) && ok_minsec(n(c, 6));
        vec![
            SingleSidedTimestamp {
                leaf: "datetime.timestamp.dmy_hm",
                re: Regex::new(r"^(\d{1,2})/(\d{1,2})/(\d{4}) (\d{1,2}):(\d{2})$")
                    .expect("dmy_hm regex compiles"),
                day_first: true,
                check_time: chk_hm24,
            },
            SingleSidedTimestamp {
                leaf: "datetime.timestamp.mdy_24h",
                re: Regex::new(r"^(\d{1,2})/(\d{1,2})/(\d{4}) (\d{1,2}):(\d{2}):(\d{2})$")
                    .expect("mdy_24h regex compiles"),
                day_first: false,
                check_time: chk_hms24,
            },
            SingleSidedTimestamp {
                leaf: "datetime.timestamp.dmy_dash_24h",
                re: Regex::new(r"^(\d{1,2})-(\d{1,2})-(\d{4}) (\d{1,2}):(\d{2})(?::(\d{2}))?$")
                    .expect("dmy_dash_24h regex compiles"),
                day_first: true,
                check_time: chk_hm24_opt_s,
            },
            SingleSidedTimestamp {
                leaf: "datetime.timestamp.mdy_12h_seconds",
                re: Regex::new(
                    r"^(\d{1,2})/(\d{1,2})/(\d{4}) (\d{1,2}):(\d{2}):(\d{2}) [APap][Mm]$",
                )
                .expect("mdy_12h_seconds regex compiles"),
                day_first: false,
                check_time: chk_hms12,
            },
            SingleSidedTimestamp {
                leaf: "datetime.timestamp.mdy_12h",
                re: Regex::new(r"^(\d{1,2})/(\d{1,2})/(\d{4}) (\d{1,2}):(\d{2}) [APap][Mm]$")
                    .expect("mdy_12h regex compiles"),
                day_first: false,
                check_time: chk_hm12,
            },
        ]
    })
}

/// Resolve single-sided regional timestamps only when at least one value proves the
/// expected day/month order (`f1 > 12 && f2 <= 12` for DMY, `f2 > 12 && f1 <= 12` for MDY)
/// and no value contradicts it. Ambiguous columns (every field <= 12) return `None` so
/// locale is never guessed.
fn resolve_unambiguous_regional_timestamp(values: &[&str]) -> Option<&'static str> {
    let min_hits = (values.len() as f64) * MATCH_THRESHOLD;
    for fam in single_sided_timestamps() {
        let mut hits = 0usize;
        let mut proven = false;
        let mut contradicted = false;
        for v in values {
            let Some(c) = fam.re.captures(v) else {
                continue;
            };
            let (f1, f2, y) = (n(&c, 1), n(&c, 2), n(&c, 3));
            if !ok_year4(y)
                || !(1..=31).contains(&f1)
                || !(1..=31).contains(&f2)
                || !(fam.check_time)(&c)
            {
                continue;
            }
            hits += 1;
            if fam.day_first {
                if f1 > 12 && f2 <= 12 {
                    proven = true;
                }
                if f2 > 12 {
                    contradicted = true;
                }
            } else {
                if f2 > 12 && f1 <= 12 {
                    proven = true;
                }
                if f1 > 12 {
                    contradicted = true;
                }
            }
        }
        if proven && !contradicted && (hits as f64) >= min_hits {
            return Some(fam.leaf);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn det(vals: &[&str]) -> Option<DetectedDatetime> {
        detect_datetime_format(vals)
    }
    fn leaf(vals: &[&str]) -> Option<&'static str> {
        det(vals).map(|d| d.leaf)
    }

    #[test]
    fn all_compact_ymd_needs_every_value_to_be_a_real_date() {
        assert!(all_compact_ymd(&["18651115", " 18720115 ", "", "20240229"]));
        for column in [
            vec!["18651115", "17250000"], // no month 00
            vec!["18651115", "20230229"], // not a leap year
            vec!["18651115", "05011231"], // year below 1000
            vec!["18651115", "1865-11-15"],
            vec!["18651115", "n/a"],
            vec!["18651115", "\u{a0}18720115"],
            vec!["18651115", "\u{a0}"],
            vec!["१८६५"], // non-ASCII digits, and not a panic
            vec!["", " "],
            vec![],
        ] {
            assert!(!all_compact_ymd(&column), "{column:?}");
        }
    }

    #[test]
    fn sql_standard_timestamp() {
        let d = det(&["2020-01-03 14:22:09", "1999-12-31 00:00:00"]).unwrap();
        assert_eq!(d.leaf, "datetime.timestamp.sql_standard");
        assert!(d.delimited);
    }

    #[test]
    fn zoneless_iso_reads_zoneless_leaves() {
        // No trailing Z → the zoneless siblings, by precision. spec
        // 2026-06-19-zoneless-iso-datetime-leaves.
        assert_eq!(
            leaf(&["2020-01-03T14:22:09", "2021-06-01T00:00:00"]),
            Some("datetime.timestamp.iso_seconds")
        );
        assert_eq!(
            leaf(&["2020-01-03T14:22:09.123", "2021-06-01T00:00:00.000"]),
            Some("datetime.timestamp.iso_milliseconds")
        );
        assert_eq!(
            leaf(&["2020-01-03T14:22:09.123456"]),
            Some("datetime.timestamp.iso_microseconds")
        );
    }

    #[test]
    fn minute_precision_no_seconds_reads_minute_leaves() {
        // Space form (date_of_transfer's shape) → sql_minutes; ISO-T → iso_minutes.
        // The minute rung of the precision ladder; DuckDB parses both natively.
        let d = det(&["2021-11-05 00:00", "2019-12-31 23:59"]).unwrap();
        assert_eq!(d.leaf, "datetime.timestamp.sql_minutes");
        assert!(d.delimited);
        assert_eq!(
            leaf(&["2013-06-04T01:02", "2024-01-15T10:30"]),
            Some("datetime.timestamp.iso_minutes")
        );
    }

    #[test]
    fn pg_short_offset_reads_with_and_without_a_fraction() {
        for column in [
            vec!["2022-01-06 18:00:00+03", "1997-12-17 07:37:16-08"],
            vec!["2022-01-06 18:00:00.5+03"],
            vec!["2024-01-15 14:30:00.123456-05"],
        ] {
            assert_eq!(
                leaf(&column),
                Some("datetime.timestamp.pg_short_offset"),
                "{column:?}"
            );
        }
        // Four-digit and colon offsets stay with their own leaves.
        assert_eq!(
            leaf(&["2022-01-06 18:00:00+03:00"]),
            Some("datetime.timestamp.rfc_3339")
        );
        assert_eq!(
            leaf(&["2024-01-15 14:30:00.123456-0500"]),
            Some("datetime.timestamp.sql_microseconds_offset")
        );
        // Seven fraction digits and a one-digit offset are not PostgreSQL output.
        assert_eq!(det(&["2022-01-06 18:00:00.1234567+03"]), None);
        assert_eq!(det(&["2022-01-06 18:00:00+3"]), None);
    }

    #[test]
    fn minute_and_second_forms_are_mutually_exclusive() {
        // A `…:SS` value must still win its seconds leaf, never the minute one
        // (anchored `$` guarantees this — the regression guard for the new rungs).
        assert_eq!(
            leaf(&["2021-11-05 00:00:00"]),
            Some("datetime.timestamp.sql_standard")
        );
        assert_eq!(
            leaf(&["2013-06-04T01:02:03"]),
            Some("datetime.timestamp.iso_seconds")
        );
        // Minute-precision range checks still apply (minute 61 is not a time).
        assert_eq!(det(&["2021-11-05 00:61"]), None);
    }

    #[test]
    fn zoned_iso_requires_z() {
        // A trailing Z → the zoned leaves (mutually exclusive with zoneless).
        assert_eq!(
            leaf(&["2020-01-03T14:22:09Z", "2021-06-01T00:00:00Z"]),
            Some("datetime.timestamp.iso_8601")
        );
        assert_eq!(
            leaf(&["2020-01-03T14:22:09.123Z"]),
            Some("datetime.timestamp.iso_8601_milliseconds")
        );
        assert_eq!(
            leaf(&["2020-01-03T14:22:09.123456Z"]),
            Some("datetime.timestamp.iso_8601_microseconds")
        );
    }

    #[test]
    fn iso_offset_and_micros() {
        assert_eq!(
            leaf(&["2020-01-03T14:22:09+02:00"]),
            Some("datetime.timestamp.iso_8601_offset")
        );
        assert_eq!(
            leaf(&["2020-01-03T14:22:09.123456+0200"]),
            Some("datetime.timestamp.iso_8601_micros_offset")
        );
    }

    /// The published rules for `iso_8601_offset` and `rfc_3339` accept more than
    /// this detector reads; pin where each accepted form routes, so a change to
    /// either rule shows up here.
    #[test]
    fn offset_forms_route_to_the_same_leaves() {
        for v in [
            "2024-01-01T10:00:00+05:30",
            "2024-01-01T10:00:00+0530",
            "2024-01-01 10:00:00 +0000",
            "2024-01-01 10:00:00+05:30",
        ] {
            let want = if v.contains('T') {
                "datetime.timestamp.iso_8601_offset"
            } else {
                "datetime.timestamp.rfc_3339"
            };
            assert_eq!(leaf(&[v, v, v]), Some(want), "{v}");
        }
        assert_eq!(
            leaf(&["2024-01-01 10:00:00Z"]),
            Some("datetime.timestamp.iso_space_zulu")
        );
        // The detector does not read these; the published rule accepts them.
        for v in [
            "2024-01-01T10:00:00+05",
            "2024-01-01t10:00:00+05:30",
            "2024-01-01T10:00:00+5:30",
            "2024-01-01 10:00:00z",
            "2024-01-01 10:00:00.123+05:30",
        ] {
            assert_eq!(leaf(&[v, v, v]), None, "{v}");
        }
    }

    #[test]
    fn iso_date_and_year_month() {
        assert_eq!(
            leaf(&["2020-01-03", "1999-12-31"]),
            Some("datetime.date.iso")
        );
        assert_eq!(
            leaf(&["2020-01", "1999-12"]),
            Some("datetime.date.year_month")
        );
    }

    #[test]
    fn range_validation_rejects_impossible_fields() {
        // Month 13 / day 45 / hour 25 — shape matches but ranges fail, so NOT datetime.
        assert_eq!(det(&["2020-13-03"]), None);
        assert_eq!(det(&["2020-01-45"]), None);
        assert_eq!(det(&["2020-01-03 25:00:00"]), None);
    }

    #[test]
    fn mixed_column_asserts_nothing() {
        // Some millis, some plain — no single format clears threshold.
        assert_eq!(
            det(&["2020-01-03T14:22:09.123", "2020-01-03T14:22:09"]),
            None
        );
    }

    #[test]
    fn dmy_slash_resolved_by_day_over_12() {
        // 31 in field 1 → day-first → dmy.
        assert_eq!(
            leaf(&["31/01/2020", "05/06/2019"]),
            Some("datetime.date.dmy_slash")
        );
    }

    #[test]
    fn mdy_slash_resolved_by_day_in_field_2() {
        // 31 in field 2 → day-second → mdy.
        assert_eq!(
            leaf(&["01/31/2020", "06/05/2019"]),
            Some("datetime.date.mdy_slash")
        );
    }

    #[test]
    fn undecidable_slash_locale_asserts_nothing() {
        // Every field ≤ 12 — genuinely ambiguous, we must not guess.
        assert_eq!(det(&["01/02/2020", "03/04/2019"]), None);
    }

    #[test]
    fn contradictory_slash_locale_asserts_nothing() {
        // Evidence for BOTH day-first and month-first → refuse.
        assert_eq!(det(&["31/01/2020", "01/31/2020"]), None);
    }

    #[test]
    fn bare_epoch_is_not_delimited() {
        let d = det(&["1609459200", "1612137600"]).unwrap();
        assert_eq!(d.leaf, "datetime.epoch.unix_seconds");
        assert!(!d.delimited, "bare integer must be flagged non-delimited");
    }

    #[test]
    fn bare_year_is_not_delimited_and_range_checked() {
        let d = det(&["1999", "2020", "1850"]).unwrap();
        assert_eq!(d.leaf, "datetime.component.year");
        assert!(!d.delimited);
        // 9999 is a 4-digit integer but not a plausible year.
        assert_eq!(det(&["9999", "8888"]), None);
    }

    #[test]
    fn negative_control_alphanumeric_id_is_not_datetime() {
        assert_eq!(det(&["A1B2C3", "X9Y8Z7", "Q4R5S6"]), None);
    }

    #[test]
    fn negative_control_decimal_is_not_datetime() {
        assert_eq!(det(&["3.14159", "2.71828", "1.41421"]), None);
    }

    #[test]
    fn empty_and_blank_columns() {
        assert_eq!(det(&[]), None);
        assert_eq!(det(&["", "  ", "\t"]), None);
    }

    #[test]
    fn time_only_formats() {
        assert_eq!(
            leaf(&["14:22:09", "00:00:01"]),
            Some("datetime.time.hms_24h")
        );
        assert_eq!(leaf(&["14:22", "00:00"]), Some("datetime.time.hm_24h"));
    }

    /// Every leaf the detector can emit must be a real taxonomy leaf, and a positive
    /// example must also pass that leaf's taxonomy regex — keeps this module and the
    /// taxonomy a single source of truth, so a taxonomy rename can't silently desync.
    #[test]
    fn all_emitted_leaves_exist_in_taxonomy() {
        use crate::Taxonomy;
        use std::path::PathBuf;
        let mut dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let labels = loop {
            let l = dir.join("labels");
            if l.is_dir() {
                break l;
            }
            assert!(
                dir.pop(),
                "could not locate labels/ from CARGO_MANIFEST_DIR"
            );
        };
        let tax = Taxonomy::from_directory(labels).expect("load taxonomy");
        let mut leaves: Vec<&'static str> = formats().iter().map(|f| f.leaf).collect();
        for fam in ambiguous_families() {
            leaves.push(fam.day_first_leaf);
            leaves.push(fam.month_first_leaf);
        }
        for fam in single_sided_timestamps() {
            leaves.push(fam.leaf);
        }
        for leaf in leaves {
            assert!(
                tax.get(leaf).is_some(),
                "detector emits leaf `{leaf}` absent from the taxonomy"
            );
        }
    }

    #[test]
    fn variable_fractional_seconds_and_offset_variants() {
        // Exact 3 digits still wins millis leaves (tie-breaker in favour of earlier entry).
        assert_eq!(
            leaf(&[
                "2020-06-09T12:02:22.000+0200",
                "2020-06-10T13:04:55.123+0200"
            ]),
            Some("datetime.timestamp.iso_8601_millis_offset")
        );
        assert_eq!(
            leaf(&["2016-02-09T09:03:56.526+06", "2016-02-10T10:04:57.001-05"]),
            Some("datetime.timestamp.iso_8601_millis_offset")
        );
        // 1, 2, 4, 5, 6 digits (or mixed widths) route to microsecond siblings.
        assert_eq!(
            leaf(&[
                "2020-09-23T20:13:15.3580-0400",
                "2020-09-23T20:13:54.2790-0400"
            ]),
            Some("datetime.timestamp.iso_8601_micros_offset")
        );
        assert_eq!(
            leaf(&["2012-07-26 00:28:16.0", "2012-07-27 01:15:00.5"]),
            Some("datetime.timestamp.sql_microseconds")
        );
        assert_eq!(
            leaf(&["2020-03-22T10:03:39.0", "2020-03-23T11:04:40.25"]),
            Some("datetime.timestamp.iso_microseconds")
        );
        assert_eq!(
            leaf(&["2020-02-06T09:26:24.9Z", "2020-02-07T10:27:25.12Z"]),
            Some("datetime.timestamp.iso_8601_microseconds")
        );
        // 7+ fraction digits stay unrecognised (DuckDB %f caps at 6).
        assert_eq!(det(&["2014-09-08T20:58:08.051000000"]), None);
    }

    #[test]
    fn short_slash_dates_take_their_order_from_the_whole_column() {
        for (column, want) in [
            (vec!["8/3/11", "9/17/17"], "datetime.date.mdy_short_slash"),
            (
                vec!["08/03/11", "09/17/17"],
                "datetime.date.mdy_short_slash",
            ),
            (vec!["3/8/11", "17/9/17"], "datetime.date.dmy_short_slash"),
            (
                vec!["03/08/11", "17/09/17"],
                "datetime.date.dmy_short_slash",
            ),
        ] {
            let d = det(&column).unwrap();
            assert_eq!(d.leaf, want, "{column:?}");
            // Three short numbers are not proof of a date, so the model must agree.
            assert!(!d.delimited, "{column:?}");
        }
        for column in [
            vec!["8/3/11", "9/7/17"],     // every field <= 12: order unknown
            vec!["17/3/11", "9/17/17"],   // evidence for both orders
            vec!["8/32/11", "0/17/17"],   // no such day or month
            vec!["99/12/31", "98/11/30"], // year first
            vec!["8/17/1", "9/17/2"],     // one-digit year
        ] {
            assert_eq!(det(&column), None, "{column:?}");
        }
    }

    #[test]
    fn slash_dates_without_leading_zeros_take_their_order_from_the_whole_column() {
        for (column, want) in [
            (vec!["8/3/2011", "9/17/2017"], "datetime.date.mdy_slash"),
            (vec!["3/8/2011", "17/9/2017"], "datetime.date.dmy_slash"),
            // A column may pad some values and not others.
            (vec!["08/03/2011", "9/17/2017"], "datetime.date.mdy_slash"),
            (vec!["20/01/1998", "5/5/1997"], "datetime.date.dmy_slash"),
        ] {
            let d = det(&column).unwrap();
            assert_eq!(d.leaf, want, "{column:?}");
            // A four-digit year after two slashes is a date whatever the model said.
            assert!(d.delimited, "{column:?}");
        }
        for column in [
            vec!["8/3/2011", "9/7/2017"],   // every field <= 12: order unknown
            vec!["17/3/2011", "9/17/2017"], // evidence for both orders
            vec!["8/32/2011", "0/17/2017"], // no such day or month
            vec!["8/17/0214", "9/17/9999"], // no plausible year
        ] {
            assert_eq!(det(&column), None, "{column:?}");
        }
    }

    #[test]
    fn six_new_timestamp_leaves_and_unpadded_slash_timestamps() {
        assert_eq!(
            leaf(&["04/28/2016 04:30:40 PM", "7/15/2013 2:53:55 PM"]),
            Some("datetime.timestamp.mdy_12h_seconds")
        );
        assert_eq!(
            leaf(&["5/19/2017 07:43 AM", "12/31/2019 11:59 pm"]),
            Some("datetime.timestamp.mdy_12h")
        );
        // Day > 12 in field 1 must not match month-first mdy_12h_seconds.
        assert_eq!(det(&["28/04/2016 04:30:40 PM"]), None);
        assert_eq!(
            leaf(&["15-05-2015 16:00", "28-11-2017 07:29:32"]),
            Some("datetime.timestamp.dmy_dash_24h")
        );
        // Month > 12 in field 2 must not match day-first dmy_dash_24h.
        assert_eq!(det(&["05-28-2015 16:00"]), None);
        assert_eq!(
            leaf(&["2019-10-23 03:57:33 UTC", "2018-03-01 08:13:44.456 UTC"]),
            Some("datetime.timestamp.sql_utc")
        );
        assert_eq!(
            leaf(&["2013-10-02 11:52 PM", "2013-10-03 6:05:30 am"]),
            Some("datetime.timestamp.ymd_12h")
        );
        assert_eq!(
            leaf(&[
                "Sat Apr 11 00:42:07 +0000 2009",
                "Sat Jun  1 08:15:30 -0500 2024"
            ]),
            Some("datetime.timestamp.ctime_offset")
        );
        assert_eq!(
            leaf(&[
                "Sun Aug 17 13:12:39 EDT 2019",
                "Fri Feb 17 17:12:43 CET 2017",
                "Mon Jan  5 08:15:30 UTC 2024"
            ]),
            Some("datetime.timestamp.ctime_tz")
        );
        // Unambiguous unpadded dmy_hm and mdy_24h recover; ambiguous columns stay None.
        assert_eq!(
            leaf(&["19/5/2020 06:49", "25/12/2020 14:30"]),
            Some("datetime.timestamp.dmy_hm")
        );
        assert_eq!(
            leaf(&["5/19/2017 7:43:00", "12/31/2019 23:59:59"]),
            Some("datetime.timestamp.mdy_24h")
        );
        // Undecidable regional slash/dash timestamps (every field <= 12) stay None
        // so locale is never guessed.
        assert_eq!(det(&["05/06/2020 06:49", "01/02/2020 14:30"]), None);
        assert_eq!(det(&["05/06/2020 06:49:00", "01/02/2020 14:30:00"]), None);
        assert_eq!(det(&["05-06-2020 16:00", "01-02-2020 14:30"]), None);
        assert_eq!(det(&["05/06/2020 04:30 PM", "01/02/2020 09:15 AM"]), None);
        assert_eq!(
            det(&["05/06/2020 04:30:40 PM", "01/02/2020 09:15:00 AM"]),
            None
        );
    }
}
