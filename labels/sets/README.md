# Membership sets

Closed code lists backing the taxonomy `membership:` directive (sibling to
`checksum:` — see `crates/finetype-core/src/membership.rs`). A type whose
values are drawn from a published, enumerable code list gets a set file here;
the model's `membership_substance_guard` re-checks a column's values against
the real list, because a value of the right *shape* but outside the set is not
that type (Precision Principle — `^[A-Z]{4}$` confirms every 4-letter stock
ticker; the ICAO list does not).

Format: one code per line, sorted, `#` lines and blank lines ignored. Case
folding is per-set and chosen by the `membership.rs` predicate to match the
code's convention: the airport sets fold to UPPERCASE, `tld_codes` to
lowercase, `naics_codes` and `soc_codes` are digits (trim-only). Each file records its source,
licence, snapshot date, and extraction rule in its header.

## Regeneration

- `icao_airport_codes.txt` / `iata_airport_codes.txt` — from OurAirports
  (public domain): download `https://davidmegginson.github.io/ourairports-data/airports.csv`,
  then
  `duckdb -csv -noheader -c "SELECT DISTINCT icao_code FROM read_csv('airports.csv') WHERE icao_code ~ '^[A-Z]{4}$' ORDER BY icao_code"`
  (and the same for `iata_code` with `^[A-Z]{3}$`). Refresh opportunistically;
  the sets churn slowly (~tens of codes/year).
- `naics_codes.txt` — from the US Census Bureau NAICS 2022 2–6 digit code list
  (public domain): distinct codes matching `^[0-9]{2,6}$`, with the three
  sector ranges (31-33, 44-45, 48-49) expanded into individual 2-digit codes,
  sorted.
- `soc_codes.txt` — US 2018 Standard Occupational Classification codes
  (BLS, public domain), all four levels (23 major, 98 minor, 459 broad, 867
  detailed = 1,447) in the hyphenated `NN-NNNN` form. BLS refuses scripted
  downloads, so the list is taken from the O*NET Resource Center's SOC
  structure page, which prints every 2018 SOC code beside its O*NET-SOC
  children: download `https://www.onetcenter.org/taxonomy/2019/structure.html`,
  take the distinct matches of `[0-9]{2}-[0-9]{4}` (the seven-character SOC
  prefix of each O*NET-SOC code), sort. Check the result has 1,447 codes, 867
  of them not ending in 0. The list is revised about once a decade (BLS plans a
  2028 revision).
- `tld_codes.txt` — from IANA (public data): download
  `https://data.iana.org/TLD/tlds-alpha-by-domain.txt`, drop the leading
  `# Version` comment, lower-case, sort. Refresh opportunistically; new gTLD
  delegations land a few times a year.
- `unlocode_codes.txt` - from UNECE Recommendation 16 (CC BY 4.0, © United
  Nations Economic Commission for Europe), using the official release ZIP from
  `https://unlocode.unece.org/publications` (for release `2025-1`:
  `https://opensource.unicc.org/un/unece/uncefact/vocab-locode/-/jobs/artifacts/2025-1/download?job=package-release`).
  Unzip `release/csv/UNLOCODE CodeListPart*.csv`, then run:
  `duckdb -csv -noheader -c "SELECT DISTINCT upper(country)||upper(location) AS code FROM read_csv('release/csv/UNLOCODE CodeListPart*.csv', columns={'change':'VARCHAR','country':'VARCHAR','location':'VARCHAR','name':'VARCHAR','name_wo':'VARCHAR','subdivision':'VARCHAR','fn':'VARCHAR','status':'VARCHAR','date':'VARCHAR','iata':'VARCHAR','coordinates':'VARCHAR','remarks':'VARCHAR'}, header=false, delim=',', quote='\"', escape='\"', strict_mode=true) WHERE country ~ '^[A-Za-z]{2}$' AND location ~ '^[A-Za-z0-9]{3}$' ORDER BY code"`
  (5-char = 2-letter country + 3-char location, the type's own shape; digits
  0 to 9 are admitted because UNECE publishes codes such as `DE9B0`, `DEB90`
  and `IT940`). All statuses are kept deliberately: the guard is demote-only,
  so an inclusive set never demotes a genuine locode column over a
  recently-retired code. ~116k codes; refresh opportunistically (UNECE
  publishes twice a year).
- `country_names.txt` - names of countries and territories, from GeoNames
  (CC BY 4.0), the ISO 3166-1 short names and a short alias list:
  `python3 scripts/fetch_country_names.py`. Like the next set it backs a check in
  the model and not a leaf: `geography.location.country` stands only when the
  values are on it.
- `iso_3166_2_codes.txt` — ISO 3166-2 subdivision codes (`CC-SSS`), from the
  `pycountry` package (bundles the Debian iso-codes data, derived from the ISO
  3166 standard; the code list is factual/public):
  `uv run --with pycountry python -c "import pycountry; print(chr(10).join(sorted(s.code for s in pycountry.subdivisions)))"`.
  ~5046 codes / 200 countries; refresh opportunistically. Unlike the others this
  set backs a GUARD (`geo_subdivision_membership_promote`), not a leaf
  `membership:` directive — it promotes an ISO-3166-2 column to the generic
  `geography.location.region`, whose shape-only validator must not be narrowed.

Enrolling a new set: add the file here, one entry in
`membership::resolve()`, and a one-line `membership:` directive in the type's
YAML — no new bespoke veto.
