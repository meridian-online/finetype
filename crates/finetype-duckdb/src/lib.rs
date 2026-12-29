//! FineType DuckDB Extension
//!
//! The whole registered surface. Every name here is checked against
//! `duckdb_functions()` of a loaded build by `scripts/check_duckdb_catalog.py`,
//! in both directions — a function this list omits, and a name this list invents,
//! each fail CI.
//!
//! `finetype_` is the preferred surface. Each function also answers to its `ft_`
//! name, the surface from 0.6.23 to 0.6.68, as a deprecated alias registered
//! with the same implementation; `scripts/check_duckdb_catalog.py` fails when
//! an `ft_` name has no `finetype_` twin of the same kind, return type and
//! parameters. The mapping is in `CHANGELOG.md`.
//!
//! - `finetype_infer(value)` — Single-value probe → VARCHAR label. Weaker than a column.
//! - `finetype_profile(col)` / `finetype_profile(col, header)` — aggregate: column-level
//!   classification → `STRUCT(type, confidence, duckdb_type)`. Also a table macro
//!   `finetype_profile(tbl)`: one row per column of `tbl`.
//! - `finetype_detail(col)` / `finetype_detail(col, header)` — aggregate over the profile
//!   reservoir: why the column typed as it did → a JSON string with `type`,
//!   `confidence`, `duckdb_type`, `samples`, `votes`, and `disambiguation` when a
//!   rule fired. It shares `finetype_profile`'s state and sampling, so over the same
//!   rows it explains the verdict `finetype_profile` gives. Both take an
//!   aggregate-level `ORDER BY`.
//! - `finetype_validate(tbl, schema)` — table macro: one row per column, with reject counts
//! - `finetype_validate_text(value, schema)` — Per-cell validation →
//!   `STRUCT(valid, constraint, message, grade, note)`
//! - `finetype_cast(value)` — Normalize a value for safe TRY_CAST (dates → ISO, booleans → true/false)
//! - `finetype_unpack(json)` — Recursively classify JSON fields, returns annotated JSON
//! - `finetype_version()` — Returns the extension version and model identity
//! - `finetype_package_labels(path)` — table macro: one row per field of a
//!   Frictionless `datapackage.json`, with its `x-finetype-label` and whether it
//!   was nominated, so a query can skip `finetype_profile` for accepted columns
//!
//! # Registration on DuckDB 2.0
//!
//! The extension registers through DuckDB 2.0's v2 C API, the one that lets a
//! function carry its parameter names, a description, an example and a
//! category into `duckdb_functions()`. DuckDB ships that API as unstable, so
//! the artifact's footer is `C_STRUCT_UNSTABLE` with the DuckDB version
//! [`MIN_DUCKDB_VERSION`], and it loads on exactly that DuckDB release.
//! "Moving to a new DuckDB release" in `docs/RELEASE.md` lists what a new
//! release changes.
//!
//! The crate carries its own v2 bindings rather than depending on a wrapper:
//! `finetype-duckdb-sys` vendors that release's two v2 headers, and
//! `scripts/regenerate_duckdb_v2_bindings.sh` generates the bindings from
//! them; CI fails if the committed bindings drift from the headers.
//!
//! What `duckdb_functions()` shows for each function comes from the [`DOCS`]
//! table in this file. `scripts/check_duckdb_catalog.py` and
//! `test/sql/finetype_function_docs.test` hold it to the registered catalog.
//!
//! DuckDB calls [`finetype_init_c_api_v2`] at `LOAD`. It fetches the API table
//! (`finetype_duckdb_sys::init`), takes a factory from the load's context, and
//! [`register_all`] registers the scalars, the aggregates and the table macros
//! through the builders in `capi.rs`. A failure at any step is reported through
//! the load's error slot, and a panic is caught and reported the same way, so
//! nothing unwinds into DuckDB.
//!
//! Three things follow from the v2 API that a reader of the catalog will see:
//!
//! - **One signature per aggregate.** The API refuses a second aggregate
//!   registered under a name it already holds, and it has no function sets.
//!   `finetype_profile` and `finetype_detail` therefore declare `header` as an
//!   optional parameter that defaults to NULL, which keeps both call shapes
//!   and adds `header := 'email'`.
//! - **The table macros are built in.** Registered through the API they are
//!   system catalog entries: present on a database opened read-only, and never
//!   written into the database file. A database that a build before this one
//!   was loaded into read-write still holds its own stored copies, and DuckDB
//!   finds a stored macro before the built-in one of the same name.
//! - **A table macro and an aggregate share the name `finetype_profile`.**
//!   DuckDB routes by call position: `FROM finetype_profile('t')` binds the
//!   macro and `finetype_profile(col)` in a projection binds the aggregate.

use std::error::Error;
use std::panic::AssertUnwindSafe;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use finetype_core::Taxonomy;
use finetype_duckdb_sys::duckdb_v2_extension_input;
use finetype_model::{ColumnClassifier, ColumnConfig, ModelIdentity, MultiBranchClassifier};

use capi::{guard, Call, Docs, Parameter, Registrar, ScalarFunction, TableMacro};

// Embedded taxonomy YAML definitions (generated by build.rs from labels/).
include!(concat!(env!("OUT_DIR"), "/embedded_taxonomy.rs"));

// Active model name (from models/default) and pinned HuggingFace commit of
// meridian-online/finetype-model (from .github/model-revision), generated by
// build.rs.
include!(concat!(env!("OUT_DIR"), "/pinned_model.rs"));

mod capi;
mod column_fn;
mod detail_json;
mod native_format;
mod normalize;
mod profile_agg;
mod type_mapping;
mod type_tree;
mod unpack;
mod validate;

// ═══════════════════════════════════════════════════════════════════════════════
// RUNTIME MODEL LOADING
// ═══════════════════════════════════════════════════════════════════════════════

/// Extension name and version.
const EXTENSION_VERSION: &str = env!("CARGO_PKG_VERSION");

/// HuggingFace repository for the default FineType multi-branch model.
const HF_REPO: &str = "meridian-online/finetype-model";

/// Overrides [`PINNED_MODEL_REVISION`] when set to a non-blank revision of
/// [`HF_REPO`]. Unset, the extension downloads from the commit compiled in from
/// `.github/model-revision` rather than `main`.
const MODEL_REVISION_ENV: &str = "FINETYPE_MODEL_REVISION";

/// The repository revision to download: the trimmed value of
/// [`MODEL_REVISION_ENV`], or [`PINNED_MODEL_REVISION`] when it is unset or
/// blank.
fn model_repo(revision: Option<String>) -> hf_hub::Repo {
    let rev = revision
        .map(|r| r.trim().to_string())
        .filter(|r| !r.is_empty())
        .unwrap_or_else(|| PINNED_MODEL_REVISION.to_string());
    hf_hub::Repo::with_revision(HF_REPO.to_string(), hf_hub::RepoType::Model, rev)
}

/// Files required for the multi-branch model.
const MODEL_FILES: &[&str] = &["model.safetensors", "label_map.json", "config.json"];

/// Files required for a Model2Vec encoder directory.
const M2V_FILES: &[&str] = &["tokenizer.json", "model.safetensors"];

/// The model's frozen validation rules. Optional: models published before the
/// snapshot existed lack it, and the model then validates against the
/// extension's compiled-in rules.
const VALIDATION_SNAPSHOT: &str = finetype_core::validator_snapshot::SNAPSHOT_FILE;

/// Shared Model2Vec header encoder subdirectory in [`HF_REPO`].
const HEADER_M2V_DIR: &str = "model2vec";

/// Join a repo-relative path under `dir` (or at the repo root when `dir` is empty).
fn repo_path(dir: &str, relative: &str) -> String {
    if dir.is_empty() {
        relative.to_string()
    } else {
        format!("{dir}/{relative}")
    }
}

/// Minimal view of `config.json` to read `value_embed_model` when fetching a
/// dual-encoder model from HuggingFace Hub.
#[derive(serde::Deserialize)]
struct ValueEmbedConfig {
    #[serde(default)]
    value_embed_model: Option<String>,
}

