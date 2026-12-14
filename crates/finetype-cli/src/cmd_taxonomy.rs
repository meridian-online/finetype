//! `cmd_taxonomy` — extracted from main.rs (mechanical split, no behaviour change).

use super::*;

// ═══════════════════════════════════════════════════════════════════════════════
// GENERATE — Create synthetic training data
// ═══════════════════════════════════════════════════════════════════════════════

pub(crate) fn cmd_generate(
    samples: usize,
    all: bool,
    output: PathBuf,
    taxonomy_path: PathBuf,
    seed: u64,
    localized: bool,
) -> Result<()> {
    eprintln!("Loading taxonomy from {:?}", taxonomy_path);

    let taxonomy = load_taxonomy(&taxonomy_path)?;

    eprintln!(
        "Loaded {} label definitions across {} domains",
        taxonomy.len(),
        taxonomy.domains().len()
    );

    let mode = if localized {
        "localized (4-level)"
    } else {
        "flat (3-level)"
    };
    eprintln!(
        "Generating {} samples per label ({}, mode: {})",
        samples,
        if all { "every leaf" } else { "default leaves" },
        mode
    );

    let mut generator = Generator::with_seed(taxonomy, seed);
    let all_samples = if localized {
        generator.generate_all_localized(all, samples)
    } else {
        generator.generate_all(all, samples)
    };

    eprintln!("Generated {} total samples", all_samples.len());

    // Write to file
    let mut file = std::fs::File::create(&output)?;
    for sample in all_samples {
        let record = json!({
            "text": sample.text,
            "classification": sample.label,
        });
        writeln!(file, "{}", record)?;
    }

    eprintln!("Saved to {:?}", output);
    Ok(())
}

// ═══════════════════════════════════════════════════════════════════════════════
// TAXONOMY — Display taxonomy information
// ═══════════════════════════════════════════════════════════════════════════════

