use super::*;

/// True if the header carries a coordinate token, i.e. it corroborates a
/// latitude/longitude prediction. Generous by design — protecting the recall of
/// genuine coordinate columns matters more than catching every false positive,
/// so any plausible coordinate token keeps the prediction. Token-aware (splits
/// on non-alphanumerics) so `lat_dd`/`y_lat` corroborate but `latency`/`translate`
/// do not.
pub(crate) fn header_corroborates_coordinate(header: &str) -> bool {
    let h = header.to_lowercase();
    if header_hint(&h).is_some_and(|t| t.starts_with("geography.coordinate")) {
        return true;
    }
    if h.contains("latitude")
        || h.contains("longitude")
        || h.contains("coord")
        || h.contains("wgs84")
        || h.contains("northing")
        || h.contains("easting")
    {
        return true;
    }
    h.split(|c: char| !c.is_alphanumeric()).any(|tok| {
        matches!(
            tok,
            "lat" | "lon" | "lng" | "long" | "lats" | "lons" | "latdd" | "londd" | "gps"
        )
    })
}
/// True if the header names a longitude and no latitude (`gis_longitude`,
/// `GTFS Longitude`, `location.lon`, `street_view_long`). Decides a column the values
/// cannot: longitudes within ±90 are also valid latitudes. Token-aware for the short
/// forms, so `colon` and `belong` do not count, and a header naming both (`lat_long`)
/// does not decide.
///
/// `long` is also an ordinary word, so it counts only where an abbreviation would
/// stand, at the end of the header or before a coordinate qualifier (`long_dd`,
/// `long_wgs84`, `pickup_long_1`), and not beside a word for a measurement or an
/// amount (`price_long`). Those words are matched whole: the hint table matches parts
/// of words, and finds a fee in `coffee_shop_long`.
pub(crate) fn header_names_longitude(header: &str) -> bool {
    let h = header.to_lowercase();
    if h.contains("latitude") {
        return false;
    }
    let tokens: Vec<&str> = h
        .split(|c: char| !c.is_alphanumeric())
        .filter(|t| !t.is_empty())
        .collect();
    if tokens
        .iter()
        .any(|t| matches!(*t, "lat" | "lats" | "latdd"))
    {
        return false;
    }
    if h.contains("longitude")
        || tokens
            .iter()
            .any(|t| matches!(*t, "lon" | "lng" | "lons" | "londd"))
    {
        return true;
    }
    const QUALIFIERS: &[&str] = &["dd", "deg", "degrees", "decimal", "coord", "wgs84"];
    const QUANTITIES: &[&str] = &[
        "amount",
        "cost",
        "count",
        "depth",
        "fee",
        "height",
        "length",
        "percent",
        "pct",
        "pressure",
        "price",
        "rate",
        "ratio",
        "return",
        "score",
        "size",
        "temp",
        "temperature",
        "total",
        "value",
        "weight",
        "width",
    ];
    let abbreviates = tokens.iter().enumerate().any(|(i, t)| {
        *t == "long"
            && tokens.get(i + 1).is_none_or(|next| {
                QUALIFIERS.contains(next)
                    || (next.len() == 1 && next.bytes().all(|b| b.is_ascii_digit()))
            })
    });
    abbreviates && !tokens.iter().any(|t| QUANTITIES.contains(t))
}

/// Closed-vocabulary state/province codes for the three `state_code` locales the
/// taxonomy defines (EN_US, EN_CA, EN_AU; `geography.location.state_code`
/// `validation_by_locale`). A copy, because the library cannot read `labels/`
/// when built from the crates.io package; the test
/// `state_codes_match_the_taxonomy` keeps it equal to the union of the three
/// locale enums. US 50 + DC, territories, freely associated states and military
/// codes (USPS Publication 28 Appendix B), Canadian provinces/territories,
/// Australian states/territories (2-3 letters).
pub(crate) const STATE_CODES: &[&str] = &[
    // US 50 + DC
    "AL", "AK", "AZ", "AR", "CA", "CO", "CT", "DE", "FL", "GA", "HI", "ID", "IL", "IN", "IA", "KS",
    "KY", "LA", "ME", "MD", "MA", "MI", "MN", "MS", "MO", "MT", "NE", "NV", "NH", "NJ", "NM", "NY",
    "NC", "ND", "OH", "OK", "OR", "PA", "RI", "SC", "SD", "TN", "TX", "UT", "VT", "VA", "WA", "WV",
    "WI", "WY", "DC", // US territories, freely associated states, military codes
    "AS", "GU", "MP", "PR", "VI", "FM", "MH", "PW", "AA", "AE", "AP",
    // Canadian provinces/territories
    "AB", "BC", "MB", "NB", "NL", "NS", "ON", "PE", "QC", "SK", "NT", "NU", "YT",
    // Australian states/territories
    "NSW", "VIC", "QLD", "WA", "SA", "TAS", "ACT",
];
/// True if the header corroborates a state/province subdivision (the disambiguator
/// the `state_code` promotion REQUIRES, because 2-letter codes overlap ISO country
/// codes — `CA` is California AND Canada, `GA` is Georgia-state AND Georgia-country).
/// Token-aware so `state`/`province` match but false friends do not (`statement`,
/// `status`, `estate` tokenize away from `state`).
pub(crate) fn header_corroborates_state(header: &str) -> bool {
    header
        .to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .any(|tok| matches!(tok, "state" | "states" | "province" | "provinces" | "prov"))
}

/// True if the header names a timezone column — the corroboration guard for the
/// timezone_abbreviation recovery (spec 2026-06-25-timezone-abbreviation-type).
/// The abbreviations EST/CST/PST overlap non-tz uses (estimate/cost), so the
/// recovery requires a tz-ish header. Token-aware: `tz` / `timezone` / `tzname`
/// match, but `tz` as a substring of an unrelated word does not. The unbroken
/// `timezone` form also matches `exchangeTimezoneShortName`.
pub(crate) fn header_corroborates_timezone(header: &str) -> bool {
    let h = header.to_lowercase();
    if h.contains("timezone") || h.contains("time zone") {
        return true;
    }
    h.split(|c: char| !c.is_alphanumeric())
        .any(|tok| matches!(tok, "tz" | "tzname" | "tzabbr" | "zone"))
}

