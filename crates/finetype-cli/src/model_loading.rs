//! `model_loading` — extracted from main.rs (mechanical split, no behaviour change).

use super::*;
use std::path::Path;

/// Format the version string printed by `finetype --version` and `-V`.
///
/// `main` intercepts clap's `DisplayVersion` and writes `finetype ` before the
/// returned string, so line 1 stays `finetype <pkg_version>` for callers that
/// read the last token of the first line; line 2 names the model weights
/// digest, name, label count, and source that `profile`/`infer` will load
/// under the current `FINETYPE_MODEL` / working directory.
pub(crate) fn format_cli_version(pkg_version: &str, model_path: &Path) -> String {
    format!("{pkg_version}\n{}", describe_cli_model(model_path))
}

fn describe_cli_model(model_path: &Path) -> String {
    if model_path.exists() && model_path.join("config.json").exists() {
        return match finetype_model::ModelIdentity::from_dir(model_path) {
            Ok(id) => match resolve_model_dir_name(model_path) {
                Some(name) => format!(
                    "model: sha256:{} ({}, {} labels, disk)",
                    id.short_hash(),
                    name,
                    id.label_count
                ),
                None => format!(
                    "model: sha256:{} ({} labels, disk)",
                    id.short_hash(),
                    id.label_count
                ),
            },
            Err(_) => "model: unreadable (disk)".to_string(),
        };
    }

    #[cfg(feature = "embed-models")]
    {
        if embedded::EMBEDDED_MODEL_TYPE == "multi-branch" && !embedded::MB_WEIGHTS.is_empty() {
            if let Ok(id) =
                finetype_model::ModelIdentity::from_bytes(embedded::MB_WEIGHTS, embedded::MB_LABELS)
            {
                return format!(
                    "model: sha256:{} ({}, {} labels, embedded)",
                    id.short_hash(),
                    embedded::EMBEDDED_MODEL_NAME,
                    id.label_count
                );
            }
        }
    }

    "model: none".to_string()
}

fn resolve_model_dir_name(path: &Path) -> Option<String> {
    if let Ok(target) = std::fs::read_link(path) {
        if let Some(name) = target.file_name().and_then(|n| n.to_str()) {
            return Some(name.to_string());
        }
    }
    if let Ok(canonical) = path.canonicalize() {
        if let Some(name) = canonical.file_name().and_then(|n| n.to_str()) {
            return Some(name.to_string());
        }
    }
    path.file_name()
        .and_then(|n| n.to_str())
        .map(ToString::to_string)
}

/// Load a MultiBranchClassifier: try the model directory first, then fall back to
/// the embedded model if the path doesn't exist (release binaries).
pub(crate) fn load_multi_branch_classifier(
    model: &PathBuf,
) -> Result<finetype_model::MultiBranchClassifier> {
    if model.exists() && model.join("config.json").exists() {
        finetype_model::MultiBranchClassifier::load(model).map_err(Into::into)
    } else {
        #[cfg(feature = "embed-models")]
        {
            if embedded::EMBEDDED_MODEL_TYPE == "multi-branch" && !embedded::MB_WEIGHTS.is_empty() {
                // Load Model2Vec resources (disk or embedded)
                let m2v = load_model2vec_resources().ok_or_else(|| {
                    anyhow::anyhow!(
                        "Multi-branch model requires Model2Vec resources but none found"
                    )
                })?;
                // Dual-encoder: load the embedded value-branch encoder (potion-8M)
                // when present, so a released binary with no disk models drives the
                // value-aggregation branch correctly. Single-encoder models embed
                // HAS_MB_VALUE_M2V=false → None (value branch shares m2v).
                let value_m2v = if embedded::HAS_MB_VALUE_M2V {
                    Some(
                        finetype_model::Model2VecResources::from_bytes(
                            embedded::MB_VALUE_TOKENIZER,
                            embedded::MB_VALUE_MODEL,
                        )
                        .map_err(|e| {
                            anyhow::anyhow!("Failed to load embedded value encoder: {e}")
                        })?,
                    )
                } else {
                    None
                };
                return finetype_model::MultiBranchClassifier::from_bytes(
                    embedded::MB_CONFIG,
                    embedded::MB_LABELS,
                    embedded::MB_WEIGHTS,
                    m2v,
                    value_m2v,
                    embedded::HAS_MB_VALIDATION_SNAPSHOT
                        .then_some(embedded::MB_VALIDATION_SNAPSHOT),
                )
                .map_err(Into::into);
            }
        }
        anyhow::bail!(
            "Model directory {:?} not found and no embedded multi-branch model available. \
             Set FINETYPE_MODEL_DIR or build with `embed-models` feature.",
            model
        )
    }
}