pub(crate) fn cmd_taxonomy(
    type_key: Option<String>,
    file: PathBuf,
    domain: Option<String>,
    category: Option<String>,
    output: OutputFormat,
    full: bool,
) -> Result<()> {
    let taxonomy = load_taxonomy(&file)?;

    // Collect matching definitions. A positional KEY takes precedence
    // over the --domain / --category filters and uses the same
    // exact-match-or-glob predicate previously implemented in
    // `cmd_schema` (card 0006 absorbs that path).
    let mut defs: Vec<(&String, &finetype_core::Definition)> = if let Some(key) = &type_key {
        if key.contains('*') {
            // Glob: support "domain.*", "domain.category.*", "*", etc.
            let prefix = key.trim_end_matches(".*").trim_end_matches('*');
            taxonomy
                .definitions()
                .filter(|(k, _)| {
                    if prefix.is_empty() {
                        true
                    } else {
                        k.starts_with(prefix)
                            && (k.len() == prefix.len()
                                || k.as_bytes().get(prefix.len()) == Some(&b'.'))
                    }
                })
                .collect()
        } else {
            // Exact match — exit 1 with edit-distance suggestions on miss.
            match taxonomy.get(key) {
                Some(_) => taxonomy
                    .definitions()
                    .filter(|(k, _)| k.as_str() == key.as_str())
                    .collect(),
                None => {
                    let mut suggestions: Vec<(&String, usize)> = taxonomy
                        .definitions()
                        .map(|(k, _)| (k, levenshtein_distance(key, k)))
                        .collect();
                    suggestions.sort_by_key(|(_, d)| *d);
                    suggestions.truncate(5);

                    eprintln!("Error: unknown type '{}'", key);
                    if !suggestions.is_empty() {
                        eprintln!("\nDid you mean:");
                        for (s, _) in &suggestions {
                            eprintln!("  {}", s);
                        }
                    }
                    std::process::exit(1);
                }
            }
        }
    } else if let (Some(dom), Some(cat)) = (&domain, &category) {
        taxonomy.by_category(dom, cat)
    } else if let Some(dom) = &domain {
        taxonomy.by_domain(dom)
    } else {
        taxonomy.definitions().collect()
    };

    defs.sort_by_key(|(k, _)| (*k).clone());

    // Glob-with-zero-matches under positional KEY gets the same exit-1
    // contract as exact-key-with-zero-matches (already handled above).
    if type_key.is_some() && defs.is_empty() {
        eprintln!(
            "Error: no types matching '{}'",
            type_key.as_deref().unwrap_or("")
        );
        std::process::exit(1);
    }

    match output {
        OutputFormat::Plain
        | OutputFormat::Markdown
        | OutputFormat::Arrow
        | OutputFormat::Datapackage => {
            println!("Domains: {:?}", taxonomy.domains());
            println!("Total labels: {}", taxonomy.len());
            if let Some(dom) = &domain {
                println!("Categories in {}: {:?}", dom, taxonomy.categories(dom));
            }
            println!();

            for (key, def) in &defs {
                let broad = def.broad_type.as_deref().unwrap_or("?");
                println!("{} \u{2192} {}", key, broad);
                if let Some(title) = &def.title {
                    println!("  {}", title);
                }
                println!("  {}", json_schema::type_docs_url(key));
            }

            println!("\n{} definitions shown", defs.len());
        }
        OutputFormat::Json => {
            let labels: Vec<_> = defs
                .iter()
                .map(|(key, d)| {
                    if full {
                        definition_to_full_json(key, d)
                    } else {
                        let mut short = json!({
                            "key": key,
                            "title": d.title,
                            "broad_type": d.broad_type,
                            "designation": format!("{:?}", d.designation),
                            "transform": d.transform,
                            "locales": d.locales,
                        });
                        insert_type_urls(&mut short, key);
                        if let Some(display) = &d.display {
                            short["display"] = to_json_value(display);
                        }
                        short
                    }
                })
                .collect();
            println!("{}", serde_json::to_string_pretty(&labels)?);
        }
        OutputFormat::Csv => {
            println!("key,broad_type,designation,title");
            for (key, def) in &defs {
                println!(
                    "\"{}\",\"{}\",\"{:?}\",\"{}\"",
                    key,
                    def.broad_type.as_deref().unwrap_or(""),
                    def.designation,
                    def.title.as_deref().unwrap_or("")
                );
            }
        }
        OutputFormat::JsonSchema => {
            // ac-03: per-type JSON Schema export, always-array shape
            // (even single matches) — matches `taxonomy`'s other output
            // formats. Pretty-print is unconditional, as with `Json`.
            let schemas: Vec<serde_json::Value> = defs
                .iter()
                .map(|(key, def)| json_schema::emit_type_schema(key, def))
                .collect();
            println!("{}", serde_json::to_string_pretty(&schemas)?);
        }
        OutputFormat::Ossie => {
            // An Apache Ossie ontology document. JSON is a subset of YAML,
            // so Ossie tools that read `.ontology.yaml` read it as written.
            let ontology = finetype_core::ossie::emit_ontology(&defs, env!("CARGO_PKG_VERSION"))
                .map_err(|e| anyhow::anyhow!("{e}"))?;
            println!("{}", serde_json::to_string_pretty(&ontology)?);
        }
    }

    Ok(())
}

/// Convert a Serialize value to serde_json::Value.
/// Used for serde_yaml::Value fields (samples, references, decompose) that need JSON output.
pub(crate) fn to_json_value<T: serde::Serialize>(value: &T) -> serde_json::Value {
    serde_json::to_value(value).unwrap_or(serde_json::Value::Null)
}