/// True if the header names an ISBN column (`isbn`, `Primary ISBN10`, `ISBNs`).
/// Substring match: ISBN is a distinctive token unlikely to false-friend.
pub(crate) fn header_corroborates_isbn(header: &str) -> bool {
    header.to_lowercase().contains("isbn")
}

/// True if the header names a NAICS column (`naics_code`, `NAICS`, `naics2022`).
/// Token-aware on the distinctive `naics` stem; deliberately excludes `sic`
/// (a different classification system whose 4-digit codes collide with NAICS
/// industry groups) and bare `industry` (usually a name column).
pub(crate) fn header_corroborates_naics(header: &str) -> bool {
    header
        .to_lowercase()
        .split(|c: char| !c.is_alphabetic())
        .any(|tok| tok == "naics")
}

/// True if the header names a TITLE column — a classification/category label
/// or a work's name (`title`, `naics.title`, `title_description`, `Title`) —
/// as opposed to an untokenized "titled"/"subtitle" false friend. Token-aware
/// on the exact `title` stem, which also matches the dataset-descriptor
/// namespaced form (`naics.title` tokenizes to `naics` + `title` on the `.`
/// delimiter). Every gold row whose header carries this token
/// (`eval/gold/gold_corpus.tsv`: gittables `Title`, `seattle_checkouts.title`,
/// `nyc_payroll.title_description`, `naics_codes.title`,
/// `compound_codelist.title`) is curated `representation.text.plain_text` —
/// none is `entity_name` — so the token is the corroboration for
/// `entity_name_title_header_demotion`.
pub(crate) fn header_corroborates_title(header: &str) -> bool {
    header
        .to_lowercase()
        .split(|c: char| !c.is_alphabetic())
        .any(|tok| tok == "title")
}

/// True if the header names an IMEI column (`imei`, `IMEI_number`, `device_imei`).
/// Token-exact on the distinctive `imei` stem. A 15-digit American Express card
/// column (`card_number`/`amex`/`cc`) is exactly-15-digit AND Luhn-valid BY
/// CONSTRUCTION, so it clears the value gate; the `imei` token — which a payment
/// header never yields — is the sole discriminator that keeps `imei_checksum_recovery`
/// off live payment data.
pub(crate) fn header_corroborates_imei(header: &str) -> bool {
    header
        .to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .any(|tok| tok == "imei")
}

/// True if the header names a CPT / procedure-code column (`cpt`, `cpt_code`,
/// `procedure_code`). SINGLE-TIER distinctive tokens only — CPT has no check
/// digit or membership set and its `^\d{5}$` shape is value-identical with a US
/// ZIP code, so a generic `code` token (which `header_corroborates_numeric_code`
/// admits) would falsely promote a ZIP column. Restricting to `cpt`/`procedure`
/// is what makes the recovery precise.
pub(crate) fn header_corroborates_cpt(header: &str) -> bool {
    header
        .to_lowercase()
        .split(|c: char| !c.is_alphabetic())
        .any(|tok| matches!(tok, "cpt" | "procedure" | "procedures"))
}

/// True if the header names an HS / customs-tariff-code column (`hs_code`, `hts`,
/// `tariff`, `harmonized_code`, `commodity_code`). Token-aware on distinctive
/// customs stems; HS codes carry NO check digit and the bare form is value-identical
/// to a plain integer/year, so the header token is the sole discriminator (the value
/// gate `is_hs_code_format` + a median-length floor protects the short `hs`/`hts`
/// tokens from GPA-style decimals and 4-digit year columns).
pub(crate) fn header_corroborates_hs_code(header: &str) -> bool {
    header
        .to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .any(|tok| {
            matches!(
                tok,
                "hs" | "hscode"
                    | "hscodes"
                    | "hts"
                    | "htsus"
                    | "htscode"
                    | "harmonized"
                    | "harmonised"
                    | "tariff"
                    | "tariffs"
                    | "customs"
                    | "commodity"
            )
        })
}

/// True if the header names a top-level-domain column (`tld`, `TLD`, `IDN_TLD`).
/// Token-exact on the `tld` stem. The header gate is load-bearing for
/// `tld_geography_recovery`: a pure-ccTLD column (`uk`,`de`,`fr`) is >=90% TLD-set
/// members yet is semantically a country-code column, so membership alone would
/// over-promote — the `tld` header is what marks the column as domains, not countries.
pub(crate) fn header_corroborates_tld(header: &str) -> bool {
    header
        .to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .any(|tok| tok == "tld" || tok == "tlds")
}

/// Split a header into lowercase word tokens, breaking on non-alphanumerics AND
/// camelCase boundaries (a lowercase letter or digit immediately followed by an
/// uppercase letter). A glued header like `psychopyVersion` / `AffectsVersions`
/// thus yields a `version` / `versions` token, while an all-lowercase word such
/// as `conversion` stays a single token (no boundary) and never matches. This is
/// the tokeniser `header_corroborates_version` needs: the version headers in the
/// corpus are overwhelmingly glued camelCase (`psychopyVersion` ×59,
/// `platformBuildVersionName`), which a plain non-alphanumeric split misses.
fn header_word_tokens(header: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut cur = String::new();
    let mut prev: Option<char> = None;
    for c in header.chars() {
        if !c.is_alphanumeric() {
            if !cur.is_empty() {
                tokens.push(std::mem::take(&mut cur));
            }
            prev = None;
            continue;
        }
        // camelCase boundary: a lowercase/digit run followed by an uppercase letter.
        if let Some(p) = prev {
            if c.is_uppercase() && (p.is_lowercase() || p.is_ascii_digit()) && !cur.is_empty() {
                tokens.push(std::mem::take(&mut cur));
            }
        }
        cur.extend(c.to_lowercase());
        prev = Some(c);
    }
    if !cur.is_empty() {
        tokens.push(cur);
    }
    tokens
}

