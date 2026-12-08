//! `cmd_run` — extracted from main.rs (mechanical split, no behaviour change).

use super::*;

/// Run the diagnostic cascade over an NDJSON stream of (column_name,
/// predicted_type, samples) inputs, emitting one JSON line per input with
/// the inferred correct type, confidence, mechanism token, and signals.
///
/// The taxonomy + validators load once across the whole stream — this is
/// the batch-mode amortisation that makes corpus-scale attribution
/// tractable. Wire shapes are defined in
/// `finetype_core::infer::{InferInput, InferOutput}`.
///
/// Exposed via `finetype infer --mode column --batch --explain`; subsumes
/// the historical `infer-type` subcommand (removed in the same change).
pub(crate) fn cmd_infer_explain_batch(taxonomy_path: &std::path::Path) -> Result<()> {
    use finetype_core::infer::{infer, InferInput};
    use std::io::{BufRead, Write};

    // Load taxonomy + compile validators (same loader as cmd_validate).
    // Single load amortised across every line on stdin.
    let mut taxonomy = load_taxonomy(&taxonomy_path.to_path_buf())?;
    taxonomy.compile_validators();
    taxonomy.compile_locale_validators();

    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut out = stdout.lock();

    for line in stdin.lock().lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let input: InferInput = serde_json::from_str(&line)
            .map_err(|e| anyhow::anyhow!("failed to parse stdin JSON line ({}): {}", e, line))?;
        let result = infer(&taxonomy, &input);
        writeln!(out, "{}", serde_json::to_string(&result)?)?;
    }
    Ok(())
}

/// `finetype mcp` is a stub: the MCP server was removed in favour of arcform's
/// `arc mcp`. It exits non-zero so an MCP client configured for it reports the
/// failure along with where to connect instead.
pub(crate) fn cmd_mcp() -> Result<()> {
    anyhow::bail!("`finetype mcp` has been removed. {AGENT_HELP}")
}

/// Re-sharpen cached Sense predictions through the real Sharpen stack without the
/// value-encode (corpus-honest gate fast path, spec 2026-06-27-composed-accuracy-roadmap).
/// Input TSV: `id<TAB>header<TAB>sense_label<TAB>sense_conf<TAB>values(0x1f-joined)`.
///
/// Output TSV — the WHOLE user-visible record, one column per line:
/// `id<TAB>label<TAB>confidence<TAB>quality_band<TAB>runner_up<TAB>disambiguation_rule`.
///
/// It used to emit `id<TAB>label` only, and that is how a rule change was once
/// certified "byte-identical across 837,625 columns" while it was in fact
/// collapsing confidence from 0.877 to 0.500, dropping the quality band from
/// `high` to `low`, surfacing a `runner_up`, and rewriting the
/// `disambiguation_rule` — every one of which `finetype profile -o json`
/// prints. A label-only diff cannot see any of that. `quality_band` and
/// `runner_up` are computed with the same two functions `profile` uses, so this
/// line is the profile record minus the fields Sharpen cannot touch.
///
/// `detected_locale` is omitted to keep the 6-column TSV contract parsed by
/// `scripts/compare_composed_records.py` stable.
///
/// The taxonomy is read from `taxonomy` (default `labels`, relative to the
/// working directory), as every other command reads it, so the same binary run
/// from a checkout with older YAML labels columns differently. It once did: a
/// gate run from a checkout that predated the alpha-3 country-code leaf lost 24
/// alpha-3 recoveries, and a rerun from an up-to-date checkout regained them,
/// which read as nondeterminism. So the run names the taxonomy it loaded and
/// warns when that differs from the one compiled into the binary.
pub(crate) fn cmd_resharpen(
    input: PathBuf,
    output: PathBuf,
    model: PathBuf,
    taxonomy: Option<PathBuf>,
) -> Result<()> {
    use finetype_model::{ColumnClassifier, ColumnConfig};
    use std::io::{BufRead, BufReader, BufWriter, Write};

    let config = ColumnConfig {
        sample_size: 100,
        ..Default::default()
    };
    let mb = load_multi_branch_classifier(&model)?;
    let mut cc = ColumnClassifier::with_multi_branch(mb, config);
    wire_model2vec(&mut cc);
    // An explicit --taxonomy must exist: falling back to the built-in copy would
    // label the run with a taxonomy nobody asked for.
    if let Some(path) = &taxonomy {
        if !path.exists() {
            anyhow::bail!("resharpen: taxonomy {} not found", path.display());
        }
    }
    let taxonomy_path = taxonomy.unwrap_or_else(|| PathBuf::from("labels"));
    let mut taxonomy = load_taxonomy(&taxonomy_path)?;
    report_resharpen_taxonomy(&taxonomy_path, &taxonomy);
    taxonomy.compile_validators();
    taxonomy.compile_locale_validators();
    cc.set_taxonomy(taxonomy);

    let reader = BufReader::new(std::fs::File::open(&input)?);
    let mut out = BufWriter::new(std::fs::File::create(&output)?);
    let mut n = 0usize;
    for line in reader.lines() {
        let line = line?;
        if line.is_empty() {
            continue;
        }
        let mut parts = line.splitn(5, '\t');
        let id = parts.next().unwrap_or("");
        let header = parts.next().unwrap_or("");
        let sense_label = parts.next().unwrap_or("");
        let sense_conf: f32 = parts.next().unwrap_or("1.0").parse().unwrap_or(1.0);
        let values: Vec<String> = parts
            .next()
            .unwrap_or("")
            .split('\u{1f}')
            .filter(|v| !v.is_empty())
            .map(|s| s.to_string())
            .collect();
        let composed = cc.compose_from_sense(header, &values, sense_label, sense_conf)?;
        let band = crate::profile::quality_band_label(composed.confidence);
        let runner_up = crate::profile::low_band_runner_up(
            &composed.label,
            composed.confidence,
            &composed.vote_distribution,
        );
        writeln!(
            out,
            "{}\t{}\t{:.6}\t{}\t{}\t{}",
            id,
            composed.label,
            composed.confidence,
            band,
            runner_up.as_deref().unwrap_or(""),
            composed.disambiguation_rule.as_deref().unwrap_or("")
        )?;
        n += 1;
    }
    out.flush()?;
    eprintln!("resharpen: composed {} columns -> {}", n, output.display());
    Ok(())
}