/// Serialize a Definition with all fields for --full export.
pub(crate) fn definition_to_full_json(
    key: &str,
    d: &finetype_core::Definition,
) -> serde_json::Value {
    let label = Label::parse(key);

    let samples: serde_json::Value = to_json_value(&d.samples);

    let validation = d.validation.as_ref().map(|v| v.to_json_schema());

    let validation_by_locale: Option<serde_json::Map<String, serde_json::Value>> =
        d.validation_by_locale.as_ref().map(|locales| {
            locales
                .iter()
                .map(|(locale, v)| (locale.clone(), v.to_json_schema()))
                .collect()
        });

    let decompose = d.decompose.as_ref().map(to_json_value);

    let references = d.references.as_ref().map(to_json_value);

    // Serialize designation as snake_case string via serde
    let designation = serde_json::to_value(&d.designation).unwrap_or(json!("universal"));

    let mut obj = serde_json::Map::new();
    obj.insert("key".into(), json!(key));
    if let Some(ref l) = label {
        obj.insert("domain".into(), json!(l.domain));
        obj.insert("category".into(), json!(l.category));
        obj.insert("type".into(), json!(l.type_name));
    }
    obj.insert("title".into(), json!(d.title));
    obj.insert("description".into(), json!(d.description));
    obj.insert("designation".into(), designation);
    obj.insert("broad_type".into(), json!(d.broad_type));
    obj.insert("format_string".into(), json!(d.format_string));
    obj.insert("format_string_alt".into(), json!(d.format_string_alt));
    obj.insert("transform".into(), json!(d.transform));
    obj.insert("transform_ext".into(), json!(d.transform_ext));
    obj.insert("locales".into(), json!(d.locales));
    obj.insert("tier".into(), json!(d.tier));
    obj.insert("generate".into(), json!(d.generate));
    obj.insert("aliases".into(), json!(d.aliases));
    obj.insert("pii".into(), json!(d.pii));
    obj.insert("notes".into(), json!(d.notes));
    obj.insert("samples".into(), json!(samples));
    obj.insert(
        "validation".into(),
        validation.unwrap_or(serde_json::Value::Null),
    );
    if let Some(locales) = validation_by_locale {
        obj.insert(
            "validation_by_locale".into(),
            serde_json::Value::Object(locales),
        );
    }
    if let Some(dec) = decompose {
        obj.insert("decompose".into(), dec);
    }
    if let Some(refs) = references {
        obj.insert("references".into(), refs);
    }
    if let Some(ref canonical) = d.canonical {
        obj.insert("canonical".into(), json!(canonical));
    }
    if let Some(ref icon) = d.icon {
        obj.insert("icon".into(), json!(icon));
    }
    if let Some(ref display) = d.display {
        obj.insert("display".into(), to_json_value(display));
    }

    let mut value = serde_json::Value::Object(obj);
    insert_type_urls(&mut value, key);
    value
}

/// Add a type's schema `$id`, documentation page and markdown copy to its
/// `taxonomy -o json` record, as `schema_id`, `docs_url` and
/// `docs_markdown_url`.
pub(crate) fn insert_type_urls(record: &mut serde_json::Value, key: &str) {
    record["schema_id"] = json!(json_schema::type_schema_id(key));
    record["docs_url"] = json!(json_schema::type_docs_url(key));
    record["docs_markdown_url"] = json!(json_schema::type_docs_markdown_url(key));
}

/// Simple Levenshtein distance for type name suggestions.
pub(crate) fn levenshtein_distance(a: &str, b: &str) -> usize {
    let b_len = b.len();
    let mut prev = (0..=b_len).collect::<Vec<_>>();
    let mut curr = vec![0; b_len + 1];
    for (i, ca) in a.chars().enumerate() {
        curr[0] = i + 1;
        for (j, cb) in b.chars().enumerate() {
            let cost = if ca == cb { 0 } else { 1 };
            curr[j + 1] = (prev[j + 1] + 1).min(curr[j] + 1).min(prev[j] + cost);
        }
        std::mem::swap(&mut prev, &mut curr);
    }
    prev[b_len]
}

/// Parse `(precision, scale)` from a DuckDB `DECIMAL(p, s)` / `NUMERIC(p, s)`
/// (or single-argument `DECIMAL(p)`, which defaults to scale 0) type specifier.
///
/// Rejects out-of-range Arrow decimal parameters (`precision` outside `1..=76`
/// or `scale > precision`).
fn parse_decimal_spec(spec: &str) -> Option<(u8, u8)> {
    let trimmed = spec.trim();
    let prefix = trimmed.get(..7)?;
    if !(prefix.eq_ignore_ascii_case("DECIMAL") || prefix.eq_ignore_ascii_case("NUMERIC")) {
        return None;
    }
    let rest = trimmed[7..].trim();
    let inner = rest.strip_prefix('(')?.strip_suffix(')')?;
    let mut parts = inner.split(',');
    let precision: u8 = parts.next()?.trim().parse().ok()?;
    let scale: u8 = match parts.next() {
        Some(s) => s.trim().parse().ok()?,
        None => 0,
    };
    if parts.next().is_some() {
        return None;
    }
    if (1..=76).contains(&precision) && scale <= precision {
        Some((precision, scale))
    } else {
        None
    }
}