/// True if the header names a software-version column (`version`, `ver`, `build`,
/// `firmware`, `release`, `rev`/`revision`, `semver`) AND carries no date/time
/// token. Tokenises camelCase-aware (`header_word_tokens`) so a glued
/// `psychopyVersion` / `AffectsVersions` is caught while `conversion` is not. The
/// header gate is LOAD-BEARING for `version_string_recovery`: a bare `1.2.3` is
/// value-ambiguous with a `DD.MM.YY` date and a `YYYY.MM.PATCH` calver, so the
/// value shape alone over-promotes (measured: the header gate cuts the version-shaped
/// reservoir 570 → 372, removing 20 date columns). Date tokens VETO because
/// `release_date`/`buildDate` name a date column, not a version.
pub(crate) fn header_corroborates_version(header: &str) -> bool {
    let mut ver_tok = false;
    let mut date_tok = false;
    for tok in header_word_tokens(header) {
        if matches!(
            tok.as_str(),
            "version"
                | "versions"
                | "ver"
                | "build"
                | "firmware"
                | "release"
                | "rev"
                | "revision"
                | "semver"
        ) {
            ver_tok = true;
        }
        if matches!(
            tok.as_str(),
            "date"
                | "time"
                | "year"
                | "month"
                | "day"
                | "timestamp"
                | "datetime"
                | "dob"
                | "birth"
                | "created"
                | "updated"
                | "modified"
        ) {
            date_tok = true;
        }
    }
    ver_tok && !date_tok
}

/// True if the header names a stock-ticker column (`ticker`, `symbol`,
/// `ticker_symbol`, `stock_symbol`). Token-exact on the distinctive `ticker` /
/// `symbol` stems. The header gate is load-bearing for `ticker_membership_recovery`:
/// 15 of the 50 US state codes (`MA`, `TX`, …) are ALSO real tickers, so US-ticker
/// membership alone cannot separate a ticker column from a state column — a
/// `state`-headed column fails this gate, a `ticker`/`symbol`-headed one passes.
pub(crate) fn header_corroborates_ticker(header: &str) -> bool {
    header
        .to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .any(|tok| matches!(tok, "ticker" | "tickers" | "symbol" | "symbols"))
}

/// True if the header names a numeric CODE column (`naics_code`, `Industry Code`,
/// `cik`, `fips`) — the disambiguator for the value-identical numeric_code /
/// integer_number boundary that feature rule F5 collapses (a no-leading-zero
/// code system like NAICS can never survive F5 on values alone; the header is
/// the only signal that digits identify rather than quantify — 0094 pattern).
/// Token-aware; postal tokens veto the match because `zip_code`/`postal code`
/// tokenise to a bare `code` yet belong to the postal family, not numeric_code.
pub(crate) fn header_corroborates_numeric_code(header: &str) -> bool {
    let lower = header.to_lowercase();
    let mut code_tok = false;
    let mut postal_tok = false;
    for tok in lower.split(|c: char| !c.is_alphanumeric()) {
        match tok {
            "code" | "codes" | "naics" | "sic" | "cik" | "fips" => code_tok = true,
            "zip" | "postal" | "postcode" | "zipcode" | "pin" | "pincode" | "plz" | "cep" => {
                postal_tok = true
            }
            _ => {}
        }
    }
    code_tok && !postal_tok
}

/// True if the header names a numeric IDENTIFIER column (`id`, `PLAYER_ID`,
/// `student_id`, `identifier`) — the id-side gate for `numeric_code_header_recovery`.
/// Kept SEPARATE from [`header_corroborates_numeric_code`] on purpose: that function
/// ALSO gates `naics_industry_recovery`, and folding `id` into it wrongly promoted
/// `member_id`/`business_id` columns whose CONSTANT values coincidentally matched a
/// NAICS code (measured 2026-07-13). Token-aware; postal tokens veto (a `zip_id` is
/// postal, not an id). `*_id` integer columns are the single most common mistake on
/// a random production column (representative band); the recovery splits them by
/// `values_form_increment` — a running surrogate key → `increment`, an opaque id →
/// `numeric_code` (author-ratified numeric-id reconciliation, gold + repr 2026-07-13).
pub(crate) fn header_names_numeric_identifier(header: &str) -> bool {
    let lower = header.to_lowercase();
    let mut id_tok = false;
    let mut postal_tok = false;
    for tok in lower.split(|c: char| !c.is_alphanumeric()) {
        match tok {
            "id" | "ids" | "identifier" => id_tok = true,
            "zip" | "postal" | "postcode" | "zipcode" | "pin" | "pincode" | "plz" | "cep" => {
                postal_tok = true
            }
            _ => {}
        }
    }
    id_tok && !postal_tok
}

/// True if the header names a legal-form code column (`legal_form`, `LegalForm`,
/// `elf`, `elf_code`) — the gate for `legal_form_postal_demote`. GLEIF's
/// `legal_form` carries ISO 20275 Entity Legal Form codes; a 4-digit-sentinel-heavy
/// one trips the numeric-postal detector, so the header is what identifies the false
/// postal claim. Token-aware with a length cap: matches the standard `legal_form`
/// header but NOT a prose header that merely mentions "legal forms" (those are
/// `plain_text`, never postal, and the cap keeps them out). `elf` must be a
/// standalone token so `self`/`shelf` do not match.
pub(crate) fn header_names_legal_form(header: &str) -> bool {
    let lower = header.to_lowercase();
    let toks: Vec<&str> = lower
        .split(|c: char| !c.is_alphanumeric())
        .filter(|t| !t.is_empty())
        .collect();
    if toks.iter().any(|t| *t == "elf" || *t == "legalform") {
        return true;
    }
    toks.len() <= 4 && toks.contains(&"legal") && toks.contains(&"form")
}