/// Print, on stderr, which taxonomy a `resharpen` run loaded, and warn when it
/// differs from the taxonomy compiled into this binary.
fn report_resharpen_taxonomy(taxonomy_path: &std::path::Path, taxonomy: &finetype_core::Taxonomy) {
    if !taxonomy_path.exists() {
        eprintln!(
            "resharpen: taxonomy built into this binary ({} leaves; {} not found)",
            taxonomy.len(),
            taxonomy_path.display()
        );
        return;
    }
    let shown =
        std::fs::canonicalize(taxonomy_path).unwrap_or_else(|_| taxonomy_path.to_path_buf());
    eprintln!(
        "resharpen: taxonomy from {} ({} leaves)",
        shown.display(),
        taxonomy.len()
    );
    #[cfg(feature = "embed-models")]
    if let Ok(built_in) = finetype_core::Taxonomy::from_yamls(embedded::TAXONOMY_YAMLS) {
        let diff = taxonomy_differences(taxonomy, &built_in);
        if !diff.is_empty() {
            let list = |keys: &[String]| {
                let first: Vec<&str> = keys.iter().take(5).map(String::as_str).collect();
                let more = if keys.len() > first.len() {
                    ", ..."
                } else {
                    ""
                };
                format!("{}{more}", first.join(", "))
            };
            let mut parts = Vec::new();
            if !diff.only_in_second.is_empty() {
                parts.push(format!(
                    "{} leaves missing from it ({})",
                    diff.only_in_second.len(),
                    list(&diff.only_in_second)
                ));
            }
            if !diff.only_in_first.is_empty() {
                parts.push(format!(
                    "{} leaves the binary does not know ({})",
                    diff.only_in_first.len(),
                    list(&diff.only_in_first)
                ));
            }
            if !diff.changed.is_empty() {
                parts.push(format!("{} leaves defined differently", diff.changed.len()));
            }
            eprintln!(
                "resharpen: warning: {} is not the taxonomy this binary was built with: {}. \
                 Results follow the taxonomy on disk, so a run from another checkout can label \
                 columns differently; pass --taxonomy to choose it.",
                shown.display(),
                parts.join("; ")
            );
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn cmd_infer(
    input: Option<String>,
    file: Option<PathBuf>,
    output: OutputFormat,
    show_confidence: bool,
    mode: InferenceMode,
    sample_size: usize,
    header: Option<String>,
    batch: bool,
    explain: bool,
    taxonomy: PathBuf,
) -> Result<()> {
    use finetype_model::{ColumnClassifier, ColumnConfig};

    // --explain: diagnostic cascade over an NDJSON stream. Subsumes the
    // historical `infer-type` subcommand; lives on `infer` to keep the
    // CLI surface flat.
    if explain {
        if !batch || !matches!(mode, InferenceMode::Column) {
            anyhow::bail!("--explain requires --mode column --batch");
        }
        return cmd_infer_explain_batch(&taxonomy);
    }

    // `infer` classifies one column. markdown, arrow, json-schema and
    // datapackage describe a whole table and belong to `profile`; ossie
    // describes the taxonomy and belongs to `taxonomy`. Reject them rather
    // than print plain output.
    if !batch {
        match output {
            OutputFormat::Plain | OutputFormat::Json | OutputFormat::Csv => {}
            OutputFormat::Ossie => anyhow::bail!(
                "infer writes plain, json or csv output; `-o ossie` describes the taxonomy, run `finetype taxonomy -o ossie`"
            ),
            _ => anyhow::bail!(
                "infer writes plain, json or csv output; use `finetype profile` for a table format"
            ),
        }
    }

    let model = resolve_model_path();

    // Batch mode: read JSONL from stdin, classify each column group
    if batch {
        if !matches!(mode, InferenceMode::Column) {
            anyhow::bail!("--batch requires --mode column");
        }
        return cmd_infer_batch(model, sample_size);
    }

    // Collect inputs
    let inputs: Vec<String> = if let Some(text) = input {
        vec![text]
    } else if let Some(path) = file {
        std::fs::read_to_string(path)?
            .lines()
            .map(String::from)
            .filter(|s| !s.is_empty())
            .collect()
    } else {
        // Read from stdin
        io::stdin()
            .lock()
            .lines()
            .map_while(|l| l.ok())
            .filter(|s| !s.is_empty())
            .collect()
    };

    if inputs.is_empty() {
        eprintln!("No input provided");
        return Ok(());
    }

    // Column mode: treat all inputs as one column, return single prediction
    if matches!(mode, InferenceMode::Column) {
        // Taxonomy is needed by BOTH the deterministic fast-path and the full
        // classifier (validation-based demotion) — load and compile it once.
        let taxonomy_path = std::path::PathBuf::from("labels");
        let mut col_taxonomy = load_taxonomy(&taxonomy_path).ok();
        if let Some(t) = col_taxonomy.as_mut() {
            t.compile_validators();
            t.compile_locale_validators();
        }

        // Deterministic fast-path (card 0006): a structurally-conclusive sample —
        // email, IPv4/v6, MAC, windows_path, message_id, delimited ISO datetime —
        // is value-determinable (decision 0048), so the neural model adds nothing.
        // Resolving it here skips the ~0.08s multi-branch load, the dominant warm
        // cost of single-shot `infer` (memory infer-latency-breakdown). The leaf
        // set is conservative by construction, so the answer matches the full
        // Sense→Sharpen pipeline (finetype_core::fast_path). Engaged only without
        // an explicit --header (a header can steer the full pipeline; the
        // value-only case is the one whose agreement we can guarantee) and
        // kill-switchable via RHH.
        let fast_leaf =
            if header.is_none() && !finetype_model::rhh::is_disabled("deterministic_fast_path") {
                col_taxonomy
                    .as_ref()
                    .and_then(|tax| finetype_core::deterministic_fast_path(tax, &inputs))
            } else {
                None
            };

        let result = if let Some(leaf) = fast_leaf {
            finetype_model::ColumnResult {
                label: leaf,
                confidence: 0.99,
                vote_distribution: Vec::new(),
                disambiguation_applied: true,
                disambiguation_rule: Some("deterministic_fast_path".to_string()),
                samples_used: inputs.len(),
                detected_locale: None,
                is_generic: false,
                column_features: None,
            }
        } else {
            let config = ColumnConfig {
                sample_size,
                ..Default::default()
            };
            let mb = load_multi_branch_classifier(&model)?;
            let mut column_classifier = ColumnClassifier::with_multi_branch(mb, config);

            // Validation-based attractor demotion (Rule 14) needs the taxonomy.
            if let Some(taxonomy) = col_taxonomy {
                column_classifier.set_taxonomy(taxonomy);
            }

            // Multi-branch path: wire Model2Vec for header enrichment, no siblings.
            if column_classifier.has_multi_branch() {
                wire_model2vec(&mut column_classifier);
            }

            if let Some(ref hdr) = header {
                column_classifier.classify_column_with_header(&inputs, hdr)?
            } else {
                column_classifier.classify_column(&inputs)?
            }
        };

        match output {
            OutputFormat::Plain => {
                println!("{}", result.label);
                if show_confidence {
                    println!(
                        "  confidence: {:.4} ({} samples)",
                        result.confidence, result.samples_used
                    );
                }
                if let Some(locale) = &result.detected_locale {
                    println!("  locale: {}", locale);
                }
                if result.disambiguation_applied {
                    println!(
                        "  disambiguation: {}",
                        result.disambiguation_rule.as_deref().unwrap_or("unknown")
                    );
                }
            }
            OutputFormat::Json => {
                let mut obj = serde_json::Map::new();
                obj.insert("label".to_string(), json!(result.label));
                obj.insert("confidence".to_string(), json!(result.confidence));
                obj.insert("samples_used".to_string(), json!(result.samples_used));
                obj.insert(
                    "disambiguation_applied".to_string(),
                    json!(result.disambiguation_applied),
                );
                if let Some(rule) = &result.disambiguation_rule {
                    obj.insert("disambiguation_rule".to_string(), json!(rule));
                }
                if let Some(locale) = &result.detected_locale {
                    obj.insert("locale".to_string(), json!(locale));
                }
                let votes: Vec<serde_json::Value> = result
                    .vote_distribution
                    .iter()
                    .filter(|(_, f)| *f >= 0.01)
                    .map(|(l, f)| json!({"label": l, "fraction": f}))
                    .collect();
                obj.insert("vote_distribution".to_string(), json!(votes));
                println!(
                    "{}",
                    serde_json::to_string_pretty(&serde_json::Value::Object(obj))?
                );
            }
            OutputFormat::Csv => {
                println!(
                    "{},{:.4},{}",
                    result.label, result.confidence, result.samples_used
                );
            }
            _ => unreachable!("table formats are rejected before classification"),
        }
        return Ok(());
    }

    // Row mode (per-value) required a value-level model. The only shipped
    // model is the column-level multi-branch model (choice 0107), so row mode
    // is no longer supported.
    anyhow::bail!(
        "Row mode is unsupported: the shipped model is column-level. Use --mode column (the default) or `finetype profile`."
    )
}

// ═══════════════════════════════════════════════════════════════════════════════
// INFER BATCH — JSONL column-mode batch classification
// ═══════════════════════════════════════════════════════════════════════════════

/// Batch column-mode inference: reads JSONL from stdin, classifies each column
/// group using the full pipeline (tiered model + Model2Vec + disambiguation +
/// attractor demotion), and writes one JSON line per input to stdout.
///
/// Input JSONL format:
///   {"header": "col_name", "values": ["v1", "v2", ...]}
///   {"values": ["v1", "v2", ...]}
///
/// Output JSONL format:
///   {"label": "identity.person.email", "confidence": 0.95, ...}
pub(crate) fn cmd_infer_batch(model: PathBuf, sample_size: usize) -> Result<()> {
    use finetype_model::{ColumnClassifier, ColumnConfig};
    use std::time::Instant;

    let t_start = Instant::now();

    let config = ColumnConfig {
        sample_size,
        ..Default::default()
    };

    let mb = load_multi_branch_classifier(&model)?;
    eprintln!(
        "Loaded multi-branch classifier ({} classes)",
        mb.n_classes()
    );
    let mut column_classifier = ColumnClassifier::with_multi_branch(mb, config);

    // Load taxonomy for validation-based attractor demotion (Rule 14)
    let taxonomy_path = std::path::PathBuf::from("labels");
    if let Ok(mut taxonomy) = load_taxonomy(&taxonomy_path) {
        taxonomy.compile_validators();
        taxonomy.compile_locale_validators();
        eprintln!(
            "Loaded taxonomy ({} types, {} validators, {} locale validators)",
            taxonomy.labels().len(),
            taxonomy.validator_count(),
            taxonomy.locale_validator_count()
        );
        column_classifier.set_taxonomy(taxonomy);
    }

    // Multi-branch path: wire Model2Vec for header enrichment, no sibling context.
    if column_classifier.has_multi_branch() {
        wire_model2vec(&mut column_classifier);
    }

    // Separate taxonomy handle for the headerless deterministic fast-path, so
    // `--batch` resolves structurally-conclusive values the same way `infer -i`
    // does (the classifier owns the first handle). Compile validators only —
    // the fast-path is value-structural, no locale steering.
    let fast_path_tax = {
        let mut t = load_taxonomy(&taxonomy_path).ok();
        if let Some(t) = t.as_mut() {
            t.compile_validators();
        }
        t
    };

    let load_elapsed = t_start.elapsed();
    eprintln!("Model loaded in {:.2}s", load_elapsed.as_secs_f64());

    let stdout = io::stdout();
    let mut out = io::BufWriter::new(stdout.lock());
    let stdin = io::stdin();

    let mut n_columns = 0u64;
    let mut n_values = 0u64;
    let mut n_errors = 0u64;

    for line in stdin.lock().lines() {
        let line = line?;
        if line.is_empty() {
            continue;
        }

        // Parse JSONL input
        let input: serde_json::Value = match serde_json::from_str(&line) {
            Ok(v) => v,
            Err(e) => {
                let err_obj = json!({"error": format!("invalid JSON: {e}")});
                writeln!(out, "{}", err_obj)?;
                n_errors += 1;
                continue;
            }
        };

        let values: Vec<String> = match input.get("values").and_then(|v| v.as_array()) {
            Some(arr) => arr
                .iter()
                .filter_map(|v| v.as_str().map(String::from))
                .collect(),
            None => {
                let err_obj = json!({"error": "missing or invalid 'values' array"});
                writeln!(out, "{}", err_obj)?;
                n_errors += 1;
                continue;
            }
        };

        if values.is_empty() {
            let err_obj = json!({"error": "empty values array"});
            writeln!(out, "{}", err_obj)?;
            n_errors += 1;
            continue;
        }

        n_values += values.len() as u64;

        let header_str = input.get("header").and_then(|h| h.as_str()).unwrap_or("");

        // Headerless deterministic fast-path (mirrors cmd_infer): a structurally
        // conclusive value is value-determinable, so resolve it without the model
        // and identically to `infer -i`. Only fires with no header (a header can
        // legitimately steer the full pipeline) and is RHH kill-switchable.
        let fast_leaf = if header_str.is_empty()
            && !finetype_model::rhh::is_disabled("deterministic_fast_path")
        {
            fast_path_tax
                .as_ref()
                .and_then(|tax| finetype_core::deterministic_fast_path(tax, &values))
        } else {
            None
        };

        let result = if let Some(leaf) = fast_leaf {
            finetype_model::ColumnResult {
                label: leaf,
                confidence: 0.99,
                vote_distribution: Vec::new(),
                disambiguation_applied: true,
                disambiguation_rule: Some("deterministic_fast_path".to_string()),
                samples_used: values.len(),
                detected_locale: None,
                is_generic: false,
                column_features: None,
            }
        } else if !header_str.is_empty() {
            column_classifier.classify_column_with_header(&values, header_str)?
        } else {
            column_classifier.classify_column(&values)?
        };

        let mut obj = serde_json::Map::new();
        obj.insert("label".to_string(), json!(result.label));
        obj.insert("confidence".to_string(), json!(result.confidence));
        obj.insert("samples_used".to_string(), json!(result.samples_used));
        if result.disambiguation_applied {
            obj.insert(
                "disambiguation_rule".to_string(),
                json!(result.disambiguation_rule),
            );
        }
        if let Some(locale) = &result.detected_locale {
            obj.insert("locale".to_string(), json!(locale));
        }

        writeln!(out, "{}", serde_json::Value::Object(obj))?;
        n_columns += 1;

        // Progress indicator every 1000 columns
        if n_columns.is_multiple_of(1000) {
            eprintln!(
                "  classified {} columns ({} values)...",
                n_columns, n_values
            );
        }
    }

    out.flush()?;

    let total_elapsed = t_start.elapsed();
    eprintln!(
        "Batch complete: {} columns, {} values, {} errors in {:.2}s ({:.0} cols/sec)",
        n_columns,
        n_values,
        n_errors,
        total_elapsed.as_secs_f64(),
        n_columns as f64 / total_elapsed.as_secs_f64()
    );

    Ok(())
}