/// Extract `(precision, scale)` from a DuckDB transform's final `DECIMAL(p, s)`
/// or `NUMERIC(p, s)` cast.
///
/// Recognises both `CAST(... AS DECIMAL(p, s))` / `TRY_CAST(... AS DECIMAL(p, s))`
/// and Postgres-style `...::DECIMAL(p, s)` at the end of the expression.
/// Intermediate casts followed by further arithmetic (e.g.
/// `CAST(... AS DECIMAL(18,4)) / 10000`) return `None`.
pub(crate) fn decimal_precision_scale_from_transform(transform: &str) -> Option<(u8, u8)> {
    let s = transform.trim().trim_end_matches(';').trim_end();

    // Form 1: `... AS DECIMAL(p, s))` (closing paren of CAST / TRY_CAST).
    if let Some(inside_cast) = s.strip_suffix(')').map(str::trim_end) {
        if let Some((before_spec, spec)) = split_trailing_decimal_spec(inside_cast) {
            let before_trimmed = before_spec.trim_end();
            // Require keyword `AS` preceded by a non-identifier boundary and
            // separated from the type name by at least one whitespace char.
            if before_spec.len() > before_trimmed.len() {
                if let Some(before_as) = strip_trailing_ascii_keyword(before_trimmed, "AS") {
                    if before_as
                        .chars()
                        .last()
                        .is_none_or(|c| !(c.is_ascii_alphanumeric() || c == '_'))
                    {
                        return parse_decimal_spec(spec);
                    }
                }
            }
        }
    }

    // Form 2: `...::DECIMAL(p, s)`.
    if let Some((before_spec, spec)) = split_trailing_decimal_spec(s) {
        if before_spec.trim_end().ends_with("::") {
            return parse_decimal_spec(spec);
        }
    }

    None
}

/// If `s` ends with `DECIMAL(...)` or `NUMERIC(...)` (case-insensitive), split
/// it into `(prefix_before_type, type_spec)`.
fn split_trailing_decimal_spec(s: &str) -> Option<(&str, &str)> {
    let s = s.trim_end();
    if !s.ends_with(')') {
        return None;
    }
    let open = s.rfind('(')?;
    let before_open = s[..open].trim_end();
    let type_start = before_open
        .rfind(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .map_or(0, |i| i + 1);
    let type_name = &before_open[type_start..];
    if type_name.eq_ignore_ascii_case("DECIMAL") || type_name.eq_ignore_ascii_case("NUMERIC") {
        Some((&before_open[..type_start], &s[type_start..]))
    } else {
        None
    }
}

/// Strip a trailing ASCII keyword (case-insensitive), returning the prefix before it.
fn strip_trailing_ascii_keyword<'a>(s: &'a str, kw: &str) -> Option<&'a str> {
    if s.len() < kw.len() {
        return None;
    }
    let split = s.len() - kw.len();
    if !s.is_char_boundary(split) {
        return None;
    }
    if s[split..].eq_ignore_ascii_case(kw) {
        Some(&s[..split])
    } else {
        None
    }
}

/// Map DuckDB SQL type (and optional column transform) to Arrow DataType JSON representation.
///
/// Uses the Arrow IPC JSON schema format compatible with arrow-rs and pyarrow.
/// For `DECIMAL` types, precision and scale are derived from `duckdb_type` if
/// parameterised (`DECIMAL(p,s)`), otherwise from the transform's final
/// `DECIMAL(p,s)` cast, falling back to `(38, 10)`.
pub(crate) fn duckdb_to_arrow_type(
    duckdb_type: &str,
    transform: Option<&str>,
) -> serde_json::Value {
    let base = duckdb_type
        .split('(')
        .next()
        .unwrap_or(duckdb_type)
        .trim()
        .to_ascii_uppercase();
    match base.as_str() {
        "VARCHAR" => json!({"name": "utf8"}),
        "DOUBLE" => json!({"name": "floatingpoint", "precision": "DOUBLE"}),
        "BIGINT" => json!({"name": "int", "bitWidth": 64, "isSigned": true}),
        "DECIMAL" | "NUMERIC" => {
            let (precision, scale) = parse_decimal_spec(duckdb_type)
                .or_else(|| transform.and_then(decimal_precision_scale_from_transform))
                .unwrap_or((38, 10));
            let bit_width = if precision <= 38 { 128 } else { 256 };
            json!({
                "name": "decimal",
                "precision": precision,
                "scale": scale,
                "bitWidth": bit_width,
            })
        }
        "DATE" => json!({"name": "date", "unit": "DAY"}),
        "TIMESTAMP" => json!({"name": "timestamp", "unit": "MICROSECOND", "timezone": null}),
        "TIMESTAMPTZ" => json!({"name": "timestamp", "unit": "MICROSECOND", "timezone": "UTC"}),
        "TIMESTAMP_NS" => json!({"name": "timestamp", "unit": "NANOSECOND", "timezone": null}),
        "TIME" => json!({"name": "time", "unit": "MICROSECOND", "bitWidth": 64}),
        "BOOLEAN" => json!({"name": "bool"}),
        "JSON" => json!({"name": "utf8"}),
        "STRUCT" => json!({"name": "struct"}),
        "LIST" => json!({"name": "list"}),
        _ => json!({"name": "utf8"}),
    }
}