/// True if the header names an administrative division ABOVE city level — the
/// disambiguator that separates the value-identical `region`/`city` siblings.
/// Token-aware so `region`/`county`/`district`/`borough`/`province` match but
/// false friends do not (`regional`-only words still match on the `region`
/// stem only when it is a standalone token). Deliberately excludes `city`/`town`
/// and ambiguous tokens like `name`, which carry no region signal.
pub(crate) fn header_corroborates_region(header: &str) -> bool {
    header
        .to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .any(|tok| {
            matches!(
                tok,
                "region"
                    | "regions"
                    | "county"
                    | "counties"
                    | "district"
                    | "districts"
                    | "borough"
                    | "boroughs"
                    | "province"
                    | "provinces"
                    | "prefecture"
                    | "oblast"
                    | "canton"
                    | "governorate"
                    | "department"
                    | "division"
            )
        })
}
/// True if the sampled values are predominantly closed-vocabulary state/province
/// codes — the value discriminator for the `state_code` promotion. Requires a
/// majority (>= 80%) of non-empty values to be members of [`STATE_CODES`]
/// (uppercased). A full state-name column (`California`) fails (not 2-3 letter
/// codes); a country-code column fails (most ISO codes are not state codes), so
/// enum membership plus the header guard cleanly separates state_code from its
/// value-identical neighbours (state, region, country_code).
pub(crate) fn values_look_like_state_codes(sample: &[String]) -> bool {
    values_mostly_match(sample, |up| STATE_CODES.contains(&up))
}
/// True if at least 3 of the first 16 non-empty values are present and at least
/// 80% of them, uppercased, satisfy `is_code`.
pub(crate) fn values_mostly_match(sample: &[String], is_code: impl Fn(&str) -> bool) -> bool {
    let (mut hit, mut total) = (0usize, 0usize);
    for v in sample.iter().take(16) {
        let t = v.trim();
        if t.is_empty() {
            continue;
        }
        total += 1;
        let up = t.to_ascii_uppercase();
        if is_code(&up) {
            hit += 1;
        }
    }
    total >= 3 && hit * 100 >= total * 80
}
/// True if the sampled values are predominantly BARE numbers — a plain integer or
/// decimal literal (`^-?\d+(\.\d+)?$`) with NO currency symbol, code, grouping, or
/// other money formatting. The value discriminator for the currency-amount veto:
/// on gold a genuine `currency.amount` carries a currency signal (`£45.17`,
/// `EUR 4 459 807`), whereas accounting line items (`netIncome` 795000000,
/// `interestExpense` -68000000) are bare numbers the gold labels `integer_number` /
/// `decimal_number` regardless of their money-ish HEADER — so the header cannot
/// disambiguate (both sides carry money headers) but the value formatting can.
/// Returns (column-is-bare → demote, any-value-decimal → demote to decimal not integer).
pub(crate) fn values_look_like_bare_numbers(sample: &[String]) -> (bool, bool) {
    let (mut bare, mut total, mut any_decimal) = (0usize, 0usize, false);
    for v in sample.iter().take(16) {
        let t = v.trim();
        if t.is_empty() {
            continue;
        }
        total += 1;
        let body = t.strip_prefix('-').unwrap_or(t);
        let mut dots = 0usize;
        let is_bare = !body.is_empty()
            && body.chars().all(|c| {
                if c == '.' {
                    dots += 1;
                    true
                } else {
                    c.is_ascii_digit()
                }
            })
            && dots <= 1;
        if is_bare {
            bare += 1;
            if dots == 1 {
                any_decimal = true;
            }
        }
    }
    (total >= 3 && bare * 100 >= total * 80, any_decimal)
}
/// True when the sample is CLEARLY non-url — the shape guard for the url
/// header-hint corroboration (spec 2026-06-25-sharpen-stage-audit). Gold counts
/// three forms as url: scheme (`http://…`), protocol-relative (`//cdn…`), and
/// root-relative paths (`/partner/x.asp?id=…`). The url *validator* rejects the
/// last two, so a shape test — not the validator — decides whether a `link`/`url`
/// header may promote a column. A value is url-shaped if it contains `://` or
/// starts with `/`. Requires POSITIVE evidence to fire: at least 3 non-empty
/// values and a clear majority that are NOT url-shaped. Too few values is
/// inconclusive (the offline compose sample can be a single truncated value), so
/// it returns false and the hint is left to stand — only a genuine column of bare
/// ids / prose / flags (`msg32812262`, "Yes") trips it.
pub(crate) fn values_are_clearly_non_url(sample: &[String]) -> bool {
    let (mut urlish, mut total) = (0usize, 0usize);
    for v in sample.iter().take(16) {
        let t = v.trim();
        if t.is_empty() {
            continue;
        }
        total += 1;
        if t.contains("://") || t.starts_with('/') {
            urlish += 1;
        }
    }
    total >= 3 && urlish * 2 < total
}
/// True if the sampled values are predominantly numeric — the value-validation
/// guard for the coordinate veto, so it only fires on genuine numeric columns.
pub(crate) fn values_look_like_generic_decimals(sample: &[String]) -> bool {
    let (mut numeric, mut total) = (0usize, 0usize);
    for v in sample.iter().take(8) {
        let t = v.trim();
        if t.is_empty() {
            continue;
        }
        total += 1;
        if t.parse::<f64>().is_ok() {
            numeric += 1;
        }
    }
    total > 0 && numeric * 100 >= total * 80
}
/// True if the header carries a postal token, i.e. it corroborates a
/// postal_code prediction. Generous by design (recall of genuine postal
/// columns beats catching every false positive). Token-aware for the short
/// terms so `zip_code`/`business_zip` corroborate but `zipper`/`unzip` do not;
/// locale terms included (PLZ, CEP, pincode).
pub(crate) fn header_corroborates_postal(header: &str) -> bool {
    // NB: deliberately NOT delegating to header_hint() — its substring matcher
    // treats any "zip" substring as postal (zipper, gzip), which is exactly the
    // looseness a corroboration check must not inherit.
    let h = header.to_lowercase();
    if h.contains("postal") || h.contains("postcode") || h.contains("pincode") {
        return true;
    }
    let mut has_post = false;
    let mut has_code = false;
    for tok in h.split(|c: char| !c.is_alphanumeric()) {
        match tok {
            "zip" | "zipcode" | "zip4" | "plz" | "cep" => return true,
            "post" => has_post = true,
            "code" => has_code = true,
            _ => {}
        }
    }
    has_post && has_code
}
/// True if the sampled values are predominantly bare integers WITHOUT leading
/// zeros — the value-validation guard for the postal veto. A leading zero
/// (`01219`) is positive postal evidence, so any such value blocks the veto.
pub(crate) fn values_look_like_generic_integers(sample: &[String]) -> bool {
    let (mut bare_int, mut total) = (0usize, 0usize);
    for v in sample.iter().take(8) {
        let t = v.trim();
        if t.is_empty() {
            continue;
        }
        total += 1;
        let digits = t.strip_prefix('-').unwrap_or(t);
        if !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()) {
            if digits.len() > 1 && digits.starts_with('0') {
                return false; // leading zero — looks like a real code/zip
            }
            bare_int += 1;
        }
    }
    total > 0 && bare_int * 100 >= total * 80
}
/// Map a column header name to a hinted type label.
///
/// Uses case-insensitive substring/keyword matching. Returns the most likely
/// type label for the column based on its name, or None if no match.
pub(crate) fn header_hint(header: &str) -> Option<&'static str> {
    let h = header.to_lowercase();
    // Remove common prefixes/suffixes and separators for matching
    let h = h.replace(['_', '-'], " ");
    let h = h.trim();

    // RHH instrumentation hooks — see crate::rhh and
    // spec 2026-04-24-remove-header-hints ac-02. When the
    // `rhh-instrumentation` feature is off, all `disable_*` are constant
    // `false` and the optimiser eliminates the conjunctions; zero overhead.
    let disable_table = rhh::is_disabled("header_hint_table");
    let disable_identity = rhh::is_disabled("substring_matcher_identity");
    let disable_technology = rhh::is_disabled("substring_matcher_technology");
    let disable_geography = rhh::is_disabled("substring_matcher_geography");
    let disable_datetime = rhh::is_disabled("substring_matcher_datetime");
    let disable_finance = rhh::is_disabled("substring_matcher_finance");
    let disable_representation = rhh::is_disabled("substring_matcher_representation");

    // Exact or near-exact matches first (most specific)
    if !disable_table {
        match h {
            "email" | "e mail" | "email address" | "emailaddress" => {
                return Some("identity.person.email");
            }
            "url" | "uri" | "link" | "href" | "website" | "homepage" => {
                return Some("technology.internet.url");
            }
            "ip" | "ip address" | "ipaddress" | "ip addr" | "source ip" | "destination ip"
            | "src ip" | "dst ip" | "server ip" | "client ip" | "remote ip" | "local ip" => {
                return Some("technology.internet.ip_v4");
            }
            "uuid" | "guid" => {
                return Some("representation.identifier.uuid");
            }
            "gender" | "sex" => {
                return Some("identity.person.gender");
            }
            // "age" is not a taxonomy type; redirect to integer_number
            "age" | "patient age" | "customer age" | "user age" => {
                return Some("representation.numeric.integer_number");
            }
            // Epoch / Unix timestamps — 10-digit integers confused with NPI
            "epoch" | "unix epoch" | "unix timestamp" | "epoch time" | "unix time"
            | "epoch seconds" | "unix seconds" | "epoch s" | "posix time"
            | "unix epoch seconds" => {
                return Some("datetime.epoch.unix_seconds");
            }
            "epoch ms" | "unix ms" | "epoch milliseconds" | "unix milliseconds" => {
                return Some("datetime.epoch.unix_milliseconds");
            }
            // Altitude / elevation — numeric measurements confused with numeric_code
            "altitude" | "elevation" | "alt" | "elev" => {
                return Some("representation.numeric.integer_number");
            }
            // Duration in numeric units
            // Note: bare "duration" excluded — could be ISO 8601 (PT1H30M).
            // Only specific numeric-unit variants match.
            "duration minutes" | "duration min" | "duration seconds" | "duration sec"
            | "duration hours" | "duration hrs" | "duration ms" | "elapsed" | "elapsed time" => {
                return Some("representation.numeric.integer_number");
            }
            // Attendance / headcount — large integers
            "attendance" | "headcount" | "participants" | "crowd size" | "capacity" => {
                return Some("representation.numeric.integer_number");
            }
            // Heart rate / vital signs — numeric measurements
            "heart rate" | "heartrate" | "hr" | "bpm" | "pulse" => {
                return Some("representation.numeric.integer_number");
            }
            // Pages — book/document page counts
            "pages" | "page count" | "num pages" | "total pages" => {
                return Some("representation.numeric.integer_number");
            }
            // Language — programming or natural language names
            "language" | "lang" | "programming language" | "spoken language" => {
                return Some("representation.text.word");
            }
            // Sport / athletic discipline
            "sport" | "discipline" | "event type" | "game type" => {
                return Some("representation.text.word");
            }
            // Species / taxonomy
            "species" | "genus" | "taxon" | "breed" | "variety" => {
                return Some("representation.text.word");
            }
            // Exchange — financial exchange names
            "exchange" | "stock exchange" | "market" | "bourse" => {
                return Some("representation.text.word");
            }
            "latitude" | "lat" => {
                return Some("geography.coordinate.latitude");
            }
            "longitude" | "lng" | "lon" | "long" => {
                return Some("geography.coordinate.longitude");
            }
            "country" | "country name" => {
                return Some("geography.location.country");
            }
            "country code" | "alpha 2" | "alpha 3" | "iso country" | "iso alpha 2"
            | "iso alpha 3" | "country iso" => {
                return Some("geography.location.country_code");
            }
            "city" | "city name" => {
                return Some("geography.location.city");
            }
            "state" | "province" => {
                // geography.location.state is a RETIRED alias — the taxonomy merged
                // state into geography.location.region (title "Region / State",
                // aliases: [state, province, subdivision]); the 244-dim model never
                // emits it (model2vec_prep maps state/province/region → region). Hint
                // to the live successor so the override can corroborate, not relocate.
                return Some("geography.location.region");
            }
            // "region" removed — model predicts region correctly; exact-matching it
            // to state was wrong for datasets where subcountry values are regions
            // (v15, Option C keyword audit).
            "currency" | "currency code" => {
                return Some("finance.currency.currency_code");
            }
            // "id" | "identifier" intentionally unhinted — ID columns are genuinely
            // ambiguous (numeric, UUID, alphanumeric). Let the model decide from values.
            // Count / frequency columns — small integers representing quantities
            "sibsp" | "parch" | "siblings" | "parents" | "children" | "dependents" | "qty"
            | "quantity" => {
                return Some("representation.numeric.integer_number");
            }
            // (retired, spec 2026-06-25-sharpen-stage-audit) Class / rank / tier
            // → ordinal was a value-blind keyword assertion: gold A/B on the
            // attention model showed it is pure damage (Grade, Region Rank,
            // GlobalRank, TldRank, usageclass all mis-promoted to ordinal over a
            // now-correct numeric Sense). ordinal is a bounded ordered set; a
            // rank/grade header on continuous or large-spread numbers is not
            // ordinal. Removed both this exact arm and the substring arm below.
            // Survival / binary outcome columns
            "survived" | "alive" | "deceased" | "dead" | "active" | "enabled" | "disabled"
            | "deleted" | "verified" | "approved" | "flagged" => {
                return Some("representation.boolean.binary");
            }
            // UTC / timezone offset columns
            "utc offset" | "gmt offset" | "timezone offset" | "tz offset" | "utcoffset"
            | "gmtoffset" => {
                return Some("datetime.offset.utc");
            }
            // IANA timezone columns
            "timezone" | "tz" | "time zone" | "iana timezone" | "iana tz" | "olson timezone" => {
                return Some("datetime.offset.iana");
            }
            // Publisher / publishing
            // Company / venue / station — entity names confused with city
            "publisher" | "publishing house" | "published by" | "company" | "employer"
            | "organization" | "organisation" | "venue" | "stadium" | "arena" | "theater"
            | "theatre" | "station" | "station name" | "facility" | "building" | "hotel"
            | "restaurant" | "hospital" | "school" | "university" | "manufacturer" => {
                return Some("representation.text.entity_name");
            }
            // Financial code columns
            "swift" | "swift code" | "bic" | "bic code" | "swiftcode" | "biccode" => {
                return Some("finance.banking.swift_bic");
            }
            "issn" => {
                return Some("identity.commerce.issn");
            }
            // ICAO airport code — unambiguous (stopgap per decision 0042)
            "icao" | "icao code" => {
                return Some("geography.transportation.icao_code");
            }
            // Author — unambiguous person name (stopgap per decision 0042)
            "author" | "authors" | "author name" => {
                return Some("identity.person.full_name");
            }
            // Medical identifiers
            "npi" | "npi number" => {
                return Some("identity.medical.npi");
            }
            "ean" | "barcode" | "gtin" => {
                return Some("identity.commerce.ean");
            }
            "upc" => {
                return Some("identity.commerce.upc");
            }
            // "os" / "operating system" / "platform" — unhinted: the taxonomy has no
            // operating-system type (retired under the Precision Principle).
            // Occupation / job title — collapsed to categorical
            "occupation" | "job title" | "jobtitle" | "job" | "profession" | "role"
            | "position" => {
                return Some("representation.text.word");
            }
            // Subcountry / subregion — removed (v15, Option C keyword audit).
            // Model predicts region correctly for subcountry columns; these exact
            // matches forced state, which was wrong for world_cities/subcountry.
            // Let the model decide from values.
            // Embarked / boarding columns — categorical
            "embarked" | "boarded" | "departed" | "terminal" | "gate" => {
                return Some("representation.text.word");
            }
            // Ticket / cabin — alphanumeric identifiers
            "ticket" | "ticket number" | "ticketno" => {
                return Some("representation.identifier.alphanumeric_id");
            }
            "cabin" | "room" | "compartment" | "berth" | "seat" => {
                return Some("representation.identifier.alphanumeric_id");
            }
            // Fare / fee columns (→ finance.currency.amount)
            "fare" | "fee" | "toll" | "charge" => {
                return Some("finance.currency.amount");
            }
            // Amount-variant exact matches (decision 0065).
            // These MUST precede the generic `h.contains("amount")` substring
            // matcher below — otherwise every variant header like `amount_comma`
            // collapses to the plain `finance.currency.amount` label. See spec
            // spec 2026-04-24-amount-variant-generators ac-01..04 for the
            // diagnostic arc. Header normalisation replaces `_`/`-` with space.
            "amount accounting" | "amount acc" => {
                return Some("finance.currency.amount_accounting");
            }
            "amount apostrophe" => {
                return Some("finance.currency.amount_apostrophe");
            }
            "amount code prefix" | "amount code" | "amount with code" => {
                return Some("finance.currency.amount_code_prefix");
            }
            "amount comma" => {
                return Some("finance.currency.amount_comma");
            }
            "amount comma suffix" => {
                return Some("finance.currency.amount_comma_suffix");
            }
            "amount crypto" | "crypto amount" => {
                return Some("finance.currency.amount_crypto");
            }
            "amount lakh" | "lakh amount" | "amount indian" => {
                return Some("finance.currency.amount_lakh");
            }
            "amount multisym" | "amount multi sym" | "amount multiple symbols" => {
                return Some("finance.currency.amount_multisym");
            }
            "amount neg trailing" | "amount negative trailing" => {
                return Some("finance.currency.amount_neg_trailing");
            }
            "amount nodecimal" | "amount no decimal" => {
                return Some("finance.currency.amount_nodecimal");
            }
            "amount space" => {
                return Some("finance.currency.amount_space");
            }
            _ => {}
        }
    }

    // Keyword/substring matching (less specific)
    // Guard: "email_display" headers should NOT match — the model correctly
    // identifies email_display from value patterns (v15, Option C keyword audit).
    if !disable_identity && (h.contains("email") || h.contains("e mail")) && !h.contains("display")
    {
        return Some("identity.person.email");
    }
    // Guard: "phone_e164" headers should NOT match — the model correctly
    // identifies E.164 from value patterns (v15, Option C keyword audit).
    if !disable_identity
        && (h.contains("phone") || h.contains("tel") || h.contains("mobile") || h.contains("fax"))
        && !h.contains("e164")
    {
        return Some("identity.person.phone_number");
    }
    // IPv6 — check before the generic ip_v4 catch-all so "ip_v6", "server_ipv6",
    // "ipv6_address" all route correctly. Exact "ip" / "ip address" etc. handled
    // above in the exact-match arm (→ ip_v4).
    if !disable_technology && (h.contains("v6") || h.contains("ipv6")) {
        return Some("technology.internet.ip_v6");
    }
    // IP address — match " ip" suffix, "ip " prefix, or " ip " infix
    // (underscores already replaced with spaces, exact "ip" handled above)
    // Guard: "ip_v4_with_port" headers should NOT match — the model correctly
    // identifies ip_v4_with_port from value patterns (v15, Option C keyword audit).
    if !disable_technology
        && (h.ends_with(" ip") || h.starts_with("ip ") || h.contains(" ip "))
        && !h.contains("port")
    {
        return Some("technology.internet.ip_v4");
    }
    if !disable_geography && (h.contains("zip") || h.contains("postal") || h.contains("postcode")) {
        return Some("geography.address.postal_code");
    }
    if !disable_identity && h.contains("name") && (h.contains("first") || h.contains("given")) {
        return Some("identity.person.first_name");
    }
    if !disable_identity
        && h.contains("name")
        && (h.contains("last") || h.contains("family") || h.contains("sur"))
    {
        return Some("identity.person.last_name");
    }
    if !disable_identity && h.contains("name") && (h.contains("full") || h.contains("complete")) {
        return Some("identity.person.full_name");
    }
    // (retired, spec 2026-06-25-sharpen-stage-audit) The broad `ends_with(" name")`
    // → full_name arm assumed any "* name" header is a person name. Gold A/B on the
    // attention model showed it is net damage: it mis-promotes country_name,
    // template_name, agency_name, gis_nta_name (countries, paths, org/place names)
    // to full_name. The precise first/last/full-name arms above (which require a
    // first/last/full/given/family/sur qualifier) are kept — they are not value-blind.
    if !disable_geography
        && h.contains("address")
        && !h.contains("email")
        && !h.contains("ip")
        && !h.contains("mac")
        && !h.contains("bitcoin")
        && !h.contains("btc")
        && !h.contains("crypto")
        && !h.contains("wallet")
    {
        // "street address", "full address" and bare "address" → full_address
        // (the taxonomy lists street_address as an alias of full_address).
        return Some("geography.address.full_address");
    }
    if !disable_geography && h.contains("street") {
        // "street name" → the street's name; "street suffix" → the St/Ave/Blvd
        // token; bare "street" (and "street address", handled above) → the full
        // address line. Without this split the bare arm swallowed a "street_name"
        // header into the full address.
        if h.contains("suffix") {
            return Some("geography.address.street_suffix");
        }
        if h.contains("name") {
            return Some("geography.address.street_name");
        }
        return Some("geography.address.full_address");
    }
    if !disable_datetime && (h.contains("born") || h.contains("birth") || h.contains("dob")) {
        return Some("datetime.date.iso");
    }
    // Specific timestamp formats — must precede the generic date/timestamp catch-all.
    // Note: underscores are already replaced with spaces by header normalization.
    if !disable_datetime && (h.contains("rfc 2822") || h.contains("rfc2822")) {
        return Some("datetime.timestamp.rfc_2822");
    }
    if !disable_datetime && (h.contains("rfc 3339") || h.contains("rfc3339")) {
        return Some("datetime.timestamp.rfc_3339");
    }
    if !disable_datetime && h.contains("sql") && (h.contains("timestamp") || h.contains("datetime"))
    {
        return Some("datetime.timestamp.sql_standard");
    }
    // Epoch/Unix timestamp substrings — must precede generic date/timestamp catch-all.
    // "timestamp_unix", "unix_timestamp_ms", "epoch_created" etc.
    if !disable_datetime && (h.contains("epoch") || h.contains("unix")) {
        if h.contains("ms") || h.contains("milli") {
            return Some("datetime.epoch.unix_milliseconds");
        }
        return Some("datetime.epoch.unix_seconds");
    }
    if !disable_datetime
        && (h.contains("date") || h.contains("timestamp") || h.contains("datetime"))
        && !h.contains("month")
    {
        // Guard: headers containing "month" (e.g. "abbreviated_month_date",
        // "long_full_month_date") are specific date formats, not generic iso_8601.
        // Let the model decide those from values.
        return Some("datetime.timestamp.iso_8601");
    }
    if !disable_datetime && h.contains("year") {
        return Some("datetime.component.year");
    }
    if !disable_identity && h.contains("weight") {
        return Some("identity.person.weight");
    }
    if !disable_identity && h.contains("height") {
        return Some("identity.person.height");
    }
    if !disable_identity && (h.contains("password") || h.contains("passwd")) {
        return Some("identity.person.password");
    }
    if !disable_technology && (h.contains("url") || h.contains("link") || h.contains("href")) {
        return Some("technology.internet.url");
    }
    if !disable_finance
        && (h.contains("price")
            || h.contains("cost")
            || h.contains("amount")
            || h.contains("salary")
            || h.contains("revenue")
            || h.contains("income")
            || h.contains("wage")
            || h.contains("budget")
            || h.contains("expense"))
    {
        return Some("finance.currency.amount");
    }
    // "count" must not match "country" — use word boundary check
    if !disable_representation
        && ((h.contains("count") && !h.contains("country") && !h.contains("county"))
            || h.contains("quantity")
            || h.contains("num ")
            || h.starts_with("num")
            || h.ends_with(" num"))
    {
        return Some("representation.numeric.integer_number");
    }
    // (retired, spec 2026-06-25-sharpen-stage-audit) substring class/grade/rank/tier
    // → ordinal — the substring twin of the exact ordinal arm removed above. Gold
    // A/B: disabling substring_matcher_representation was +3 on the attention model,
    // driven entirely by these ordinal mis-promotions. The count→integer and
    // ticket/cabin→alphanumeric_id arms in this family are kept (gold-positive).
    if !disable_representation
        && (h.contains("ticket") || h.contains("cabin") || h.contains("seat") || h.contains("room"))
    {
        return Some("representation.identifier.alphanumeric_id");
    }
    if !disable_finance
        && (h.contains("fare") || h.contains("fee") || h.contains("charge") || h.contains("toll"))
    {
        return Some("finance.currency.amount");
    }
    // Scientific / engineering measurement keywords → decimal_number.
    // Numeric measurement columns like "pressure_atm" get misclassified as
    // latitude when values fall in [-90, 90]. Header keywords disambiguate.
    if !disable_representation
        && (h.contains("pressure")
            || h.contains("temperature")
            || h.contains("voltage")
            || h.contains("density")
            || h.contains("velocity")
            || h.contains("acceleration")
            || h.contains("frequency")
            || h.contains("resistance")
            || h.contains("capacitance")
            || h.contains("inductance"))
    {
        return Some("representation.numeric.decimal_number");
    }
    // Latency / elapsed / duration — numeric measurements
    // "response time" removed — model correctly handles both integer and decimal
    // response time columns (v15, Option C keyword audit).
    // "duration" excluded when it looks like ISO 8601 (duration_iso, duration_8601)
    if !disable_representation
        && (h.contains("latency")
            || h.contains("elapsed")
            || (h.contains("duration") && !h.contains("iso") && !h.contains("8601")))
    {
        return Some("representation.numeric.integer_number");
    }
    // Payload / byte size — numeric measurements
    if !disable_representation
        && (h.contains("payload") || h.contains("bytes") || h.contains("size"))
    {
        return Some("representation.numeric.integer_number");
    }

    None
}