/// Extract and validate `value_embed_model` from a model's `config.json` bytes.
/// Returns `Ok(None)` for single-encoder models (absent or blank), or an error
/// when the JSON is malformed or names a path outside the model directory.
fn parse_value_embed_model(config_bytes: &[u8]) -> Result<Option<String>, Box<dyn Error>> {
    let cfg: ValueEmbedConfig = serde_json::from_slice(config_bytes)?;
    let Some(raw) = cfg.value_embed_model else {
        return Ok(None);
    };
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    if trimmed.starts_with('/')
        || trimmed.contains('\\')
        || trimmed
            .split('/')
            .any(|seg| seg.is_empty() || seg == "." || seg == "..")
    {
        return Err(format!(
            "config.json value_embed_model {trimmed:?} must be a relative subdirectory inside the model directory"
        )
        .into());
    }
    Ok(Some(trimmed.to_string()))
}

/// Where the extension's model weights came from (or will come from).
#[derive(Debug, Clone, PartialEq, Eq)]
enum ModelSource {
    /// Local directory named by `FINETYPE_MODEL_DIR`.
    Local,
    /// HuggingFace Hub repository at this pinned (or overridden) revision.
    HubRevision(String),
}

/// Model identity and source reported by `finetype_version()`.
#[derive(Debug, Clone, PartialEq, Eq)]
struct ExtensionModelInfo {
    identity: Option<ModelIdentity>,
    source: ModelSource,
}

/// Global column classifier backed by multi-branch model.
/// Initialized on the first classifying call, loaded at runtime from
/// HuggingFace Hub or a local directory.
static COLUMN_CLASSIFIER: OnceLock<ColumnClassifier> = OnceLock::new();

/// Identity of the model actually loaded into [`COLUMN_CLASSIFIER`].
/// Populated once when the classifier loads so `finetype_version()` reports
/// the exact loaded weights without re-reading disk or touching the network.
static LOADED_MODEL_INFO: OnceLock<ExtensionModelInfo> = OnceLock::new();

/// Last un-loaded directory inspected by `finetype_version()`, keyed by path
/// so repeated vector-chunk calls (e.g. `SELECT finetype_version() FROM tbl`)
/// do not re-hash `model.safetensors` on every chunk, while still noticing a
/// changed `FINETYPE_MODEL_DIR` before the model loads.
static INSPECTED_MODEL_CACHE: Mutex<Option<(PathBuf, ModelIdentity)>> = Mutex::new(None);

/// Resolve the model directory: check `FINETYPE_MODEL_DIR` env var first,
/// then fall back to downloading the pinned revision from HuggingFace Hub.
fn resolve_model_dir() -> std::result::Result<(PathBuf, ModelSource), Box<dyn Error>> {
    // 1. Check env var for local path override
    if let Ok(dir) = std::env::var("FINETYPE_MODEL_DIR") {
        let path = PathBuf::from(&dir);
        if path.join("model.safetensors").exists() {
            tracing::info!("Loading FineType model from local path: {}", dir);
            return Ok((path, ModelSource::Local));
        }
        return Err(format!(
            "FINETYPE_MODEL_DIR={} does not contain model.safetensors",
            dir
        )
        .into());
    }

    // 2. Download from HuggingFace Hub (cached after first download)
    let repo = model_repo(std::env::var(MODEL_REVISION_ENV).ok());
    let revision = repo.revision().to_string();
    tracing::info!(
        "Downloading FineType model from HuggingFace Hub: {}/{} at {}",
        HF_REPO,
        PINNED_MODEL_NAME,
        revision
    );
    let api = hf_hub::api::sync::ApiBuilder::from_env().build()?;
    let api = api.repo(repo);

    let dir = fetch_model_files(PINNED_MODEL_NAME, |f| api.get(f))?;
    Ok((dir, ModelSource::HubRevision(revision)))
}

/// Fetch all files for `model_name` from HuggingFace Hub (or a test double):
/// optional validation snapshot, multi-branch weights/labels/config, the shared
/// `model2vec/` header encoder, and any co-located value-branch encoder declared
/// by `config.json`'s `value_embed_model`.
fn fetch_model_files<E>(
    model_name: &str,
    mut get: impl FnMut(&str) -> std::result::Result<PathBuf, E>,
) -> std::result::Result<PathBuf, Box<dyn Error>>
where
    E: std::fmt::Display,
{
    // The optional snapshot goes first. `get` serves a cached file from the
    // cached revision but downloads a miss into the remote's current revision,
    // so fetching the snapshot first makes the required files below resolve to
    // that same revision. When a revision split still happens, it is detected
    // and warned about below.
    let snapshot_rel = repo_path(model_name, VALIDATION_SNAPSHOT);
    let snapshot = fetch_optional_snapshot(&snapshot_rel, |f| get(f));

    let mut model_dir = None;
    let mut config_path = None;
    for filename in MODEL_FILES {
        let rel = repo_path(model_name, filename);
        let path = get(&rel).map_err(|e| format!("Failed to fetch {rel}: {e}"))?;
        if model_dir.is_none() {
            // All files from the same repo directory share this parent.
            model_dir = path.parent().map(|p| p.to_path_buf());
        }
        if *filename == "config.json" {
            config_path = Some(path);
        }
    }

    // Header branch Model2Vec encoder (potion-4M). hf_hub preserves the repo
    // subpath, so `model2vec/*` lands at `<snapshot>/model2vec/`, which
    // MultiBranchClassifier::load resolves as a sibling of `<snapshot>/<model_name>/`.
    for filename in M2V_FILES {
        let rel = repo_path(HEADER_M2V_DIR, filename);
        get(&rel).map_err(|e| format!("Failed to fetch {rel}: {e}"))?;
    }

    // Value branch Model2Vec encoder for dual-encoder models (e.g. potion-8M at
    // `<model_name>/value_model2vec/`). Read `value_embed_model` from the
    // downloaded config.json so single-encoder models fetch nothing extra.
    if let Some(cfg_path) = config_path {
        let config_bytes = std::fs::read(&cfg_path)?;
        if let Some(value_dir) = parse_value_embed_model(&config_bytes)? {
            let value_prefix = repo_path(model_name, &value_dir);
            for filename in M2V_FILES {
                let rel = repo_path(&value_prefix, filename);
                get(&rel).map_err(|e| format!("Failed to fetch {rel}: {e}"))?;
            }
        }
    }

    if let (Some(snapshot), Some(dir)) = (&snapshot, &model_dir) {
        if !snapshot_in_use(snapshot, dir) {
            tracing::warn!(
                "Validation snapshot was fetched into a different model revision and is not \
                 in use; the model validates against the extension's compiled-in rules"
            );
        }
    }

    model_dir.ok_or_else(|| "Failed to determine model cache directory".into())
}

/// Whether the snapshot sits in the model directory, where the loader reads it.
fn snapshot_in_use(snapshot: &std::path::Path, model_dir: &std::path::Path) -> bool {
    snapshot.parent() == Some(model_dir)
}

/// Fetch the model's validation snapshot, if the repo has one. A missing file
/// (404) or any failed fetch means "no snapshot": that is not a load failure, so
/// the model loads against the extension's compiled-in rules as before, and the
/// fallback is logged at `warn` so it is visible.
fn fetch_optional_snapshot<E: std::fmt::Display>(
    snapshot_path: &str,
    get: impl FnOnce(&str) -> std::result::Result<PathBuf, E>,
) -> Option<PathBuf> {
    match get(snapshot_path) {
        Ok(path) => Some(path),
        Err(e) => {
            tracing::warn!(
                "No validation snapshot fetched ({e}); the model validates against the \
                 extension's compiled-in rules"
            );
            None
        }
    }
}

/// Initialize or get the global column classifier backed by multi-branch model.
fn get_column_classifier() -> &'static ColumnClassifier {
    COLUMN_CLASSIFIER.get_or_init(|| {
        let (model_dir, source) =
            resolve_model_dir().expect("Failed to resolve FineType model directory");
        let mb = MultiBranchClassifier::load(&model_dir)
            .expect("Failed to load multi-branch model from resolved directory");
        let _ = LOADED_MODEL_INFO.set(ExtensionModelInfo {
            identity: Some(mb.identity().clone()),
            source,
        });
        let config = ColumnConfig {
            sample_size: 100,
            ..Default::default()
        };
        let mut cc = ColumnClassifier::with_multi_branch(mb, config);
        // Validation-based disambiguation needs the taxonomy with compiled
        // validators — without it the Sharpen stage cannot confirm predicted
        // types and column results collapse toward representation.text.plain_text.
        match Taxonomy::from_yamls(TAXONOMY_YAMLS) {
            Ok(mut taxonomy) => {
                taxonomy.compile_validators();
                taxonomy.compile_locale_validators();
                cc.set_taxonomy(taxonomy);
            }
            Err(e) => tracing::warn!("Failed to build embedded taxonomy: {e}"),
        }
        cc
    })
}