/// Build an Arrow IPC JSON schema field for a profiled column.
///
/// `STRUCT` fields carry their child layout when known (today,
/// `geography.coordinate.coordinates` produces `STRUCT(lat DOUBLE, lon DOUBLE)`),
/// and fall back to `utf8` otherwise rather than emitting an empty `struct<>`.
pub(crate) fn arrow_field_for(
    name: &str,
    duckdb_type: &str,
    label: &str,
    transform: Option<&str>,
) -> serde_json::Value {
    let base = duckdb_type
        .split('(')
        .next()
        .unwrap_or(duckdb_type)
        .trim()
        .to_ascii_uppercase();
    if base == "STRUCT" {
        if label == "geography.coordinate.coordinates" {
            let double = json!({"name": "floatingpoint", "precision": "DOUBLE"});
            return json!({
                "name": name,
                "type": {"name": "struct"},
                "nullable": true,
                "children": [
                    {"name": "lat", "type": double, "nullable": true, "children": []},
                    {"name": "lon", "type": double, "nullable": true, "children": []},
                ],
            });
        }
        return json!({
            "name": name,
            "type": {"name": "utf8"},
            "nullable": true,
            "children": [],
        });
    }
    json!({
        "name": name,
        "type": duckdb_to_arrow_type(duckdb_type, transform),
        "nullable": true,
        "children": [],
    })
}

// ═══════════════════════════════════════════════════════════════════════════════
// CHECK — Validate generator ↔ taxonomy alignment
// ═══════════════════════════════════════════════════════════════════════════════