/// Load shared Model2Vec resources (tokenizer + embeddings).
///
/// Resolution order:
///  1. models/model2vec directory on disk (development)
///  2. Embedded Model2Vec bytes (release binaries)
///  3. None — no shared resources available
pub(crate) fn load_model2vec_resources() -> Option<finetype_model::Model2VecResources> {
    // Try disk-based model first (development workflow)
    let model_dir = std::path::PathBuf::from("models/model2vec");
    if model_dir.join("model.safetensors").exists() {
        return finetype_model::Model2VecResources::load(&model_dir)
            .map_err(|e| eprintln!("Warning: Failed to load Model2Vec resources from disk: {e}"))
            .ok();
    }

    // Try embedded model bytes (release binary)
    #[cfg(feature = "embed-models")]
    {
        if embedded::HAS_MODEL2VEC {
            return finetype_model::Model2VecResources::from_bytes(
                embedded::M2V_TOKENIZER,
                embedded::M2V_MODEL,
            )
            .map_err(|e| eprintln!("Warning: Failed to load embedded Model2Vec resources: {e}"))
            .ok();
        }
    }

    None
}

/// Wire the shared Model2Vec encoder into a multi-branch classifier.
///
/// The multi-branch header branch encodes the column header with this encoder,
/// so every `profile`/`infer` path needs it.
///
/// This used to also load `models/sibling-context/model.safetensors` and attach
/// it as a cross-column enrichment layer whenever that directory happened to be
/// present. `build.rs` never embedded that artifact, so a released binary never
/// had it: a developer running `finetype profile` from this checkout was
/// measuring a pipeline that no released binary can run. Wiring it here is gone;
/// the artifact is still trained (`train-sibling-context`) and still consumed by
/// the multi-branch trainer, which is where it earns its keep.
pub(crate) fn wire_model2vec(cc: &mut finetype_model::ColumnClassifier) {
    if let Some(m2v) = load_model2vec_resources() {
        cc.set_model2vec(m2v);
    }
}

/// Load taxonomy from a file or directory.
/// How two taxonomies differ, leaf by leaf, each list sorted.
#[cfg(any(feature = "embed-models", test))]
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct TaxonomyDifferences {
    /// Leaves only the first taxonomy defines.
    pub only_in_first: Vec<String>,
    /// Leaves only the second taxonomy defines.
    pub only_in_second: Vec<String>,
    /// Leaves both define, with some field (validator, enum, transform, text)
    /// written differently.
    pub changed: Vec<String>,
}

#[cfg(any(feature = "embed-models", test))]
impl TaxonomyDifferences {
    pub fn is_empty(&self) -> bool {
        self.only_in_first.is_empty() && self.only_in_second.is_empty() && self.changed.is_empty()
    }
}

#[cfg(any(feature = "embed-models", test))]
pub(crate) fn taxonomy_differences(first: &Taxonomy, second: &Taxonomy) -> TaxonomyDifferences {
    let mut out = TaxonomyDifferences::default();
    for key in first.labels() {
        match second.get(key) {
            None => out.only_in_first.push(key.clone()),
            Some(other) => {
                let a = serde_json::to_value(first.get(key)).ok();
                let b = serde_json::to_value(other).ok();
                if a != b {
                    out.changed.push(key.clone());
                }
            }
        }
    }
    out.only_in_second = second
        .labels()
        .iter()
        .filter(|k| first.get(k).is_none())
        .cloned()
        .collect();
    out
}

pub(crate) fn load_taxonomy(path: &PathBuf) -> Result<Taxonomy> {
    if path.exists() {
        if path.is_dir() {
            Ok(Taxonomy::from_directory(path)?)
        } else {
            Ok(Taxonomy::from_file(path)?)
        }
    } else {
        // Fall back to embedded taxonomy (release binaries)
        #[cfg(feature = "embed-models")]
        {
            Ok(Taxonomy::from_yamls(embedded::TAXONOMY_YAMLS)?)
        }
        #[cfg(not(feature = "embed-models"))]
        {
            anyhow::bail!(
                "Taxonomy path {:?} not found. Build with `embed-models` feature for standalone use.",
                path
            )
        }
    }
}