/// Locate a previously downloaded model snapshot in `cache` without touching
/// the network.
fn cached_model_dir_in(cache: &hf_hub::Cache, repo: hf_hub::Repo) -> Option<PathBuf> {
    let weights = cache
        .repo(repo)
        .get(&repo_path(PINNED_MODEL_NAME, "model.safetensors"))?;
    weights.parent().map(|p| p.to_path_buf())
}

fn cached_model_dir(repo: hf_hub::Repo) -> Option<PathBuf> {
    let has_cache_root = ["HF_HOME", "HOME", "USERPROFILE"]
        .iter()
        .any(|k| std::env::var_os(k).is_some_and(|v| !v.is_empty()));
    if !has_cache_root {
        return None;
    }
    cached_model_dir_in(&hf_hub::Cache::from_env(), repo)
}

fn inspect_dir_identity(dir: &Path) -> Option<ModelIdentity> {
    if let Ok(guard) = INSPECTED_MODEL_CACHE.lock() {
        if let Some((cached_dir, cached_id)) = guard.as_ref() {
            if cached_dir == dir {
                return Some(cached_id.clone());
            }
        }
    }
    let identity = ModelIdentity::from_dir(dir).ok()?;
    if let Ok(mut guard) = INSPECTED_MODEL_CACHE.lock() {
        *guard = Some((dir.to_path_buf(), identity.clone()));
    }
    Some(identity)
}

/// Inspect the loaded or configured model without triggering a network
/// download or mutating [`LOADED_MODEL_INFO`].
fn inspect_model_info() -> ExtensionModelInfo {
    if let Some(loaded) = LOADED_MODEL_INFO.get() {
        return loaded.clone();
    }
    if let Ok(dir) = std::env::var("FINETYPE_MODEL_DIR") {
        let identity = inspect_dir_identity(Path::new(&dir));
        return ExtensionModelInfo {
            identity,
            source: ModelSource::Local,
        };
    }
    let repo = model_repo(std::env::var(MODEL_REVISION_ENV).ok());
    let revision = repo.revision().to_string();
    let identity = cached_model_dir(repo).and_then(|dir| inspect_dir_identity(&dir));
    ExtensionModelInfo {
        identity,
        source: ModelSource::HubRevision(revision),
    }
}

fn short_rev(rev: &str) -> &str {
    &rev[..rev.len().min(12)]
}

fn format_version(pkg_version: &str, info: &ExtensionModelInfo) -> String {
    match (&info.identity, &info.source) {
        (Some(id), ModelSource::HubRevision(rev)) => format!(
            "finetype {pkg_version} (model sha256:{}, {} labels, rev {})",
            id.short_hash(),
            id.label_count,
            short_rev(rev)
        ),
        (None, ModelSource::HubRevision(rev)) => {
            format!(
                "finetype {pkg_version} (model rev {}, not loaded)",
                short_rev(rev)
            )
        }
        (Some(id), ModelSource::Local) => format!(
            "finetype {pkg_version} (model sha256:{}, {} labels, local)",
            id.short_hash(),
            id.label_count
        ),
        (None, ModelSource::Local) => {
            format!("finetype {pkg_version} (model local, not loaded)")
        }
    }
}

// ═══════════════════════════════════════════════════════════════════════════════
// SCALAR FUNCTIONS
// ═══════════════════════════════════════════════════════════════════════════════

/// `finetype_version()` — Returns the FineType extension version and model identity.
fn version(call: &mut Call) -> Result<(), String> {
    let info = inspect_model_info();
    let text = format_version(EXTENSION_VERSION, &info);
    let rows = call.rows();
    let mut out = call.result();
    for row in 0..rows {
        out.set_varchar(row, &text)?;
    }
    Ok(())
}

/// `finetype_cast(value VARCHAR) → VARCHAR` — Normalize a value for safe casting.
///
/// Classifies the value, then normalizes it to a canonical form suitable for
/// DuckDB `TRY_CAST()`. Returns NULL for a NULL or empty value, and when the
/// value doesn't validate for its detected type.
///
/// Examples:
/// - `finetype_cast('01/15/2024')` → `'2024-01-15'` (US date → ISO)
/// - `finetype_cast('Yes')` → `'true'` (boolean normalization)
/// - `finetype_cast('550E8400-...')` → `'550e8400-...'` (UUID lowercase)
/// - `finetype_cast('95.5%')` → `'0.955'` (percentage → fraction)
fn cast(call: &mut Call) -> Result<(), String> {
    let classifier = get_column_classifier();
    let values = call.varchar_arg(0)?;
    let mut out = call.result();
    for (row, value) in values.iter().enumerate() {
        let text = match value {
            Some(text) if !text.is_empty() => text,
            _ => {
                out.set_null(row)?;
                continue;
            }
        };
        // Classify single value via column classifier (1-element column)
        match classifier.classify_column(std::slice::from_ref(text)) {
            // Validation failed → NULL
            Ok(result) => {
                out.set_varchar_or_null(row, normalize::normalize(text, &result.label).as_deref())?
            }
            // Classification error → pass through
            Err(_) => out.set_varchar(row, text)?,
        }
    }
    Ok(())
}

/// `finetype_unpack(json VARCHAR) → VARCHAR` — Recursively infer types in JSON.
///
/// Parses a JSON string and classifies each scalar value. Returns annotated JSON
/// where each value is replaced with an object containing:
/// - `value`: the original value
/// - `type`: detected finetype label
/// - `confidence`: classification confidence (0.0 to 1.0)
/// - `duckdb_type`: recommended DuckDB type
///
/// Returns NULL for a NULL or empty value, and for input that is not JSON.
fn unpack(call: &mut Call) -> Result<(), String> {
    let classifier = get_column_classifier();
    let values = call.varchar_arg(0)?;
    let mut out = call.result();
    for (row, value) in values.iter().enumerate() {
        let annotated = match value {
            Some(text) if !text.is_empty() => unpack::unpack_json_column(text, classifier),
            _ => None,
        };
        out.set_varchar_or_null(row, annotated.as_deref())?;
    }
    Ok(())
}

/// `finetype_infer(value VARCHAR) → VARCHAR` — single-value semantic type probe.
///
/// "Profile with sample size 1": classifies each value on its own, with no
/// column context. Strictly weaker than `finetype_profile` over a column sample — a
/// bare UUID, phone, or placeholder email only disambiguates when pooled with
/// its column siblings. Use `finetype_profile(col)` for an accurate answer;
/// reach for `finetype_infer` only to probe a single literal.
fn infer(call: &mut Call) -> Result<(), String> {
    let classifier = get_column_classifier();
    let values = call.varchar_arg(0)?;
    let mut out = call.result();
    for (row, value) in values.iter().enumerate() {
        let Some(text) = value else {
            out.set_null(row)?;
            continue;
        };
        let trimmed = finetype_core::fast_path::trim_sample(text);
        if trimmed.is_empty() {
            out.set_varchar(row, "unknown")?;
            continue;
        }
        // Single-value column (sample size 1): no sibling context.
        let label = match classifier.classify_column(&[trimmed.to_string()]) {
            Ok(result) => result.label,
            Err(_) => "unknown".to_string(),
        };
        out.set_varchar(row, &label)?;
    }
    Ok(())
}

/// The STRUCT `finetype_validate_text` returns, as SQL type text. The field
/// order is part of the signature and is the order `validate_text` writes in.
const VALIDATE_TEXT_RETURNS: &str = r#"STRUCT("valid" BOOLEAN, "constraint" VARCHAR, "message" VARCHAR, "grade" VARCHAR, "note" VARCHAR)"#;