pub(crate) fn cmd_check(
    taxonomy_path: PathBuf,
    samples: usize,
    seed: u64,
    verbose: bool,
    output: OutputFormat,
) -> Result<()> {
    eprintln!("Loading taxonomy from {:?}", taxonomy_path);
    let taxonomy = load_taxonomy(&taxonomy_path)?;
    eprintln!("Loaded {} definitions", taxonomy.len());

    let checker = Checker::new(samples).with_seed(seed);
    eprintln!(
        "Checking {} samples per definition (seed={})...",
        samples, seed
    );

    let report = checker.run(&taxonomy);

    match output {
        OutputFormat::Plain
        | OutputFormat::Markdown
        | OutputFormat::Arrow
        | OutputFormat::JsonSchema
        | OutputFormat::Datapackage
        | OutputFormat::Ossie => {
            print!("{}", format_report(&report, verbose));
        }
        OutputFormat::Json => {
            let results: Vec<serde_json::Value> = report
                .results
                .iter()
                .map(|r| {
                    let mut obj = serde_json::Map::new();
                    obj.insert("key".to_string(), json!(r.key));
                    obj.insert("domain".to_string(), json!(r.domain));
                    obj.insert("generator_exists".to_string(), json!(r.generator_exists));
                    obj.insert("samples_generated".to_string(), json!(r.samples_generated));
                    obj.insert("samples_passed".to_string(), json!(r.samples_passed));
                    obj.insert("samples_failed".to_string(), json!(r.samples_failed));
                    obj.insert("pass_rate".to_string(), json!(r.pass_rate()));
                    obj.insert("has_pattern".to_string(), json!(r.has_pattern));
                    obj.insert("passed".to_string(), json!(r.passed()));
                    if !r.failures.is_empty() {
                        let failures: Vec<serde_json::Value> = r
                            .failures
                            .iter()
                            .map(|f| {
                                json!({
                                    "sample": f.sample,
                                    "reason": format!("{}", f.reason),
                                })
                            })
                            .collect();
                        obj.insert("failures".to_string(), json!(failures));
                    }
                    serde_json::Value::Object(obj)
                })
                .collect();

            let summary = json!({
                "total_definitions": report.total_definitions,
                "generators_found": report.generators_found,
                "generators_missing": report.generators_missing,
                "fully_passing": report.fully_passing,
                "has_failures": report.has_failures,
                "no_pattern": report.no_pattern,
                "total_samples": report.total_samples,
                "total_passed": report.total_passed,
                "total_failed": report.total_failed,
                "pass_rate": report.pass_rate(),
                "all_passed": report.all_passed(),
                "results": results,
            });

            println!("{}", serde_json::to_string_pretty(&summary)?);
        }
        OutputFormat::Csv => {
            println!("key,domain,generator_exists,samples_generated,samples_passed,samples_failed,pass_rate,has_pattern,passed");
            for r in &report.results {
                println!(
                    "\"{}\",\"{}\",{},{},{},{},{:.4},{},{}",
                    r.key,
                    r.domain,
                    r.generator_exists,
                    r.samples_generated,
                    r.samples_passed,
                    r.samples_failed,
                    r.pass_rate(),
                    r.has_pattern,
                    r.passed(),
                );
            }
        }
    }

    // Frictionless mapping gate (choice 0105, spec 2026-06-24 ac-01): every
    // definition must carry a valid {type, format} block, else `check` fails.
    let mut fx_failures: Vec<String> = Vec::new();
    for (key, def) in taxonomy.definitions() {
        match &def.frictionless {
            None => fx_failures.push(format!("{key}: missing `frictionless` block")),
            Some(fr) => {
                if let Err(e) = fr.validate() {
                    fx_failures.push(format!("{key}: {e}"));
                }
            }
        }
    }
    if !fx_failures.is_empty() {
        eprintln!(
            "\nFrictionless mapping check FAILED ({} definition(s)):",
            fx_failures.len()
        );
        for f in &fx_failures {
            eprintln!("  - {f}");
        }
        std::process::exit(1);
    }

    // Display block gate: a block must be valid and sit on a number or time
    // definition, and every number and time definition must have one.
    let mut display_failures: Vec<String> = Vec::new();
    for (key, def) in taxonomy.definitions() {
        if let Err(e) = finetype_core::display::check_display(key, def, true) {
            display_failures.push(format!("{key}: {e}"));
        }
    }
    if !display_failures.is_empty() {
        eprintln!(
            "\nDisplay block check FAILED ({} definition(s)):",
            display_failures.len()
        );
        for f in &display_failures {
            eprintln!("  - {f}");
        }
        std::process::exit(1);
    }

    // Notes and samples gate: validation_notes patterns compile, historic values
    // and each type's own samples pass the published rule.
    if let Err(problems) = taxonomy.validate() {
        eprintln!(
            "\nTaxonomy validation FAILED ({} problem(s)):",
            problems.len()
        );
        for p in &problems {
            eprintln!("  - {p}");
        }
        std::process::exit(1);
    }

    // Exit non-zero if checks failed
    if !report.all_passed() {
        std::process::exit(1);
    }

    Ok(())
}

// ═══════════════════════════════════════════════════════════════════════════════
// VALIDATE — Schema-driven CSV quality gate
// ═══════════════════════════════════════════════════════════════════════════════

// ═══════════════════════════════════════════════════════════════════════════════
// VALIDATE — DuckDB-native reject pipeline (spec v1.2 ac-06, ac-08, ac-09, ac-10, ac-11)
// ═══════════════════════════════════════════════════════════════════════════════

/// Exit codes.
///
/// - 0: no rejects, no error
/// - 1: one or more rejects (default CI-gate)
/// - 2: error (bad schema, file unreadable, DuckDB error, staging collision
///   without `--append`). Not suppressed by `--lenient`.
///
/// `--lenient` forces 0 whenever the exit would otherwise be 1.
pub(crate) fn exit_with(code: i32) -> ! {
    std::process::exit(code);
}

/// Load + parse a JSON Schema file with structured error messages (ac-08).
///
/// Emits one-line `error:` messages to stderr, then exits 2. Fail-fast ordering:
/// (1) missing-file, (2) permission-denied, (3) invalid-JSON, (4) missing
/// `properties` object.
pub(crate) fn load_schema_or_exit(schema_path: &PathBuf) -> serde_json::Value {
    // (1) + (2): open and read. std::fs::read_to_string produces distinct
    //     io::ErrorKind values we can discriminate on.
    let schema_content = match std::fs::read_to_string(schema_path) {
        Ok(s) => s,
        Err(e) => {
            match e.kind() {
                std::io::ErrorKind::NotFound => {
                    eprintln!("error: schema file not found: {}", schema_path.display());
                }
                std::io::ErrorKind::PermissionDenied => {
                    eprintln!(
                        "error: permission denied reading schema file: {}",
                        schema_path.display()
                    );
                }
                _ => {
                    eprintln!(
                        "error: could not read schema file {}: {}",
                        schema_path.display(),
                        e
                    );
                }
            }
            exit_with(2);
        }
    };

    // (3): parse JSON. serde_json errors include a byte/line position.
    let schema: serde_json::Value = match serde_json::from_str(&schema_content) {
        Ok(v) => v,
        Err(e) => {
            eprintln!(
                "error: invalid JSON in schema file {}: {} (at line {} col {})",
                schema_path.display(),
                e,
                e.line(),
                e.column()
            );
            exit_with(2);
        }
    };

    // (4): structural check — must have an object `properties`.
    if !schema.is_object()
        || schema
            .get("properties")
            .and_then(|p| p.as_object())
            .is_none()
    {
        eprintln!(
            "error: schema file {} is missing required `properties` object",
            schema_path.display()
        );
        exit_with(2);
    }

    schema
}