#[cfg(test)]
mod state_codes_copy {
    use std::collections::BTreeSet;

    #[test]
    fn state_codes_match_the_taxonomy() {
        let taxonomy = finetype_core::taxonomy::Taxonomy::from_yamls(&[include_str!(
            "../../../../labels/definitions_geography.yaml"
        )])
        .expect("parse geography definitions");
        let by_locale = taxonomy
            .get("geography.location.state_code")
            .and_then(|d| d.validation_by_locale.as_ref())
            .expect("state_code has locale rules");
        let published: BTreeSet<&str> = by_locale
            .values()
            .flat_map(|v| v.enum_values.as_deref().unwrap_or_default())
            .map(String::as_str)
            .collect();
        assert!(!published.is_empty(), "state_code locale enums are empty");
        let copy: BTreeSet<&str> = super::STATE_CODES.iter().copied().collect();
        assert_eq!(copy, published);
    }
}

#[cfg(test)]
mod header_hint_labels {
    use std::collections::BTreeSet;

    /// Every label `header_hint` returns is a string literal in its body, so
    /// reading those literals covers every label it can return.
    fn header_hint_labels() -> BTreeSet<&'static str> {
        let src = include_str!("header_sharpen.rs");
        let start = src
            .find("pub(crate) fn header_hint(")
            .expect("header_hint is defined");
        let body = &src[start..];
        let end = body.find("\n}\n").expect("header_hint ends");
        let body = &body[..end];
        body.match_indices("Some(\"")
            .map(|(i, m)| {
                let rest = &body[i + m.len()..];
                &rest[..rest.find('"').expect("closing quote")]
            })
            .collect()
    }

    #[test]
    fn every_header_hint_label_is_in_the_taxonomy() {
        let taxonomy = finetype_core::taxonomy::Taxonomy::from_yamls(&[
            include_str!("../../../../labels/definitions_container.yaml"),
            include_str!("../../../../labels/definitions_datetime.yaml"),
            include_str!("../../../../labels/definitions_finance.yaml"),
            include_str!("../../../../labels/definitions_geography.yaml"),
            include_str!("../../../../labels/definitions_identity.yaml"),
            include_str!("../../../../labels/definitions_representation.yaml"),
            include_str!("../../../../labels/definitions_technology.yaml"),
        ])
        .expect("parse taxonomy definitions");
        let labels = header_hint_labels();
        assert!(labels.len() > 20, "found only {} labels", labels.len());
        let missing: Vec<&str> = labels
            .into_iter()
            .filter(|l| taxonomy.get(l).is_none())
            .collect();
        assert!(missing.is_empty(), "not taxonomy labels: {missing:?}");
    }

    #[test]
    fn currency_header_hints_the_taxonomy_currency_code() {
        for h in ["currency", "currency_code", "Currency Code"] {
            assert_eq!(
                super::header_hint(h),
                Some("finance.currency.currency_code"),
                "{h}"
            );
        }
    }

    #[test]
    fn operating_system_headers_are_unhinted() {
        for h in ["os", "operating_system", "platform"] {
            assert_eq!(super::header_hint(h), None, "{h}");
        }
    }
}