/// `finetype_validate_text(value VARCHAR, schema VARCHAR) → STRUCT{valid, constraint, message, grade, note}`
///
/// Validates a value (or a whole column, one row at a time) against a JSON
/// Schema fragment, returning a STRUCT mirroring the CLI `reject_errors` shape
/// so a report can name which constraint failed:
///   - `valid` BOOLEAN
///   - `constraint` VARCHAR — `pattern` | `min_length` | … | `checksum` | `other` (NULL when valid)
///   - `message` VARCHAR — the human-readable reason for the first failed constraint (NULL when valid)
///   - `grade` VARCHAR — `conforms` | `noted` | `fails` (NULL for a skipped value)
///   - `note` VARCHAR — `<kind>: <detail>` when the grade is `noted`
///
/// Null semantics match `finetype validate`: an empty / `"null"` value is
/// skipped (valid), as is `"NA"` under a number or date `x-finetype-label`, and
/// a NULL / empty / non-object schema means the column
/// carries no constraint (valid). This is the per-cell engine the `finetype_validate`
/// table macro calls under the hood.
fn validate_text(call: &mut Call) -> Result<(), String> {
    let values = call.varchar_arg(0)?;
    let schemas = call.varchar_arg(1)?;
    let mut valid = call.struct_child(0)?;
    let mut constraint = call.struct_child(1)?;
    let mut message = call.struct_child(2)?;
    let mut grade = call.struct_child(3)?;
    let mut note = call.struct_child(4)?;
    let mut validator = validate::ChunkValidator::new();
    for (row, (value, schema)) in values.iter().zip(&schemas).enumerate() {
        let detail = validator.validate(value.as_deref(), schema.as_deref());
        valid.set_bool(row, detail.valid)?;
        constraint.set_varchar_or_null(row, detail.constraint.as_deref())?;
        message.set_varchar_or_null(row, detail.message.as_deref())?;
        grade.set_varchar_or_null(row, detail.grade)?;
        note.set_varchar_or_null(row, detail.note.as_deref())?;
    }
    Ok(())
}

// ═══════════════════════════════════════════════════════════════════════════════
// TABLE MACROS
// ═══════════════════════════════════════════════════════════════════════════════

/// `finetype_validate(tbl, schema) → TABLE` — the body of a table macro, not a
/// Rust table function: a table function cannot read another table of the
/// database it runs in, and a macro expands into SQL that DuckDB executes with
/// full table access via `query_table(tbl)`.
///
/// It melts every column to VARCHAR with a name-free `COLUMNS(*)::VARCHAR`
/// UNPIVOT, joins each column to its `$.properties.<col>` subschema, and returns
/// a per-column report `{column_name, total, rejects, sample_message}`.
///
/// The one `schema` argument auto-detects its three forms: an inline JSON
/// literal (`trim(schema) LIKE '{%'`), a `getvariable()` reference (resolves to
/// inline JSON before the macro sees it), or a file path (read via `read_text`).
/// `CASE` short-circuits, so the inline branch never touches the filesystem.
///
/// `NA` counts as missing where `finetype validate` counts it so. The per-value
/// check skips it under a number or date label; `plain_numbers` covers the
/// other half of the rule (`finetype_core::missing::is_plain_number` for every
/// other value in the column), which no single value can show.
///
/// Nested columns are guarded (Precision Principle): `typeof(COLUMNS(*))` flags
/// STRUCT / TUPLE / LIST / MAP / UNION / ARRAY / VARIANT columns, which are
/// surfaced as an explicit skip row ("unnest / to_json / extract before
/// validating") instead of being silently FALSE-rejected on their flattened
/// display text.
const VALIDATE_BODY: &str = r#"WITH
  resolved(s) AS (
    SELECT CASE WHEN trim(schema) LIKE '{%' THEN schema
                ELSE (SELECT content FROM read_text(schema)) END
  ),
  types AS (
    SELECT col AS column_name, ty AS column_type,
           (ty LIKE 'STRUCT%' OR ty LIKE 'TUPLE%' OR ty LIKE 'MAP%'
            OR ty LIKE 'UNION%' OR ty LIKE '%]' OR ty = 'VARIANT') AS nested
    FROM (SELECT typeof(COLUMNS(*)) FROM query_table(tbl) LIMIT 1)
    UNPIVOT (ty FOR col IN (COLUMNS(*)))
  ),
  melted AS (
    SELECT col AS column_name, val
    FROM (SELECT COLUMNS(*)::VARCHAR FROM query_table(tbl))
    UNPIVOT (val FOR col IN (COLUMNS(*)))
  ),
  checked AS (
    SELECT m.column_name, trim(m.val, E' \t\r\n') AS cell,
           finetype_validate_text(m.val,
             json_extract((SELECT s FROM resolved), '$."properties"."' || m.column_name || '"')::VARCHAR) AS detail
    FROM melted m JOIN types tp USING (column_name)
    WHERE NOT tp.nested
  ),
  counted AS (
    SELECT column_name,
           count(*)::BIGINT AS total,
           count(*) FILTER (WHERE NOT detail.valid AND cell <> 'NA')::BIGINT AS rejects,
           count(*) FILTER (WHERE NOT detail.valid AND cell = 'NA')::BIGINT AS na_rejects,
           any_value(detail.message) FILTER (WHERE NOT detail.valid AND cell <> 'NA') AS message,
           any_value(detail.message) FILTER (WHERE NOT detail.valid AND cell = 'NA') AS na_message,
           coalesce(bool_and(regexp_full_match(cell, '[+-]?([0-9]+[.]?[0-9]*|[.][0-9]+)([eE][+-]?[0-9]+)?')
                             AND coalesce(isfinite(TRY_CAST(cell AS DOUBLE)), false))
                      FILTER (WHERE cell NOT IN ('', 'NA') AND lower(cell) <> 'null'), false) AS plain_numbers
    FROM checked
    GROUP BY column_name
  ),
  scalar_report AS (
    SELECT column_name, total,
           rejects + CASE WHEN plain_numbers THEN 0 ELSE na_rejects END AS rejects,
           coalesce(message, CASE WHEN plain_numbers THEN NULL ELSE na_message END) AS sample_message
    FROM counted
  ),
  nested_report AS (
    SELECT tp.column_name, NULL::BIGINT AS total, NULL::BIGINT AS rejects,
           'nested ' || tp.column_type || ' column — unnest / to_json / extract before validating' AS sample_message
    FROM types tp WHERE tp.nested
  )
  SELECT * FROM scalar_report
  UNION ALL
  SELECT * FROM nested_report
  ORDER BY column_name
"#;