// ═══════════════════════════════════════════════════════════════════════════════
// HELPERS
// ═══════════════════════════════════════════════════════════════════════════════

/// Validate a single value against a label's live universal `CompiledValidator`.
///
/// Hidden subcommand backing the runtime/eval parity test (ac-04). It
/// exercises `validate_value_for_label`, the universal rule check (including
/// the ac-02 scoped enum case-fold and the ac-01 widened patterns/bounds).
/// Unlike the profile veto (`evaluate_validation_veto`), it does not apply
/// discrimination detectors or fall back to `validation_by_locale` rules.
/// Prints `PASS`/`FAIL` so a shell-out test can cross-check it against the
/// Python eval gate.
pub(crate) fn cmd_validate_value(
    label: String,
    value: String,
    taxonomy_path: PathBuf,
) -> Result<()> {
    let mut taxonomy = load_taxonomy(&taxonomy_path)?;
    taxonomy.compile_validators();
    let result = finetype_core::validate_value_for_label(&value, &label, &taxonomy)
        .map_err(|e| anyhow::anyhow!("{}", e))?;
    println!("{}", if result.is_valid { "PASS" } else { "FAIL" });
    Ok(())
}

#[cfg(test)]
mod arrow_type_tests {
    use super::*;

    #[test]
    fn decimal_derives_precision_and_scale_from_final_cast() {
        // amount_crypto: DECIMAL(38,18) preserves all 18 fractional places.
        let crypto = duckdb_to_arrow_type(
            "DECIMAL",
            Some("CAST(REGEXP_REPLACE({col}, '\\s*[A-Z]{2,5}$', '') AS DECIMAL(38,18))"),
        );
        assert_eq!(
            crypto,
            json!({"name": "decimal", "precision": 38, "scale": 18, "bitWidth": 128})
        );

        // amount_code_prefix: DECIMAL(18,3).
        let code_prefix = duckdb_to_arrow_type("DECIMAL", Some("CAST({col} AS DECIMAL(18,3))"));
        assert_eq!(
            code_prefix,
            json!({"name": "decimal", "precision": 18, "scale": 3, "bitWidth": 128})
        );

        // Postgres-style cast and single-argument DECIMAL(p).
        assert_eq!(
            duckdb_to_arrow_type("DECIMAL", Some("{col}::DECIMAL(12, 4)")),
            json!({"name": "decimal", "precision": 12, "scale": 4, "bitWidth": 128})
        );
        assert_eq!(
            duckdb_to_arrow_type("DECIMAL", Some("CAST({col} AS numeric(18))")),
            json!({"name": "decimal", "precision": 18, "scale": 0, "bitWidth": 128})
        );

        // Parameterised DuckDB type takes precedence over transform.
        assert_eq!(
            duckdb_to_arrow_type("DECIMAL(20, 6)", Some("CAST({col} AS DECIMAL(18,2))")),
            json!({"name": "decimal", "precision": 20, "scale": 6, "bitWidth": 128})
        );

        // Precision above 38 uses Arrow Decimal256.
        assert_eq!(
            duckdb_to_arrow_type("DECIMAL", Some("CAST({col} AS DECIMAL(50, 10))")),
            json!({"name": "decimal", "precision": 50, "scale": 10, "bitWidth": 256})
        );
    }

    #[test]
    fn decimal_falls_back_when_cast_is_absent_intermediate_or_invalid() {
        let default = json!({"name": "decimal", "precision": 38, "scale": 10, "bitWidth": 128});

        // No transform.
        assert_eq!(duckdb_to_arrow_type("DECIMAL", None), default);

        // Intermediate cast followed by arithmetic is not the final type.
        assert_eq!(
            duckdb_to_arrow_type(
                "DECIMAL",
                Some("CAST(REGEXP_REPLACE({col}, '\\s*(bps|bp)$', '') AS DECIMAL(18,4)) / 10000"),
            ),
            default
        );

        // Out-of-range precision or scale > precision falls back.
        assert_eq!(
            duckdb_to_arrow_type("DECIMAL", Some("CAST({col} AS DECIMAL(0, 0))")),
            default
        );
        assert_eq!(
            duckdb_to_arrow_type("DECIMAL", Some("CAST({col} AS DECIMAL(5, 10))")),
            default
        );
        assert_eq!(
            duckdb_to_arrow_type("DECIMAL", Some("CAST({col} AS DECIMAL(80, 10))")),
            default
        );

        // Word boundary on `AS`: `HAS DECIMAL(18,2))` is not an `AS` cast.
        assert_eq!(
            duckdb_to_arrow_type("DECIMAL", Some("HAS DECIMAL(18,2))")),
            default
        );
    }

    #[test]
    fn every_decimal_taxonomy_label_resolves_its_cast_precision_and_scale() {
        let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let labels_dir = manifest.parent().unwrap().parent().unwrap().join("labels");
        let taxonomy = finetype_core::Taxonomy::from_directory(&labels_dir).expect("load taxonomy");

        let mut seen = 0;
        for (key, def) in taxonomy.definitions() {
            if def.broad_type.as_deref() != Some("DECIMAL") {
                continue;
            }
            seen += 1;
            let tr = def
                .transform
                .as_deref()
                .unwrap_or_else(|| panic!("{key} has DECIMAL broad_type without transform"));
            let (p, s) = decimal_precision_scale_from_transform(tr)
                .unwrap_or_else(|| panic!("{key}: could not parse DECIMAL(p,s) from {tr:?}"));
            let arrow = duckdb_to_arrow_type("DECIMAL", Some(tr));
            assert_eq!(arrow["precision"], json!(p), "{key}");
            assert_eq!(arrow["scale"], json!(s), "{key}");
            assert_eq!(arrow["bitWidth"], json!(128), "{key}");
            match key.as_str() {
                "finance.currency.amount_crypto" => assert_eq!((p, s), (38, 18), "{key}"),
                "finance.currency.amount_code_prefix" => assert_eq!((p, s), (18, 3), "{key}"),
                _ => assert_eq!((p, s), (18, 2), "{key}"),
            }
        }
        assert!(
            seen >= 11,
            "expected at least 11 DECIMAL labels, got {seen}"
        );
    }

    #[test]
    fn arrow_field_coordinates_emits_lat_lon_struct_children() {
        let field = arrow_field_for("coords", "STRUCT", "geography.coordinate.coordinates", None);
        assert_eq!(field["name"], "coords");
        assert_eq!(field["type"], json!({"name": "struct"}));
        let children = field["children"].as_array().expect("struct children");
        assert_eq!(children.len(), 2);
        assert_eq!(children[0]["name"], "lat");
        assert_eq!(
            children[0]["type"],
            json!({"name": "floatingpoint", "precision": "DOUBLE"})
        );
        assert_eq!(children[1]["name"], "lon");
        assert_eq!(
            children[1]["type"],
            json!({"name": "floatingpoint", "precision": "DOUBLE"})
        );
    }

    #[test]
    fn arrow_field_unknown_struct_falls_back_to_utf8() {
        let field = arrow_field_for("blob", "STRUCT", "some.other.struct", None);
        assert_eq!(field["type"], json!({"name": "utf8"}));
        assert_eq!(field["children"], json!([]));
    }

    #[test]
    fn arrow_field_maps_timestamptz_and_timestamp_ns() {
        let tz = arrow_field_for("ts", "TIMESTAMPTZ", "datetime.epoch.unix_seconds", None);
        assert_eq!(
            tz["type"],
            json!({"name": "timestamp", "unit": "MICROSECOND", "timezone": "UTC"})
        );
        let ns = arrow_field_for(
            "ns",
            "TIMESTAMP_NS",
            "datetime.timestamp.epoch_nanoseconds",
            None,
        );
        assert_eq!(
            ns["type"],
            json!({"name": "timestamp", "unit": "NANOSECOND", "timezone": null})
        );
    }
}