/// `finetype_profile(tbl) → TABLE{column_name, type, confidence, duckdb_type}` — the
/// table-in form of profile, symmetric with `finetype_validate(tbl, schema)`. Mirrors
/// the CLI `profile`: one row per top-level column with its semantic type.
///
/// A table macro, so it reads the table through `query_table(tbl)`, which a
/// Rust table function cannot. Nested containers (`STRUCT`, `TUPLE`, `LIST`,
/// `ARRAY`, `MAP`, `UNION`, `VARIANT`) and direct-mapped native scalar types
/// (`DATE`, `TIME*`, `TIMESTAMP*`, `INTERVAL`, `UUID`, `BOOLEAN`, `GEOMETRY`,
/// `BLOB`, `BIT`, `"NULL"`) are short-circuited directly from `typeof(COLUMNS(*))`
/// to match single-column `finetype_profile(col)` without text-casting them.
///
/// Model-classified columns (`VARCHAR`, `JSON`, `ENUM`, numeric types) are
/// melted (`COLUMNS(*)::VARCHAR` + `UNPIVOT`) over `USING SAMPLE 100 ROWS` and
/// grouped by column name, feeding each group's values plus the column name as
/// header hint to the `finetype_profile` aggregate. `LEFT JOIN`ing `profiled`
/// back onto `types` ensures that an all-NULL model-classified column on a
/// non-empty table does not vanish (`JSON` falls back to
/// `('container.object.json', 1.0, 'JSON')`; all other model-classified columns
/// fall back to `('unknown', 0.0, tp.column_type)`). A 0-row table produces 0
/// rows because `types` reads `LIMIT 1`.
const PROFILE_BODY: &str = r#"WITH
  types AS (
    SELECT col AS column_name,
           ty AS column_type,
           (ty LIKE 'STRUCT%' OR ty LIKE 'TUPLE%' OR ty LIKE 'MAP%'
            OR ty LIKE 'UNION%' OR ty LIKE '%]' OR ty = 'VARIANT'
            OR ty LIKE 'GEOMETRY%'
            OR ty IN (
              'DATE', 'TIME', 'TIME_NS', 'TIMETZ', 'TIME WITH TIME ZONE',
              'TIMESTAMP', 'TIMESTAMP_S', 'TIMESTAMP_MS', 'TIMESTAMP_NS',
              'TIMESTAMPTZ', 'TIMESTAMP WITH TIME ZONE', 'TIMESTAMP_TZ_NS',
              'INTERVAL', 'UUID', 'BOOLEAN', 'BLOB', 'BIT', '"NULL"'
            )) AS short_circuit,
           CASE
             WHEN ty LIKE '%]' THEN 'container.array.list'
             WHEN ty LIKE 'STRUCT%' OR ty LIKE 'TUPLE%' THEN 'container.object.struct'
             WHEN ty LIKE 'MAP%' THEN 'container.key_value.map'
             WHEN ty LIKE 'UNION%' THEN 'container.object.union'
             WHEN ty = 'VARIANT' THEN 'container.object.variant'
             WHEN ty LIKE 'GEOMETRY%' THEN 'geography.format.geometry'
             WHEN ty = 'DATE' THEN 'datetime.date.iso'
             WHEN ty IN ('TIME', 'TIMETZ', 'TIME WITH TIME ZONE') THEN 'datetime.time.hms_24h'
             WHEN ty = 'TIME_NS' THEN 'datetime.time.iso'
             WHEN ty IN ('TIMESTAMP', 'TIMESTAMP_S') THEN 'datetime.timestamp.sql_standard'
             WHEN ty = 'TIMESTAMP_MS' THEN 'datetime.timestamp.sql_milliseconds'
             WHEN ty = 'TIMESTAMP_NS' THEN 'datetime.timestamp.sql_microseconds'
             WHEN ty IN ('TIMESTAMPTZ', 'TIMESTAMP WITH TIME ZONE', 'TIMESTAMP_TZ_NS') THEN 'datetime.timestamp.pg_short_offset'
             WHEN ty = 'INTERVAL' THEN 'datetime.duration.iso_8601'
             WHEN ty = 'UUID' THEN 'representation.identifier.uuid'
             WHEN ty = 'BOOLEAN' THEN 'representation.boolean.terms'
             ELSE 'unknown'
           END AS direct_type,
           CASE
             WHEN ty IN ('BLOB', 'BIT', '"NULL"') THEN 0.0::DOUBLE
             ELSE 1.0::DOUBLE
           END AS direct_confidence,
           CASE
             WHEN ty = '"NULL"' THEN 'VARCHAR'
             ELSE ty
           END AS direct_duckdb_type
    FROM (SELECT typeof(COLUMNS(*)) FROM query_table(tbl) LIMIT 1)
    UNPIVOT (ty FOR col IN (COLUMNS(*)))
  ),
  melted AS (
    SELECT col AS column_name, val
    FROM (
      SELECT CASE
               WHEN typeof(COLUMNS(*)) LIKE 'STRUCT%' OR typeof(COLUMNS(*)) LIKE 'TUPLE%'
                 OR typeof(COLUMNS(*)) LIKE 'MAP%' OR typeof(COLUMNS(*)) LIKE 'UNION%'
                 OR typeof(COLUMNS(*)) LIKE '%]' OR typeof(COLUMNS(*)) = 'VARIANT'
                 OR typeof(COLUMNS(*)) LIKE 'GEOMETRY%'
                 OR typeof(COLUMNS(*)) IN (
                   'DATE', 'TIME', 'TIME_NS', 'TIMETZ', 'TIME WITH TIME ZONE',
                   'TIMESTAMP', 'TIMESTAMP_S', 'TIMESTAMP_MS', 'TIMESTAMP_NS',
                   'TIMESTAMPTZ', 'TIMESTAMP WITH TIME ZONE', 'TIMESTAMP_TZ_NS',
                   'INTERVAL', 'UUID', 'BOOLEAN', 'BLOB', 'BIT', '"NULL"'
                 )
               THEN NULL::VARCHAR
               ELSE COLUMNS(*)::VARCHAR
             END
      FROM query_table(tbl) USING SAMPLE 100 ROWS
    )
    UNPIVOT (val FOR col IN (COLUMNS(*)))
  ),
  profiled AS (
    SELECT m.column_name, finetype_profile(m.val, m.column_name) AS p
    FROM melted m JOIN types tp USING (column_name)
    WHERE NOT tp.short_circuit
    GROUP BY m.column_name
  )
  SELECT tp.column_name,
         COALESCE(pr.p.type, CASE WHEN tp.column_type = 'JSON' THEN 'container.object.json' ELSE 'unknown' END) AS type,
         COALESCE(pr.p.confidence, CASE WHEN tp.column_type = 'JSON' THEN 1.0::DOUBLE ELSE 0.0::DOUBLE END) AS confidence,
         COALESCE(pr.p.duckdb_type, tp.column_type) AS duckdb_type
  FROM types tp
  LEFT JOIN profiled pr USING (column_name)
  WHERE NOT tp.short_circuit
  UNION ALL
  SELECT tp.column_name,
         tp.direct_type AS type,
         tp.direct_confidence AS confidence,
         tp.direct_duckdb_type AS duckdb_type
  FROM types tp
  WHERE tp.short_circuit
  ORDER BY column_name
"#;

/// `finetype_package_labels(path) → TABLE{resource, field, label, nominated}` —
/// the labels a Frictionless `datapackage.json` records, one row per field of
/// every resource in descriptor order. `label` is the field's
/// `x-finetype-label` (NULL when it has none); `nominated` is whether it carries
/// `x-finetype-nominated: true`, the marker `profile --nominations` writes for a
/// declared label. A query joins it to classify only the columns nobody has
/// decided yet.
///
/// It is a table macro rather than an argument on the `finetype_profile`
/// aggregate, because an aggregate runs per column: a path argument there would
/// read the file once per column and still run the classifier on a column whose
/// answer is already known.
///
/// It reads through `read_text`, as `finetype_validate` reads its schema, so
/// DuckDB's own file access applies: `enable_external_access`,
/// `allowed_directories`, and remote paths when `httpfs` is loaded. A Rust table
/// function reading with `std::fs` would bypass all three. `read_text` treats
/// the path as a glob, so a path that matches no file returns no rows; the macro
/// makes that an error, since an empty result would read as "nothing accepted"
/// and send every column back to the classifier. For the same reason a
/// malformed `x-finetype-label` or `x-finetype-nominated` is an error, not
/// absent. A resource whose `schema` is a path to a separate file is an error
/// too: a macro cannot open a second file named inside the first.
///
/// The checks run over the whole document before any row is produced, and the
/// rows are read from the checked document. An `error()` placed in an output
/// column's own expression would be dropped by DuckDB whenever a query does not
/// read that column, so `SELECT field ... WHERE nominated` would pass a
/// malformed label unreported.
const PACKAGE_LABELS_BODY: &str = r#"WITH
  raw AS (
    SELECT CASE WHEN n = 0 THEN error('finetype_package_labels: no file matches ' || path)
                WHEN n > 1 THEN error('finetype_package_labels: ' || path || ' matches '
                                      || n || ' files; give the path of one datapackage.json')
                WHEN json_type(j, '$.resources') = 'ARRAY' THEN j
                ELSE error('finetype_package_labels: ' || path
                           || ' has no "resources" array, so it is not a Data Package') END AS j
    FROM (SELECT count(*) AS n, any_value(content)::JSON AS j FROM read_text(path))
  ),
  -- Every resource and field of the document, each with what is wrong with it.
  raw_resources AS (
    SELECT ri, r, 'resource ' || coalesce(json_extract_string(r, '$.name'), ri::VARCHAR) AS place
    FROM (SELECT ri, json_extract(j, '$.resources[' || ri || ']') AS r
          FROM (SELECT j, unnest(range(json_array_length(j, '$.resources')::BIGINT)) AS ri FROM raw))
  ),
  raw_fields AS (
    SELECT ri, fi, place, json_extract(r, '$.schema.fields[' || fi || ']') AS f
    FROM (SELECT ri, r, place,
                 unnest(range(CASE WHEN json_type(r, '$.schema.fields') = 'ARRAY'
                                   THEN json_array_length(r, '$.schema.fields')::BIGINT
                                   ELSE 0 END)) AS fi
          FROM raw_resources)
  ),
  problems AS (
    SELECT ri, -1 AS fi, place || CASE
        WHEN coalesce(json_type(r, '$.name'), 'NULL') NOT IN ('NULL', 'VARCHAR')
          THEN ' has a "name" that is not a string'
        WHEN json_type(r, '$.schema') = 'VARCHAR'
          THEN ' gives its schema as a path (' || json_extract_string(r, '$.schema')
               || '), which is not followed; inline the schema in the package'
        WHEN coalesce(json_type(r, '$.schema'), 'NULL') NOT IN ('NULL', 'OBJECT')
          THEN ' has a schema that is not an object'
        WHEN json_type(r, '$.schema') = 'OBJECT'
             AND coalesce(json_type(r, '$.schema.fields'), 'NULL') <> 'ARRAY'
          THEN ' has a schema with no "fields" array'
      END AS problem
    FROM raw_resources
    UNION ALL
    SELECT ri, fi, place || CASE
        WHEN coalesce(json_type(f, '$.name'), 'NULL') <> 'VARCHAR'
          THEN ': field ' || fi || ' has no string "name"'
        WHEN coalesce(json_type(f, '$."x-finetype-label"'), 'NULL') NOT IN ('NULL', 'VARCHAR')
          THEN ': field ' || json_extract_string(f, '$.name')
               || ' has an "x-finetype-label" that is not a string'
        WHEN coalesce(json_type(f, '$."x-finetype-nominated"'), 'NULL') NOT IN ('NULL', 'BOOLEAN')
          THEN ': field ' || json_extract_string(f, '$.name')
               || ' has an "x-finetype-nominated" that is not true or false'
      END
    FROM raw_fields
  ),
  -- The rows below are read from this document, not from raw, so no query can
  -- return a row without the whole document having been checked.
  checked AS (
    SELECT CASE WHEN p IS NULL THEN j ELSE error('finetype_package_labels: ' || p) END AS j
    FROM raw,
         (SELECT (list(problem ORDER BY ri, fi) FILTER (WHERE problem IS NOT NULL))[1] AS p
          FROM problems)
  ),
  resources AS (
    SELECT ri, json_extract(j, '$.resources[' || ri || ']') AS r
    FROM (SELECT j, unnest(range(json_array_length(j, '$.resources')::BIGINT)) AS ri FROM checked)
  ),
  fields AS (
    SELECT ri, fi, json_extract_string(r, '$.name') AS resource,
           json_extract(r, '$.schema.fields[' || fi || ']') AS f
    FROM (SELECT ri, r, unnest(range(coalesce(json_array_length(r, '$.schema.fields'), 0)::BIGINT)) AS fi
          FROM resources)
  )
SELECT resource,
       json_extract_string(f, '$.name') AS field,
       json_extract_string(f, '$."x-finetype-label"') AS label,
       coalesce(json_extract_string(f, '$."x-finetype-nominated"')::BOOLEAN, false) AS nominated
FROM fields
ORDER BY ri, fi
"#;
// ═══════════════════════════════════════════════════════════════════════════════
// WHAT duckdb_functions() SAYS
// ═══════════════════════════════════════════════════════════════════════════════

/// What `duckdb_functions()` reports for one function besides its signature:
/// its description, one example and one category.
pub(crate) struct FunctionDocs {
    pub name: &'static str,
    /// `duckdb_functions().function_type`: `scalar`, `aggregate` or
    /// `table_macro`. Part of the key, because `finetype_profile` is both an
    /// aggregate and a table macro.
    pub kind: &'static str,
    /// The deprecated `ft_` name the function also answers to.
    pub alias: Option<&'static str>,
    pub description: &'static str,
    pub example: &'static str,
    pub category: &'static str,
}

/// The one place the catalog's text is written. Registration reads it, and
/// `scripts/check_duckdb_catalog.py` compares the loaded catalog with it.
/// Each entry is plain literals, so that script can parse it.
///
/// An example is a bare expression for a scalar or an aggregate, and a whole
/// `SELECT * FROM ...` statement for a table macro.
/// `scripts/check_sql_examples.py` runs every one against a `people(email)`
/// table. Every function has the one category, `finetype`, so
/// `list_contains(categories, 'finetype')` finds the extension's functions.
pub(crate) const DOCS: [FunctionDocs; 10] = [
    FunctionDocs {
        name: "finetype_version",
        kind: "scalar",
        alias: Some("ft_version"),
        description: "Returns the extension's name and version, and the model identity (weights SHA-256, label count and source or pinned revision), such as 'finetype 0.6.72 (model sha256:fe0a65a85088, 244 labels, rev 9ae2112f37e4)'.",
        example: "finetype_version()",
        category: "finetype",
    },
    FunctionDocs {
        name: "finetype_infer",
        kind: "scalar",
        alias: Some("ft_infer"),
        description: "Returns the semantic type label of one value classified on its own, such as datetime.date.iso; finetype_profile over a column is more accurate, because it pools the column's values.",
        example: "finetype_infer('2024-01-15')",
        category: "finetype",
    },
    FunctionDocs {
        name: "finetype_validate_text",
        kind: "scalar",
        alias: Some("ft_validate_text"),
        description: "Checks one value against a JSON Schema fragment and returns whether it is valid, which constraint failed, the message, and a grade of conforms, noted or fails.",
        example: r#"finetype_validate_text('abc', '{"type": "string", "pattern": "^[0-9]+$"}')"#,
        category: "finetype",
    },
    FunctionDocs {
        name: "finetype_cast",
        kind: "scalar",
        alias: Some("ft_cast"),
        description: "Returns value rewritten in the form TRY_CAST accepts for its detected type (a date as ISO, a boolean as true or false, a percentage as a fraction), or NULL when it does not validate as that type.",
        example: "finetype_cast('01/15/2024')",
        category: "finetype",
    },
    FunctionDocs {
        name: "finetype_unpack",
        kind: "scalar",
        alias: Some("ft_unpack"),
        description: "Returns json with every scalar inside it replaced by an object giving its value, semantic type, confidence and recommended DuckDB type, or NULL when json is not valid JSON.",
        example: r#"finetype_unpack('{"joined": "2024-01-15"}')"#,
        category: "finetype",
    },
    FunctionDocs {
        name: "finetype_profile",
        kind: "aggregate",
        alias: Some("ft_profile"),
        description: "Classifies a column of any DuckDB type natively without casting containers to text and returns its semantic type, confidence and DuckDB type; the optional header is the column's name, used as a hint.",
        example: "finetype_profile(email)",
        category: "finetype",
    },
    FunctionDocs {
        name: "finetype_detail",
        kind: "aggregate",
        alias: Some("ft_detail"),
        description: "Explains the verdict finetype_profile gives over the same rows, as a JSON string with the type, confidence, DuckDB type, sample count, votes, disambiguation rule, and recursive nested types for STRUCT, LIST, ARRAY, MAP and UNION columns.",
        example: "finetype_detail(email)",
        category: "finetype",
    },
    FunctionDocs {
        name: "finetype_profile",
        kind: "table_macro",
        alias: Some("ft_profile"),
        description: "Returns one row for each column of the table named by tbl, with its semantic type, confidence and recommended DuckDB type, classified from a sample of 100 rows.",
        example: "SELECT * FROM finetype_profile('people')",
        category: "finetype",
    },
    FunctionDocs {
        name: "finetype_validate",
        kind: "table_macro",
        alias: Some("ft_validate"),
        description: "Validates each column of the table named by tbl against the JSON Schema in schema, given inline or as a file path, and returns one row per column with its row count, reject count and a sample message.",
        example: r#"SELECT * FROM finetype_validate('people', '{"properties": {"email": {"type": "string", "minLength": 3}}}')"#,
        category: "finetype",
    },
    FunctionDocs {
        name: "finetype_package_labels",
        kind: "table_macro",
        alias: None,
        description: "Returns one row for each field of the Frictionless datapackage.json at path, with its x-finetype-label and whether the label was nominated.",
        example: "SELECT * FROM finetype_package_labels('datapackage.json')",
        category: "finetype",
    },
];

/// The description an alias carries: that it is a deprecated alias of its twin.
/// The twin's entry says what the function does.
fn alias_description(entry: &FunctionDocs) -> String {
    format!("Deprecated alias of {}.", entry.name)
}

/// The example an alias carries: its twin's, written with the `ft_` names.
fn alias_example(entry: &FunctionDocs) -> String {
    entry.example.replace("finetype_", "ft_")
}

/// Calls `register` once for each name the `(name, kind)` entry of [`DOCS`] is
/// registered under: the `finetype_` name with the entry's docs, then the
/// deprecated `ft_` alias, if it has one, with the alias's.
pub(crate) fn for_each_name(
    name: &str,
    kind: &str,
    mut register: impl FnMut(&str, Docs) -> Result<(), String>,
) -> Result<(), String> {
    let entry = DOCS
        .iter()
        .find(|entry| entry.name == name && entry.kind == kind)
        .ok_or_else(|| format!("the {kind} {name} has no entry in DOCS"))?;
    register(
        entry.name,
        Docs {
            description: entry.description,
            example: entry.example,
            category: entry.category,
        },
    )?;
    if let Some(alias) = entry.alias {
        register(
            alias,
            Docs {
                description: &alias_description(entry),
                example: &alias_example(entry),
                category: entry.category,
            },
        )?;
    }
    Ok(())
}

// ═══════════════════════════════════════════════════════════════════════════════
// EXTENSION ENTRYPOINT
// ═══════════════════════════════════════════════════════════════════════════════

/// The exact DuckDB release this artifact is built for and declares in its
/// footer. The v2 C API is unstable, so DuckDB loads the artifact on this
/// release only.
pub const MIN_DUCKDB_VERSION: &str = "v2.0.1";

/// The footer's DuckDB version and the API table `init` requests name the same
/// release, or the build fails.
const _: () = assert!(
    bytes_equal(
        MIN_DUCKDB_VERSION.as_bytes(),
        finetype_duckdb_sys::API_VERSION.to_bytes()
    ),
    "MIN_DUCKDB_VERSION and finetype_duckdb_sys::API_VERSION disagree"
);

const fn bytes_equal(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut i = 0;
    while i < a.len() {
        if a[i] != b[i] {
            return false;
        }
        i += 1;
    }
    true
}

const VALUE: Parameter = Parameter::required("value", "VARCHAR");
const JSON: Parameter = Parameter::required("json", "VARCHAR");
const SCHEMA: Parameter = Parameter::required("schema", "VARCHAR");

/// Registers the whole surface: each function under its `finetype_` name and
/// under its deprecated `ft_` alias.
fn register_all(registrar: &Registrar) -> Result<(), String> {
    let scalars: [(&str, &[Parameter], &str, capi::Exec); 5] = [
        ("finetype_version", &[], "VARCHAR", version),
        ("finetype_infer", &[VALUE], "VARCHAR", infer),
        (
            "finetype_validate_text",
            &[VALUE, SCHEMA],
            VALIDATE_TEXT_RETURNS,
            validate_text,
        ),
        ("finetype_cast", &[VALUE], "VARCHAR", cast),
        ("finetype_unpack", &[JSON], "VARCHAR", unpack),
    ];
    for (name, parameters, returns, exec) in scalars {
        for_each_name(name, "scalar", |name, docs| {
            ScalarFunction {
                name,
                parameters,
                returns,
                docs,
                exec,
            }
            .register(registrar)
        })?;
    }

    // finetype_profile and finetype_detail. An aggregate cannot take a name a
    // scalar already holds, which is why finetype_profile is not a scalar over
    // LIST; a table macro of the same name is fine.
    profile_agg::register(registrar)?;

    // The table macros. The ft_ alias of each is the same body under the other
    // name, so it calls the finetype_ scalar and aggregate inside.
    // finetype_package_labels is new after the ft_ surface, so its DOCS entry
    // has no alias.
    let macros: [(&str, &[&str], &str); 3] = [
        ("finetype_validate", &["tbl", "schema"], VALIDATE_BODY),
        ("finetype_profile", &["tbl"], PROFILE_BODY),
        ("finetype_package_labels", &["path"], PACKAGE_LABELS_BODY),
    ];
    for (name, parameters, body) in macros {
        for_each_name(name, "table_macro", |name, docs| {
            TableMacro {
                name,
                parameters,
                body: body.trim_end(),
                docs,
            }
            .register(registrar)
        })?;
    }
    Ok(())
}

/// The symbol DuckDB calls when loading the extension. Its name is what makes
/// the artifact loadable as `finetype.duckdb_extension`.
///
/// If `get_api` returns NULL the load has already failed and DuckDB knows why,
/// so this returns without touching the error slot. Any other failure, or a
/// panic, is written into the slot, which DuckDB owns.
///
/// # Safety
///
/// Called by DuckDB at load with a live `duckdb_v2_extension_input`.
#[no_mangle]
pub unsafe extern "C" fn finetype_init_c_api_v2(input: *mut duckdb_v2_extension_input) {
    let result = guard(AssertUnwindSafe(|| {
        // SAFETY: DuckDB passes a live input to the entrypoint.
        if !unsafe { finetype_duckdb_sys::init(input) } {
            return Ok(());
        }
        // SAFETY: `input` is live, `init` succeeded on it, and the registrar
        // is dropped at the end of this closure, before the entrypoint returns.
        let registrar = unsafe { Registrar::from_input(input) }?;
        register_all(&registrar)
    }));
    if let Err(message) = result {
        // SAFETY: `input` is live and its `err` is the slot DuckDB gave this
        // load. `report` calls `api()`, which panics if `init` never stored a
        // table, so it is guarded; then there is nothing left to report with.
        let _ = std::panic::catch_unwind(AssertUnwindSafe(|| unsafe {
            capi::report((*input).err, &message)
        }));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Load-time pinning is covered by the model crate's loader tests.
    #[test]
    fn snapshot_fetch_returns_path_when_present() {
        let dir = PathBuf::from("/cache/model");
        let got = fetch_optional_snapshot("m2v8m-s43/validation_snapshot.json", |f| {
            assert_eq!(f, "m2v8m-s43/validation_snapshot.json");
            Ok::<_, String>(dir.join(f))
        });
        assert_eq!(got, Some(dir.join("m2v8m-s43/validation_snapshot.json")));
    }

    #[test]
    fn missing_snapshot_does_not_fail_the_load() {
        let got = fetch_optional_snapshot("m2v8m-s43/validation_snapshot.json", |_| {
            Err::<PathBuf, _>("404 Not Found".to_string())
        });
        assert_eq!(got, None);
    }

    #[test]
    fn pinned_model_name_is_a_single_directory_name() {
        assert!(!PINNED_MODEL_NAME.is_empty());
        assert!(!PINNED_MODEL_NAME.contains('/'));
        assert!(!PINNED_MODEL_NAME.contains('\\'));
        assert_ne!(PINNED_MODEL_NAME, ".");
        assert_ne!(PINNED_MODEL_NAME, "..");
    }

    #[test]
    fn parse_value_embed_model_accepts_relative_and_rejects_escape() {
        assert_eq!(parse_value_embed_model(b"{}").unwrap(), None);
        assert_eq!(
            parse_value_embed_model(br#"{"value_embed_model": null}"#).unwrap(),
            None
        );
        assert_eq!(
            parse_value_embed_model(br#"{"value_embed_model": "  "}"#).unwrap(),
            None
        );
        assert_eq!(
            parse_value_embed_model(br#"{"value_embed_model": "value_model2vec"}"#).unwrap(),
            Some("value_model2vec".to_string())
        );
        assert!(parse_value_embed_model(br#"{"value_embed_model": "../other"}"#).is_err());
        assert!(parse_value_embed_model(br#"{"value_embed_model": "/etc/passwd"}"#).is_err());
        assert!(parse_value_embed_model(br#"{"value_embed_model": "a\\b"}"#).is_err());
    }

    #[test]
    fn fetch_model_files_downloads_both_encoders_for_dual_encoder_config() {
        let tmp = tempfile::tempdir().unwrap();
        let snap = tmp.path();
        let mut requested = Vec::new();

        let dir = fetch_model_files("m2v8m-s43", |rel| {
            requested.push(rel.to_string());
            let dest = snap.join(rel);
            std::fs::create_dir_all(dest.parent().unwrap()).unwrap();
            let content: &[u8] = if rel == "m2v8m-s43/config.json" {
                br#"{"value_embed_model": "value_model2vec"}"#
            } else {
                b"stub"
            };
            std::fs::write(&dest, content).unwrap();
            Ok::<_, String>(dest)
        })
        .unwrap();

        assert_eq!(dir, snap.join("m2v8m-s43"));
        assert_eq!(
            requested,
            vec![
                "m2v8m-s43/validation_snapshot.json",
                "m2v8m-s43/model.safetensors",
                "m2v8m-s43/label_map.json",
                "m2v8m-s43/config.json",
                "model2vec/tokenizer.json",
                "model2vec/model.safetensors",
                "m2v8m-s43/value_model2vec/tokenizer.json",
                "m2v8m-s43/value_model2vec/model.safetensors",
            ]
        );
    }

    #[test]
    fn fetch_model_files_skips_value_encoder_for_single_encoder_config() {
        let tmp = tempfile::tempdir().unwrap();
        let snap = tmp.path();
        let mut requested = Vec::new();

        let dir = fetch_model_files("sherlock-v19-relu-s42", |rel| {
            requested.push(rel.to_string());
            if rel.ends_with(VALIDATION_SNAPSHOT) {
                return Err("404 Not Found".to_string());
            }
            let dest = snap.join(rel);
            std::fs::create_dir_all(dest.parent().unwrap()).unwrap();
            let content: &[u8] = if rel.ends_with("config.json") {
                br#"{"n_classes": 240}"#
            } else {
                b"stub"
            };
            std::fs::write(&dest, content).unwrap();
            Ok(dest)
        })
        .unwrap();

        assert_eq!(dir, snap.join("sherlock-v19-relu-s42"));
        assert_eq!(
            requested,
            vec![
                "sherlock-v19-relu-s42/validation_snapshot.json",
                "sherlock-v19-relu-s42/model.safetensors",
                "sherlock-v19-relu-s42/label_map.json",
                "sherlock-v19-relu-s42/config.json",
                "model2vec/tokenizer.json",
                "model2vec/model.safetensors",
            ]
        );
    }

    #[test]
    fn a_named_revision_overrides_the_pinned_commit() {
        let sha = "0123456789abcdef0123456789abcdef01234567";
        assert_eq!(model_repo(Some(format!(" {sha}\n"))).revision(), sha);
    }

    #[test]
    fn an_unset_or_blank_revision_uses_the_pinned_commit() {
        assert_eq!(PINNED_MODEL_REVISION.len(), 40);
        assert!(PINNED_MODEL_REVISION
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)));
        assert_ne!(PINNED_MODEL_REVISION, "main");
        assert_eq!(model_repo(None).revision(), PINNED_MODEL_REVISION);
        assert_eq!(
            model_repo(Some("  ".to_string())).revision(),
            PINNED_MODEL_REVISION
        );
    }

    #[test]
    fn format_version_reports_model_identity_and_source() {
        let id = ModelIdentity::from_bytes(b"weights", br#"["a.b.c", "d.e.f"]"#).unwrap();
        let rev = "9ae2112f37e4e949605ac18dccb002c935417406".to_string();

        assert_eq!(
            format_version(
                "0.6.69",
                &ExtensionModelInfo {
                    identity: Some(id.clone()),
                    source: ModelSource::HubRevision(rev.clone()),
                }
            ),
            format!(
                "finetype 0.6.69 (model sha256:{}, 2 labels, rev 9ae2112f37e4)",
                id.short_hash()
            )
        );
        assert_eq!(
            format_version(
                "0.6.69",
                &ExtensionModelInfo {
                    identity: None,
                    source: ModelSource::HubRevision(rev),
                }
            ),
            "finetype 0.6.69 (model rev 9ae2112f37e4, not loaded)"
        );
        assert_eq!(
            format_version(
                "0.6.69",
                &ExtensionModelInfo {
                    identity: Some(id.clone()),
                    source: ModelSource::Local,
                }
            ),
            format!(
                "finetype 0.6.69 (model sha256:{}, 2 labels, local)",
                id.short_hash()
            )
        );
        assert_eq!(
            format_version(
                "0.6.69",
                &ExtensionModelInfo {
                    identity: None,
                    source: ModelSource::Local,
                }
            ),
            "finetype 0.6.69 (model local, not loaded)"
        );
    }

    #[test]
    fn cached_model_dir_reads_local_hf_cache_offline() {
        let tmp = tempfile::tempdir().unwrap();
        let cache = hf_hub::Cache::new(tmp.path().to_path_buf());
        let repo = model_repo(None);
        let rev = repo.revision().to_string();

        assert_eq!(cached_model_dir_in(&cache, repo.clone()), None);

        let repo_dir = tmp.path().join("models--meridian-online--finetype-model");
        std::fs::create_dir_all(repo_dir.join("refs")).unwrap();
        std::fs::write(repo_dir.join("refs").join(&rev), &rev).unwrap();
        let snap = repo_dir.join("snapshots").join(&rev);
        std::fs::create_dir_all(&snap).unwrap();

        // A stray root-level model from an older single-encoder extension at the
        // same revision must not be mistaken for the active pinned model.
        std::fs::write(snap.join("model.safetensors"), b"old-root-weights").unwrap();
        std::fs::write(snap.join("label_map.json"), br#"["old.a.b"]"#).unwrap();
        assert_eq!(cached_model_dir_in(&cache, repo.clone()), None);

        let model_snap = snap.join(PINNED_MODEL_NAME);
        std::fs::create_dir_all(&model_snap).unwrap();
        std::fs::write(model_snap.join("model.safetensors"), b"cached-weights").unwrap();
        std::fs::write(model_snap.join("label_map.json"), br#"["a.b.c", "d.e.f"]"#).unwrap();

        let found = cached_model_dir_in(&cache, repo).expect("expected cached snapshot dir");
        assert_eq!(found, model_snap);
        let id = ModelIdentity::from_dir(&found).unwrap();
        assert_eq!(id.label_count, 2);
    }

    #[test]
    fn inspect_dir_identity_caches_by_path_and_updates_on_dir_change() {
        let dir_a = tempfile::tempdir().unwrap();
        std::fs::write(dir_a.path().join("model.safetensors"), b"weights-a").unwrap();
        std::fs::write(dir_a.path().join("label_map.json"), br#"["a.b.c"]"#).unwrap();

        let dir_b = tempfile::tempdir().unwrap();
        std::fs::write(dir_b.path().join("model.safetensors"), b"weights-b").unwrap();
        std::fs::write(
            dir_b.path().join("label_map.json"),
            br#"["a.b.c", "d.e.f"]"#,
        )
        .unwrap();

        let id_a = inspect_dir_identity(dir_a.path()).unwrap();
        assert_eq!(id_a.label_count, 1);
        // Same path hits the cache without re-reading disk.
        assert_eq!(inspect_dir_identity(dir_a.path()).unwrap(), id_a);

        // Switching directory re-hashes the new path.
        let id_b = inspect_dir_identity(dir_b.path()).unwrap();
        assert_eq!(id_b.label_count, 2);
        assert_ne!(id_a.weights_sha256, id_b.weights_sha256);
    }

    #[test]
    fn snapshot_in_use_only_beside_the_model() {
        let model = PathBuf::from("/cache/snapshots/new");
        assert!(snapshot_in_use(
            &model.join("validation_snapshot.json"),
            &model
        ));
        let other = PathBuf::from("/cache/snapshots/old/validation_snapshot.json");
        assert!(!snapshot_in_use(&other, &model));
    }
}
