//! `finetype_profile` and `finetype_detail` as native `ANY`-typed DuckDB aggregates.
//!
//! `SELECT finetype_profile(col) FROM tbl` accepts any DuckDB column type
//! through DuckDB 2.0's v2 C API without casting containers to text:
//!
//! - **Nested containers (`STRUCT`, `TUPLE`, `LIST`, `ARRAY`, `MAP`, `UNION`,
//!   `VARIANT`):** `finetype_profile(col)` returns the top-level container's
//!   3-field `STRUCT("type", "confidence", "duckdb_type")`, while
//!   `finetype_detail(col)` returns a JSON string carrying the recursive
//!   per-leaf profile tree (including XML `#text` struct unwrapping) drawn from
//!   the exact same aggregate state.
//! - **Direct-mapped native scalars (`DATE`, `TIME*`, `TIMESTAMP*`, `INTERVAL`,
//!   `UUID`, `BOOLEAN`, `GEOMETRY`, plus `SQLNULL`/`BLOB`/`BIT`):** mapped
//!   deterministically from DuckDB's logical type without text decoding or ML.
//! - **Model-classified scalars (`VARCHAR`, `JSON`, `ENUM`, integers, floats,
//!   `DECIMAL`, `HUGEINT`/`UHUGEINT`, `BIGNUM`):** decoded natively in Rust and
//!   pooled into an independent Algorithm R reservoir (cap 100) per leaf path,
//!   merged proportionally in `combine`, and classified via `ColumnClassifier`.
//!
//! ## Registration shape
//!
//! Each aggregate has ONE signature, `(col ANY, header VARCHAR := NULL)`, with
//! `receives_nulls = true` and a v2 `bind` callback that compiles argument 0's
//! concrete DuckDB logical type into an immutable [`BoundSchema`].
//!
//! ## `samples` semantics
//!
//! Every node in `BoundSchema` carries a per-node `u64` non-null counter summed
//! across workers in `combine`. In `finetype_detail`:
//! - Model-classified leaves report `ColumnResult::samples_used` (capped at
//!   `PROFILE_SAMPLE_CAP = 100`, or `0` when empty).
//! - Direct-mapped leaves and container nodes (root and nested) report their
//!   observed non-null count.

use crate::capi::{
    self, run_callback, AggregateCallbacks, AggregateFunction, BindInfo, Finalize, Parameter,
    Registrar, Update,
};
use crate::column_fn::PROFILE_SAMPLE_CAP;
use crate::detail_json::{self, DetailNode, OrderedEntries};
use crate::native_format;
use crate::type_tree::{
    self, BoundSchema, DirectLeafKind, ModelLeafKind, StructField, TypeNode, TypeNodeKind,
};
use crate::{for_each_name, get_column_classifier, type_mapping};

use finetype_duckdb_sys::{
    duckdb_v2_aggregate_function_bind_info_handle,
    duckdb_v2_aggregate_function_combine_info_handle,
    duckdb_v2_aggregate_function_destroy_info_handle,
    duckdb_v2_aggregate_function_finalize_info_handle,
    duckdb_v2_aggregate_function_init_info_handle, duckdb_v2_aggregate_function_size_info_handle,
    duckdb_v2_aggregate_function_update_info_handle, duckdb_v2_bytes, duckdb_v2_context_handle,
    duckdb_v2_error_info_handle, duckdb_v2_function_bind_info_handle, duckdb_v2_hugeint_t,
    duckdb_v2_list_entry, duckdb_v2_uhugeint_t, duckdb_v2_vector_handle, duckdb_v2_vector_view,
    DUCKDB_V2_VECTOR_TYPE_DUCKDB_V2_VECTOR_TYPE_CONSTANT,
};
use finetype_model::column::{ColumnVerdict, ProfileOptions};
use std::panic::AssertUnwindSafe;

/// Stamped into every state by `init` and checked by every other callback.
const PROFILE_MAGIC: u64 = 0x4654_5052_4F46_0002;

/// Fixed PRNG seed for reproducible Algorithm R sampling and proportional merges.
const RNG_SEED: u64 = 0x9E37_79B9_7F4A_7C15;

/// Batch cap for streaming `LIST`/`ARRAY`/`MAP` child slices in `update`,
/// keeping peak transient memory bounded even on huge lists.
const CHILD_BATCH_CAP: usize = 4096;

/// One independent Algorithm R reservoir for a single model-classified leaf.
#[derive(Debug, Default)]
struct LeafReservoir {
    sample: Vec<String>,
    /// Total non-empty values offered to this leaf across all rows/workers.
    seen: u64,
}

/// Heap-allocated per-group state body, lazily allocated on first row/combine.
struct ProfileBody {
    /// One reservoir per model-classified leaf (`0..leaf_count`).
    leaves: Vec<LeafReservoir>,
    /// Observed non-null count per node in `BoundSchema` (`0..node_count`).
    node_non_null: Vec<u64>,
}

impl ProfileBody {
    fn new(leaf_count: usize, node_count: usize) -> Self {
        let mut leaves = Vec::with_capacity(leaf_count);
        for _ in 0..leaf_count {
            leaves.push(LeafReservoir::default());
        }
        Self {
            leaves,
            node_non_null: vec![0; node_count],
        }
    }
}

/// Per-group aggregate state handed out as raw uninitialised bytes by DuckDB.
#[repr(C)]
struct ProfileState {
    /// `PROFILE_MAGIC` once `init` has run.
    inited: u64,
    /// Owning pointer to [`ProfileBody`], or null until first observation.
    body: *mut ProfileBody,
    /// Owning pointer to the first non-empty header hint, or null.
    header: *mut String,
    /// Sampling PRNG shared across this group's leaf reservoirs.
    rng: u64,
}

// ═══════════════════════════════════════════════════════════════════════════════
// SAMPLING & RESERVOIR MERGE
// ═══════════════════════════════════════════════════════════════════════════════

/// SplitMix64. Small, seedable, and dependency-free.
fn next_u64(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// Keep the first `k` elements of a uniformly drawn subset in place.
fn retain_random(values: &mut Vec<String>, k: usize, rng: &mut u64) {
    let len = values.len();
    if k >= len {
        return;
    }
    for i in 0..k {
        let j = i + (next_u64(rng) % (len - i) as u64) as usize;
        values.swap(i, j);
    }
    values.truncate(k);
}

/// Offer one value to a leaf's Algorithm R reservoir.
fn leaf_reservoir_push(leaf: &mut LeafReservoir, rng: &mut u64, value: String) {
    leaf.seen += 1;
    if leaf.sample.len() < PROFILE_SAMPLE_CAP {
        leaf.sample.push(value);
        return;
    }
    let slot = (next_u64(rng) % leaf.seen) as usize;
    if slot < PROFILE_SAMPLE_CAP {
        leaf.sample[slot] = value;
    }
}

/// Fold `source`'s leaf reservoir into `target`'s, weighting each side by how
/// many values it stands for.
fn merge_leaf_reservoir(target: &mut LeafReservoir, source: &LeafReservoir, rng: &mut u64) {
    if source.sample.is_empty() {
        target.seen = target.seen.saturating_add(source.seen);
        return;
    }
    if target.sample.len() + source.sample.len() <= PROFILE_SAMPLE_CAP {
        target.sample.extend_from_slice(&source.sample);
        target.seen = target.seen.saturating_add(source.seen);
        return;
    }

    let total = target.seen.saturating_add(source.seen).max(1);
    let mut from_source =
        ((PROFILE_SAMPLE_CAP as u128 * source.seen as u128) / total as u128) as usize;
    from_source = from_source.min(source.sample.len());
    let mut from_target = PROFILE_SAMPLE_CAP - from_source;
    if from_target > target.sample.len() {
        let spare = from_target - target.sample.len();
        from_target = target.sample.len();
        from_source = (from_source + spare).min(source.sample.len());
    }

    retain_random(&mut target.sample, from_target, rng);
    let mut taken = source.sample.clone();
    retain_random(&mut taken, from_source, rng);
    target.sample.extend(taken);
    target.seen = target.seen.saturating_add(source.seen);
}

/// Lazily allocates `state.body` with `leaf_count` reservoirs and `node_count`
/// counters, returning a mutable reference to it.
///
/// # Safety
/// `state` must point to an initialised [`ProfileState`].
unsafe fn ensure_body(
    state: &mut ProfileState,
    leaf_count: usize,
    node_count: usize,
) -> &mut ProfileBody {
    if state.body.is_null() {
        state.body = Box::into_raw(Box::new(ProfileBody::new(leaf_count, node_count)));
    }
    unsafe { &mut *state.body }
}

/// Merges `source`'s body (counts and every leaf reservoir) into `target`.
///
/// # Safety
/// Both pointers must refer to initialised [`ProfileState`]s bound to the same
/// schema (`leaf_count`, `node_count`).
unsafe fn merge_bodies(
    target: &mut ProfileState,
    source: &ProfileState,
    leaf_count: usize,
    node_count: usize,
) {
    if source.body.is_null() {
        return;
    }
    let src = unsafe { &*source.body };
    let mut rng = target.rng;
    let dst = unsafe { ensure_body(target, leaf_count, node_count) };
    for (d, &s) in dst.node_non_null.iter_mut().zip(&src.node_non_null) {
        *d = d.saturating_add(s);
    }
    for (d, s) in dst.leaves.iter_mut().zip(&src.leaves) {
        merge_leaf_reservoir(d, s, &mut rng);
    }
    target.rng = rng;
}

// ═══════════════════════════════════════════════════════════════════════════════
// NATIVE VECTOR DECODING & RECURSIVE TRAVERSAL
// ═══════════════════════════════════════════════════════════════════════════════

/// Decodes one non-null cell at `row` of a FLAT model-classified vector view
/// into the canonical string fed to `ColumnClassifier`, or `None` when the cell
/// should be skipped (empty/whitespace string or non-finite float).
///
/// # Safety
/// `view` must be a valid FLAT view matching `kind` with `row` in bounds.
unsafe fn decode_model_cell(
    view: &duckdb_v2_vector_view,
    row: usize,
    kind: &ModelLeafKind,
) -> Result<Option<String>, String> {
    let out = match kind {
        ModelLeafKind::Varchar | ModelLeafKind::Json => {
            let bytes =
                unsafe { capi::decode_bytes_slice(&*view.data.cast::<duckdb_v2_bytes>().add(row)) };
            let text = String::from_utf8_lossy(bytes);
            let trimmed = finetype_core::fast_path::trim_sample(&text);
            if trimmed.is_empty() {
                None
            } else {
                Some(trimmed.to_string())
            }
        }
        ModelLeafKind::Enum(dict) => {
            let idx = if dict.len() <= 255 {
                unsafe { *view.data.cast::<u8>().add(row) as usize }
            } else if dict.len() <= 65_535 {
                unsafe { *view.data.cast::<u16>().add(row) as usize }
            } else {
                unsafe { *view.data.cast::<u32>().add(row) as usize }
            };
            dict.get(idx).and_then(|entry| {
                let trimmed = finetype_core::fast_path::trim_sample(entry);
                if trimmed.is_empty() {
                    None
                } else {
                    Some(trimmed.to_string())
                }
            })
        }
        ModelLeafKind::TinyInt => Some(unsafe { *view.data.cast::<i8>().add(row) }.to_string()),
        ModelLeafKind::SmallInt => Some(unsafe { *view.data.cast::<i16>().add(row) }.to_string()),
        ModelLeafKind::Int => Some(unsafe { *view.data.cast::<i32>().add(row) }.to_string()),
        ModelLeafKind::BigInt => Some(unsafe { *view.data.cast::<i64>().add(row) }.to_string()),
        ModelLeafKind::UTinyInt => Some(unsafe { *view.data.cast::<u8>().add(row) }.to_string()),
        ModelLeafKind::USmallInt => Some(unsafe { *view.data.cast::<u16>().add(row) }.to_string()),
        ModelLeafKind::UInt => Some(unsafe { *view.data.cast::<u32>().add(row) }.to_string()),
        ModelLeafKind::UBigInt => Some(unsafe { *view.data.cast::<u64>().add(row) }.to_string()),
        ModelLeafKind::HugeInt => {
            let h = unsafe { *view.data.cast::<duckdb_v2_hugeint_t>().add(row) };
            Some(native_format::hugeint_to_i128(h.lower, h.upper).to_string())
        }
        ModelLeafKind::UHugeInt => {
            let h = unsafe { *view.data.cast::<duckdb_v2_uhugeint_t>().add(row) };
            Some(native_format::uhugeint_to_u128(h.lower, h.upper).to_string())
        }
        ModelLeafKind::Float => {
            native_format::format_f32(unsafe { *view.data.cast::<f32>().add(row) })
        }
        ModelLeafKind::Double => {
            native_format::format_f64(unsafe { *view.data.cast::<f64>().add(row) })
        }
        ModelLeafKind::Decimal { width, scale } => {
            let unscaled: i128 = if *width <= 4 {
                unsafe { *view.data.cast::<i16>().add(row) as i128 }
            } else if *width <= 9 {
                unsafe { *view.data.cast::<i32>().add(row) as i128 }
            } else if *width <= 18 {
                unsafe { *view.data.cast::<i64>().add(row) as i128 }
            } else {
                let h = unsafe { *view.data.cast::<duckdb_v2_hugeint_t>().add(row) };
                native_format::hugeint_to_i128(h.lower, h.upper)
            };
            Some(native_format::format_decimal(unscaled, *scale))
        }
        ModelLeafKind::BigNum => {
            let raw =
                unsafe { capi::decode_bytes_slice(&*view.data.cast::<duckdb_v2_bytes>().add(row)) };
            let (mag, is_negative) = capi::bignum_decode(raw)?;
            Some(native_format::format_bignum_magnitude(&mag, is_negative))
        }
    };
    Ok(out)
}

/// Counts non-null rows on a vector that has no committed view layout
/// (`VARIANT`, `GEOMETRY`, or an unrecognised future type), using the
/// `CONSTANT` fast path when applicable.
///
/// # Safety
/// `vec` is live, every `(state, row)` has an initialised `state` and `row` in
/// bounds of `vec`.
unsafe fn count_non_null_via_value(
    vec: duckdb_v2_vector_handle,
    node_id: usize,
    active: &[(*mut ProfileState, usize)],
    leaf_count: usize,
    node_count: usize,
) -> Result<(), String> {
    if unsafe { capi::vector_type(vec)? } == DUCKDB_V2_VECTOR_TYPE_DUCKDB_V2_VECTOR_TYPE_CONSTANT {
        if !unsafe { capi::vector_value_is_null(vec, 0)? } {
            for &(state, _) in active {
                let body = unsafe { ensure_body(&mut *state, leaf_count, node_count) };
                body.node_non_null[node_id] = body.node_non_null[node_id].saturating_add(1);
            }
        }
        return Ok(());
    }
    for &(state, row) in active {
        if !unsafe { capi::vector_value_is_null(vec, row)? } {
            let body = unsafe { ensure_body(&mut *state, leaf_count, node_count) };
            body.node_non_null[node_id] = body.node_non_null[node_id].saturating_add(1);
        }
    }
    Ok(())
}

/// Recursively samples `active` `(state, vec_row)` pairs from `vec` according
/// to `node`, updating per-node non-null counts and per-leaf reservoirs.
///
/// # Safety
/// `vec` must match `node`'s DuckDB logical type, and every `(state, row)` in
/// `active` must carry an initialised `ProfileState` and in-bounds `row`.
unsafe fn sample_node(
    vec: duckdb_v2_vector_handle,
    node: &TypeNode,
    active: &[(*mut ProfileState, usize)],
    leaf_count: usize,
    node_count: usize,
) -> Result<(), String> {
    if active.is_empty() {
        return Ok(());
    }

    match &node.kind {
        TypeNodeKind::DirectLeaf {
            kind: DirectLeafKind::SqlNull,
        } => Ok(()),
        TypeNodeKind::Variant
        | TypeNodeKind::Truncated {
            uses_value_api: true,
            ..
        } => unsafe { count_non_null_via_value(vec, node.node_id, active, leaf_count, node_count) },
        TypeNodeKind::DirectLeaf { kind } if kind.uses_value_api() => unsafe {
            count_non_null_via_value(vec, node.node_id, active, leaf_count, node_count)
        },
        TypeNodeKind::DirectLeaf { .. }
        | TypeNodeKind::Truncated {
            uses_value_api: false,
            ..
        } => {
            let view = unsafe { capi::vector_view(vec)? };
            for &(state, row) in active {
                if unsafe { capi::is_valid_row(view.validity, row) } {
                    let body = unsafe { ensure_body(&mut *state, leaf_count, node_count) };
                    body.node_non_null[node.node_id] =
                        body.node_non_null[node.node_id].saturating_add(1);
                }
            }
            Ok(())
        }
        TypeNodeKind::ModelLeaf { slot, kind } => {
            let view = unsafe { capi::vector_view(vec)? };
            for &(state, row) in active {
                if !unsafe { capi::is_valid_row(view.validity, row) } {
                    continue;
                }
                let st = unsafe { &mut *state };
                let mut rng = st.rng;
                let body = unsafe { ensure_body(st, leaf_count, node_count) };
                body.node_non_null[node.node_id] =
                    body.node_non_null[node.node_id].saturating_add(1);
                if let Some(text) = unsafe { decode_model_cell(&view, row, kind)? } {
                    leaf_reservoir_push(&mut body.leaves[*slot], &mut rng, text);
                }
                st.rng = rng;
            }
            Ok(())
        }
        TypeNodeKind::Struct { fields, .. } => {
            let view = unsafe { capi::vector_view(vec)? };
            let mut surviving = Vec::with_capacity(active.len());
            for &(state, row) in active {
                if unsafe { capi::is_valid_row(view.validity, row) } {
                    let body = unsafe { ensure_body(&mut *state, leaf_count, node_count) };
                    body.node_non_null[node.node_id] =
                        body.node_non_null[node.node_id].saturating_add(1);
                    surviving.push((state, row));
                }
            }
            if surviving.is_empty() {
                return Ok(());
            }
            for (idx, field) in fields.iter().enumerate() {
                let child = unsafe { capi::vector_child(vec, idx)? };
                unsafe { sample_node(child, &field.node, &surviving, leaf_count, node_count)? };
            }
            Ok(())
        }
        TypeNodeKind::List { element } => {
            let view = unsafe { capi::vector_view(vec)? };
            let entries = view.data.cast::<duckdb_v2_list_entry>();
            let child = unsafe { capi::vector_child(vec, 0)? };
            let mut batch: Vec<(*mut ProfileState, usize)> = Vec::new();
            for &(state, row) in active {
                if !unsafe { capi::is_valid_row(view.validity, row) } {
                    continue;
                }
                let body = unsafe { ensure_body(&mut *state, leaf_count, node_count) };
                body.node_non_null[node.node_id] =
                    body.node_non_null[node.node_id].saturating_add(1);
                let entry = unsafe { *entries.add(row) };
                let start = entry.offset as usize;
                let end = start.saturating_add(entry.length as usize);
                for elem_row in start..end {
                    batch.push((state, elem_row));
                    if batch.len() >= CHILD_BATCH_CAP {
                        unsafe { sample_node(child, element, &batch, leaf_count, node_count)? };
                        batch.clear();
                    }
                }
            }
            if !batch.is_empty() {
                unsafe { sample_node(child, element, &batch, leaf_count, node_count)? };
            }
            Ok(())
        }
        TypeNodeKind::Array {
            array_size,
            element,
        } => {
            let view = unsafe { capi::vector_view(vec)? };
            let child = unsafe { capi::vector_child(vec, 0)? };
            let mut batch: Vec<(*mut ProfileState, usize)> = Vec::new();
            for &(state, row) in active {
                if !unsafe { capi::is_valid_row(view.validity, row) } {
                    continue;
                }
                let body = unsafe { ensure_body(&mut *state, leaf_count, node_count) };
                body.node_non_null[node.node_id] =
                    body.node_non_null[node.node_id].saturating_add(1);
                let base = row.saturating_mul(*array_size);
                for k in 0..*array_size {
                    batch.push((state, base + k));
                    if batch.len() >= CHILD_BATCH_CAP {
                        unsafe { sample_node(child, element, &batch, leaf_count, node_count)? };
                        batch.clear();
                    }
                }
            }
            if !batch.is_empty() {
                unsafe { sample_node(child, element, &batch, leaf_count, node_count)? };
            }
            Ok(())
        }
        TypeNodeKind::Map { keys, values } => {
            let view = unsafe { capi::vector_view(vec)? };
            let entries = view.data.cast::<duckdb_v2_list_entry>();
            let entries_vec = unsafe { capi::vector_child(vec, 0)? };
            let entries_view = unsafe { capi::vector_view(entries_vec)? };
            let key_vec = unsafe { capi::vector_child(entries_vec, 0)? };
            let val_vec = unsafe { capi::vector_child(entries_vec, 1)? };
            let mut batch: Vec<(*mut ProfileState, usize)> = Vec::new();
            for &(state, row) in active {
                if !unsafe { capi::is_valid_row(view.validity, row) } {
                    continue;
                }
                let body = unsafe { ensure_body(&mut *state, leaf_count, node_count) };
                body.node_non_null[node.node_id] =
                    body.node_non_null[node.node_id].saturating_add(1);
                let entry = unsafe { *entries.add(row) };
                let start = entry.offset as usize;
                let end = start.saturating_add(entry.length as usize);
                for elem_row in start..end {
                    if unsafe { capi::is_valid_row(entries_view.validity, elem_row) } {
                        batch.push((state, elem_row));
                        if batch.len() >= CHILD_BATCH_CAP {
                            unsafe {
                                sample_node(key_vec, keys, &batch, leaf_count, node_count)?;
                                sample_node(val_vec, values, &batch, leaf_count, node_count)?;
                            }
                            batch.clear();
                        }
                    }
                }
            }
            if !batch.is_empty() {
                unsafe {
                    sample_node(key_vec, keys, &batch, leaf_count, node_count)?;
                    sample_node(val_vec, values, &batch, leaf_count, node_count)?;
                }
            }
            Ok(())
        }
        TypeNodeKind::Union { members } => {
            let view = unsafe { capi::vector_view(vec)? };
            let tag_vec = unsafe { capi::vector_child(vec, 0)? };
            let tag_view = unsafe { capi::vector_view(tag_vec)? };
            let tags = tag_view.data.cast::<u8>();
            let mut per_member: Vec<Vec<(*mut ProfileState, usize)>> =
                vec![Vec::new(); members.len()];
            for &(state, row) in active {
                if !unsafe { capi::is_valid_row(view.validity, row) } {
                    continue;
                }
                let body = unsafe { ensure_body(&mut *state, leaf_count, node_count) };
                body.node_non_null[node.node_id] =
                    body.node_non_null[node.node_id].saturating_add(1);
                if unsafe { capi::is_valid_row(tag_view.validity, row) } {
                    let tag = unsafe { *tags.add(row) as usize };
                    if tag < members.len() {
                        per_member[tag].push((state, row));
                    }
                }
            }
            for (idx, member) in members.iter().enumerate() {
                if !per_member[idx].is_empty() {
                    let member_vec = unsafe { capi::vector_child(vec, idx + 1)? };
                    unsafe {
                        sample_node(
                            member_vec,
                            &member.node,
                            &per_member[idx],
                            leaf_count,
                            node_count,
                        )?;
                    }
                }
            }
            Ok(())
        }
    }
}

// ═══════════════════════════════════════════════════════════════════════════════
// FINALIZATION & HEADER PROPAGATION
// ═══════════════════════════════════════════════════════════════════════════════

/// Header hint passed to a `STRUCT` or `TUPLE` child field:
/// - Unnamed `TUPLE` fields receive `None` (never synthetic `"0"`, `"1"`, ...).
/// - An XML `#text` field inherits `enclosing_header` (the element/column name).
/// - All other named `STRUCT` fields receive their own field name.
fn struct_field_header<'a>(
    field: &'a StructField,
    has_xml_text: bool,
    enclosing_header: Option<&'a str>,
) -> Option<&'a str> {
    if field.is_positional {
        None
    } else if has_xml_text && field.name == "#text" {
        enclosing_header
    } else {
        Some(field.name.as_str())
    }
}

/// Result of classifying one model-classified leaf's reservoir.
enum LeafVerdict {
    Empty,
    Failed(String),
    Classified(Box<ColumnVerdict>),
}

/// Types `sample` with optional `header`, as `finetype profile` types a column's
/// values, catching panics so no unwind crosses the C callback boundary.
fn classify_sample(sample: &[String], header: Option<&str>) -> LeafVerdict {
    if sample.is_empty() {
        return LeafVerdict::Empty;
    }
    let header_owned = header.map(str::to_string);
    let classified = std::panic::catch_unwind(AssertUnwindSafe(|| {
        get_column_classifier().profile_column(
            sample,
            header_owned.as_deref(),
            ProfileOptions::default(),
        )
    }));
    match classified {
        Ok(Ok(verdict)) => LeafVerdict::Classified(Box::new(verdict)),
        Ok(Err(error)) => LeafVerdict::Failed(error.to_string()),
        Err(_) => LeafVerdict::Failed("the classifier panicked".to_string()),
    }
}

/// Extracts `(header, body_ref)` from a possibly-null aggregate state pointer.
///
/// # Safety
/// `state` must be null or point to an initialised [`ProfileState`].
unsafe fn read_state<'a>(state: *const ProfileState) -> (Option<&'a str>, Option<&'a ProfileBody>) {
    if state.is_null() || unsafe { (*state).inited } != PROFILE_MAGIC {
        return (None, None);
    }
    let st = unsafe { &*state };
    let header = if st.header.is_null() {
        None
    } else {
        Some(unsafe { (*st.header).as_str() })
    };
    let body = if st.body.is_null() {
        None
    } else {
        Some(unsafe { &*st.body })
    };
    (header, body)
}

fn observed_non_null(body: Option<&ProfileBody>, node_id: usize) -> u64 {
    body.and_then(|b| b.node_non_null.get(node_id).copied())
        .unwrap_or(0)
}

fn leaf_sample(body: Option<&ProfileBody>, slot: usize) -> &[String] {
    body.and_then(|b| b.leaves.get(slot))
        .map(|l| l.sample.as_slice())
        .unwrap_or(&[])
}

/// Zero-sample (all-NULL or 0-row) fallback for a model-classified leaf.
fn empty_model_leaf_verdict(kind: &ModelLeafKind, duckdb_type: &str) -> (String, f64, String) {
    if matches!(kind, ModelLeafKind::Json) {
        ("container.object.json".to_string(), 1.0, "JSON".to_string())
    } else {
        ("unknown".to_string(), 0.0, duckdb_type.to_string())
    }
}

/// Top-level 3-field summary for `finetype_profile(col[, header])`.
fn finalize_profile_root(
    root: &TypeNode,
    header: Option<&str>,
    body: Option<&ProfileBody>,
) -> (String, f64, String) {
    match &root.kind {
        TypeNodeKind::ModelLeaf { slot, kind } => {
            let sample = leaf_sample(body, *slot);
            match classify_sample(sample, header) {
                LeafVerdict::Classified(verdict) => {
                    let result = verdict.result;
                    let duckdb_type = type_mapping::to_duckdb_type(&result.label).to_string();
                    (result.label, result.confidence as f64, duckdb_type)
                }
                LeafVerdict::Empty => empty_model_leaf_verdict(kind, &root.duckdb_type),
                LeafVerdict::Failed(_) => ("unknown".to_string(), 0.0, root.duckdb_type.clone()),
            }
        }
        TypeNodeKind::DirectLeaf { kind } => (
            kind.label().to_string(),
            kind.confidence(),
            root.duckdb_type.clone(),
        ),
        TypeNodeKind::Truncated {
            label, confident, ..
        } => (
            (*label).to_string(),
            if *confident { 1.0 } else { 0.0 },
            root.duckdb_type.clone(),
        ),
        _ => (
            root.container_label().unwrap_or("unknown").to_string(),
            1.0,
            root.duckdb_type.clone(),
        ),
    }
}

/// Recursive `finetype_detail(col[, header])` tree builder.
fn finalize_detail_node(
    node: &TypeNode,
    body: Option<&ProfileBody>,
    enclosing_header: Option<&str>,
) -> DetailNode {
    let observed = observed_non_null(body, node.node_id);
    match &node.kind {
        TypeNodeKind::ModelLeaf { slot, kind } => {
            let sample = leaf_sample(body, *slot);
            match classify_sample(sample, enclosing_header) {
                LeafVerdict::Classified(verdict) => {
                    let duckdb_type =
                        type_mapping::to_duckdb_type(&verdict.result.label).to_string();
                    DetailNode::from_verdict(&verdict, duckdb_type)
                }
                LeafVerdict::Empty => {
                    let (label, conf, duckdb_type) =
                        empty_model_leaf_verdict(kind, &node.duckdb_type);
                    DetailNode::leaf(label, conf, duckdb_type, 0)
                }
                LeafVerdict::Failed(msg) => DetailNode::failed(node.duckdb_type.clone(), msg),
            }
        }
        TypeNodeKind::DirectLeaf { kind } => DetailNode::leaf(
            kind.label(),
            kind.confidence(),
            node.duckdb_type.clone(),
            observed,
        ),
        TypeNodeKind::Struct {
            is_tuple,
            has_xml_text,
            fields,
        } => {
            let mut entries = Vec::with_capacity(fields.len());
            let mut primary_type = None;
            for field in fields {
                let child_hdr = struct_field_header(field, *has_xml_text, enclosing_header);
                let child_detail = finalize_detail_node(&field.node, body, child_hdr);
                if *has_xml_text && field.name == "#text" {
                    primary_type = Some(child_detail.label.clone());
                }
                entries.push((field.name.clone(), child_detail));
            }
            let mut out = DetailNode::leaf(
                "container.object.struct",
                1.0,
                node.duckdb_type.clone(),
                observed,
            );
            out.container = Some(if *is_tuple { "tuple" } else { "struct" });
            if *has_xml_text {
                out.xml_text = Some(true);
                out.primary_field = Some("#text");
                out.primary_type = primary_type;
            }
            out.fields = Some(OrderedEntries(entries));
            out
        }
        TypeNodeKind::List { element } => {
            let elem = finalize_detail_node(element, body, enclosing_header);
            let mut out = DetailNode::leaf(
                "container.array.list",
                1.0,
                node.duckdb_type.clone(),
                observed,
            );
            out.container = Some("list");
            out.element = Some(Box::new(elem));
            out
        }
        TypeNodeKind::Array {
            array_size,
            element,
        } => {
            let elem = finalize_detail_node(element, body, enclosing_header);
            let mut out = DetailNode::leaf(
                "container.array.list",
                1.0,
                node.duckdb_type.clone(),
                observed,
            );
            out.container = Some("array");
            out.array_size = Some(*array_size);
            out.element = Some(Box::new(elem));
            out
        }
        TypeNodeKind::Map { keys, values } => {
            let key_detail = finalize_detail_node(keys, body, Some("key"));
            let val_detail = finalize_detail_node(values, body, enclosing_header.or(Some("value")));
            let mut out = DetailNode::leaf(
                "container.key_value.map",
                1.0,
                node.duckdb_type.clone(),
                observed,
            );
            out.container = Some("map");
            out.keys = Some(Box::new(key_detail));
            out.values = Some(Box::new(val_detail));
            out
        }
        TypeNodeKind::Union { members } => {
            let entries = members
                .iter()
                .map(|m| {
                    let detail = finalize_detail_node(&m.node, body, Some(m.name.as_str()));
                    (m.name.clone(), detail)
                })
                .collect();
            let mut out = DetailNode::leaf(
                "container.object.union",
                1.0,
                node.duckdb_type.clone(),
                observed,
            );
            out.container = Some("union");
            out.members = Some(OrderedEntries(entries));
            out
        }
        TypeNodeKind::Variant => {
            let mut out = DetailNode::leaf(
                "container.object.variant",
                1.0,
                node.duckdb_type.clone(),
                observed,
            );
            out.container = Some("variant");
            out
        }
        TypeNodeKind::Truncated {
            label, confident, ..
        } => {
            let mut out = DetailNode::leaf(
                *label,
                if *confident { 1.0 } else { 0.0 },
                node.duckdb_type.clone(),
                observed,
            );
            out.truncated = Some(true);
            out
        }
    }
}

// ═══════════════════════════════════════════════════════════════════════════════
// DUCKDB V2 CALLBACKS
// ═══════════════════════════════════════════════════════════════════════════════

unsafe extern "C" fn profile_bind(
    info: duckdb_v2_function_bind_info_handle,
    _result: duckdb_v2_aggregate_function_bind_info_handle,
    _context: duckdb_v2_context_handle,
    err: *mut duckdb_v2_error_info_handle,
) {
    unsafe {
        run_callback(err, || {
            let bind = BindInfo::new(info);
            let arg0_type = bind.arg_type(0)?;
            let schema = type_tree::build_bound_schema(&arg0_type)?;
            bind.set_bind_data(Box::new(schema))
        })
    }
}

unsafe extern "C" fn profile_state_size(
    info: duckdb_v2_aggregate_function_size_info_handle,
    err: *mut duckdb_v2_error_info_handle,
) {
    unsafe { run_callback(err, || capi::set_state_size::<ProfileState>(info)) }
}

unsafe extern "C" fn profile_init(
    info: duckdb_v2_aggregate_function_init_info_handle,
    err: *mut duckdb_v2_error_info_handle,
) {
    unsafe {
        run_callback(err, || {
            let states = capi::init_states::<ProfileState>(info)?;
            for i in 0..states.len() {
                let state = states.get(i);
                if state.is_null() {
                    continue;
                }
                state.write(ProfileState {
                    inited: PROFILE_MAGIC,
                    body: std::ptr::null_mut(),
                    header: std::ptr::null_mut(),
                    rng: RNG_SEED,
                });
            }
            Ok(())
        })
    }
}

unsafe extern "C" fn profile_update(
    info: duckdb_v2_aggregate_function_update_info_handle,
    err: *mut duckdb_v2_error_info_handle,
) {
    unsafe {
        run_callback(err, || {
            let update = Update::<ProfileState>::new(info)?;
            let columns = update.arg_count()?;
            if columns == 0 || update.states.len() == 0 {
                return Ok(());
            }
            let bind_ptr = update.bind_data::<BoundSchema>()?;
            if bind_ptr.is_null() {
                return Err("finetype: missing bind data in aggregate update".to_string());
            }
            let schema = &*bind_ptr;
            let col_vec = update.arg_vector(0)?;
            let headers = if columns >= 2 {
                Some(update.varchar_arg(1)?)
            } else {
                None
            };

            let rows = update.states.len();
            let mut active = Vec::with_capacity(rows);
            for row in 0..rows {
                let state = update.states.get(row);
                if state.is_null() || (*state).inited != PROFILE_MAGIC {
                    continue;
                }
                if (*state).header.is_null() {
                    if let Some(Some(hint)) = headers.as_ref().map(|h| &h[row]) {
                        if !hint.is_empty() {
                            (*state).header = Box::into_raw(Box::new(hint.clone()));
                        }
                    }
                }
                active.push((state, row));
            }

            sample_node(
                col_vec,
                &schema.root,
                &active,
                schema.leaf_count,
                schema.node_count,
            )
        })
    }
}

unsafe extern "C" fn profile_combine(
    info: duckdb_v2_aggregate_function_combine_info_handle,
    err: *mut duckdb_v2_error_info_handle,
) {
    unsafe {
        run_callback(err, || {
            let bind_ptr = capi::combine_bind_data::<BoundSchema>(info)?;
            if bind_ptr.is_null() {
                return Err("finetype: missing bind data in aggregate combine".to_string());
            }
            let schema = &*bind_ptr;
            let (sources, targets) = capi::combine_states::<ProfileState>(info)?;
            for i in 0..sources.len() {
                let source_state = sources.get(i) as *const ProfileState;
                let target_state = targets.get(i);
                if source_state.is_null() || target_state.is_null() {
                    continue;
                }
                if (*source_state).inited != PROFILE_MAGIC
                    || (*target_state).inited != PROFILE_MAGIC
                {
                    continue;
                }
                if (*target_state).header.is_null() && !(*source_state).header.is_null() {
                    let carried = (*(*source_state).header).clone();
                    (*target_state).header = Box::into_raw(Box::new(carried));
                }
                merge_bodies(
                    &mut *target_state,
                    &*source_state,
                    schema.leaf_count,
                    schema.node_count,
                );
            }
            Ok(())
        })
    }
}

unsafe extern "C" fn detail_finalize(
    info: duckdb_v2_aggregate_function_finalize_info_handle,
    err: *mut duckdb_v2_error_info_handle,
) {
    unsafe {
        run_callback(err, || {
            let finalize = Finalize::<ProfileState>::new(info)?;
            let bind_ptr = finalize.bind_data::<BoundSchema>()?;
            if bind_ptr.is_null() {
                return Err("finetype: missing bind data in detail finalize".to_string());
            }
            let schema = &*bind_ptr;
            let mut output = finalize.output();
            for i in 0..finalize.states.len() {
                let (header, body) = read_state(finalize.states.get(i));
                let detail = finalize_detail_node(&schema.root, body, header);
                let json = detail_json::to_json_string(&detail);
                output.set_varchar(i, &json)?;
            }
            Ok(())
        })
    }
}

unsafe extern "C" fn profile_finalize(
    info: duckdb_v2_aggregate_function_finalize_info_handle,
    err: *mut duckdb_v2_error_info_handle,
) {
    unsafe {
        run_callback(err, || {
            let finalize = Finalize::<ProfileState>::new(info)?;
            let bind_ptr = finalize.bind_data::<BoundSchema>()?;
            if bind_ptr.is_null() {
                return Err("finetype: missing bind data in profile finalize".to_string());
            }
            let schema = &*bind_ptr;
            let mut type_child = finalize.struct_child(0)?;
            let mut confidence_child = finalize.struct_child(1)?;
            let mut duckdb_type_child = finalize.struct_child(2)?;
            for i in 0..finalize.states.len() {
                let (header, body) = read_state(finalize.states.get(i));
                let (label, confidence, duckdb_type) =
                    finalize_profile_root(&schema.root, header, body);
                type_child.set_varchar(i, &label)?;
                confidence_child.set_double(i, confidence)?;
                duckdb_type_child.set_varchar(i, &duckdb_type)?;
            }
            Ok(())
        })
    }
}

unsafe extern "C" fn profile_destroy(
    info: duckdb_v2_aggregate_function_destroy_info_handle,
    err: *mut duckdb_v2_error_info_handle,
) {
    unsafe {
        run_callback(err, || {
            let states = capi::destroy_states::<ProfileState>(info)?;
            for i in 0..states.len() {
                let state = states.get(i);
                if state.is_null() || (*state).inited != PROFILE_MAGIC {
                    continue;
                }
                if !(*state).body.is_null() {
                    drop(Box::from_raw((*state).body));
                    (*state).body = std::ptr::null_mut();
                }
                if !(*state).header.is_null() {
                    drop(Box::from_raw((*state).header));
                    (*state).header = std::ptr::null_mut();
                }
            }
            Ok(())
        })
    }
}

// ═══════════════════════════════════════════════════════════════════════════════
// REGISTRATION
// ═══════════════════════════════════════════════════════════════════════════════

const PROFILE_RETURNS: &str =
    r#"STRUCT("type" VARCHAR, "confidence" DOUBLE, "duckdb_type" VARCHAR)"#;

const DETAIL_RETURNS: &str = "VARCHAR";

const PARAMETERS: [Parameter; 2] = [
    Parameter::any("col"),
    Parameter::optional("header", "VARCHAR"),
];

fn callbacks(
    finalize: unsafe extern "C" fn(
        duckdb_v2_aggregate_function_finalize_info_handle,
        *mut duckdb_v2_error_info_handle,
    ),
) -> AggregateCallbacks {
    AggregateCallbacks {
        bind: Some(profile_bind),
        size: profile_state_size,
        init: profile_init,
        update: profile_update,
        combine: profile_combine,
        finalize,
        destroy: profile_destroy,
    }
}

/// Register `finetype_profile` and `finetype_detail`, each as
/// `(col ANY, header VARCHAR := NULL)`, and each again under its deprecated
/// `ft_` alias.
pub fn register(registrar: &Registrar) -> Result<(), String> {
    let aggregates = [
        (
            "finetype_profile",
            PROFILE_RETURNS,
            callbacks(profile_finalize),
        ),
        (
            "finetype_detail",
            DETAIL_RETURNS,
            callbacks(detail_finalize),
        ),
    ];
    for (name, returns, callbacks) in aggregates {
        for_each_name(name, "aggregate", |name, docs| {
            AggregateFunction {
                name,
                parameters: &PARAMETERS,
                returns,
                docs,
                receives_nulls: true,
                callbacks,
            }
            .register(registrar)
        })?;
    }
    Ok(())
}

// ═══════════════════════════════════════════════════════════════════════════════
// TESTS
// ═══════════════════════════════════════════════════════════════════════════════

#[cfg(test)]
mod tests {
    use super::*;

    fn single_leaf_state(seen: u64, values: &[&str]) -> ProfileState {
        let mut body = ProfileBody::new(1, 1);
        body.leaves[0].seen = seen;
        body.leaves[0].sample = values.iter().map(|v| (*v).to_string()).collect();
        body.node_non_null[0] = seen;
        ProfileState {
            inited: PROFILE_MAGIC,
            body: Box::into_raw(Box::new(body)),
            header: std::ptr::null_mut(),
            rng: RNG_SEED,
        }
    }

    unsafe fn free_state(state: &mut ProfileState) {
        if !state.body.is_null() {
            drop(Box::from_raw(state.body));
            state.body = std::ptr::null_mut();
        }
        if !state.header.is_null() {
            drop(Box::from_raw(state.header));
            state.header = std::ptr::null_mut();
        }
    }

    #[test]
    fn reservoir_keeps_every_value_until_the_cap() {
        let mut leaf = LeafReservoir::default();
        let mut rng = RNG_SEED;
        for i in 0..PROFILE_SAMPLE_CAP {
            leaf_reservoir_push(&mut leaf, &mut rng, format!("v{i}"));
        }
        assert_eq!(leaf.sample.len(), PROFILE_SAMPLE_CAP);
        assert_eq!(leaf.seen, PROFILE_SAMPLE_CAP as u64);
    }

    #[test]
    fn reservoir_never_grows_past_the_cap() {
        let mut leaf = LeafReservoir::default();
        let mut rng = RNG_SEED;
        for i in 0..(PROFILE_SAMPLE_CAP * 40) {
            leaf_reservoir_push(&mut leaf, &mut rng, format!("v{i}"));
        }
        assert_eq!(leaf.sample.len(), PROFILE_SAMPLE_CAP);
        assert_eq!(leaf.seen, (PROFILE_SAMPLE_CAP * 40) as u64);
    }

    #[test]
    fn reservoir_reaches_past_the_first_cap_values() {
        let mut leaf = LeafReservoir::default();
        let mut rng = RNG_SEED;
        for i in 0..(PROFILE_SAMPLE_CAP * 10) {
            leaf_reservoir_push(&mut leaf, &mut rng, format!("v{i}"));
        }
        let late = leaf
            .sample
            .iter()
            .filter(|v| v.trim_start_matches('v').parse::<usize>().unwrap() >= PROFILE_SAMPLE_CAP)
            .count();
        assert!(late > 0, "reservoir kept only the first values");
    }

    #[test]
    fn merge_of_two_small_samples_keeps_both_whole() {
        let mut target = single_leaf_state(3, &["a", "b", "c"]);
        let mut source = single_leaf_state(2, &["d", "e"]);
        unsafe {
            merge_bodies(&mut target, &source, 1, 1);
            let body = &*target.body;
            assert_eq!(body.leaves[0].sample.len(), 5);
            assert_eq!(body.leaves[0].seen, 5);
            assert_eq!(body.node_non_null[0], 5);
            for v in ["a", "b", "c", "d", "e"] {
                assert!(body.leaves[0].sample.iter().any(|m| m == v));
            }
            free_state(&mut target);
            free_state(&mut source);
        }
    }

    #[test]
    fn merge_caps_and_weights_by_row_count() {
        let big: Vec<String> = (0..PROFILE_SAMPLE_CAP).map(|i| format!("t{i}")).collect();
        let small: Vec<String> = (0..PROFILE_SAMPLE_CAP).map(|i| format!("s{i}")).collect();
        let mut target =
            single_leaf_state(9_900, &big.iter().map(String::as_str).collect::<Vec<_>>());
        let mut source =
            single_leaf_state(100, &small.iter().map(String::as_str).collect::<Vec<_>>());
        unsafe {
            merge_bodies(&mut target, &source, 1, 1);
            let body = &*target.body;
            assert_eq!(body.leaves[0].sample.len(), PROFILE_SAMPLE_CAP);
            assert_eq!(body.leaves[0].seen, 10_000);
            let from_source = body.leaves[0]
                .sample
                .iter()
                .filter(|v| v.starts_with('s'))
                .count();
            assert_eq!(from_source, (PROFILE_SAMPLE_CAP * 100) / 10_000);
            free_state(&mut target);
            free_state(&mut source);
        }
    }

    #[test]
    fn sparse_struct_leaf_is_isolated_from_parent_nulls_and_sums_node_counts() {
        // Node 0 = struct (1000 non-null), node 1 = dense field (slot 0), node 2 = sparse field (slot 1).
        let mut body_a = ProfileBody::new(2, 3);
        let mut rng_a = RNG_SEED;
        body_a.node_non_null[0] = 600;
        for i in 0..600 {
            body_a.node_non_null[1] += 1;
            leaf_reservoir_push(&mut body_a.leaves[0], &mut rng_a, format!("dense{i}"));
            if i < 12 {
                body_a.node_non_null[2] += 1;
                leaf_reservoir_push(&mut body_a.leaves[1], &mut rng_a, format!("sparseA{i}"));
            }
        }
        let mut body_b = ProfileBody::new(2, 3);
        let mut rng_b = RNG_SEED ^ 1;
        body_b.node_non_null[0] = 400;
        for i in 0..400 {
            body_b.node_non_null[1] += 1;
            leaf_reservoir_push(&mut body_b.leaves[0], &mut rng_b, format!("denseB{i}"));
            if i < 8 {
                body_b.node_non_null[2] += 1;
                leaf_reservoir_push(&mut body_b.leaves[1], &mut rng_b, format!("sparseB{i}"));
            }
        }

        let mut target = ProfileState {
            inited: PROFILE_MAGIC,
            body: Box::into_raw(Box::new(body_a)),
            header: std::ptr::null_mut(),
            rng: rng_a,
        };
        let mut source = ProfileState {
            inited: PROFILE_MAGIC,
            body: Box::into_raw(Box::new(body_b)),
            header: std::ptr::null_mut(),
            rng: rng_b,
        };
        unsafe {
            merge_bodies(&mut target, &source, 2, 3);
            let merged = &*target.body;
            assert_eq!(merged.node_non_null, vec![1000, 1000, 20]);
            assert_eq!(merged.leaves[0].sample.len(), PROFILE_SAMPLE_CAP);
            assert_eq!(merged.leaves[1].sample.len(), 20);
            assert_eq!(merged.leaves[1].seen, 20);
            free_state(&mut target);
            free_state(&mut source);
        }
    }

    #[test]
    fn header_propagation_handles_struct_xml_text_and_tuple() {
        let dummy = TypeNode {
            node_id: 1,
            duckdb_type: "VARCHAR".into(),
            kind: TypeNodeKind::ModelLeaf {
                slot: 0,
                kind: ModelLeafKind::Varchar,
            },
        };
        let named = StructField {
            name: "email".into(),
            is_positional: false,
            node: dummy.clone(),
        };
        assert_eq!(
            struct_field_header(&named, false, Some("contact")),
            Some("email")
        );

        let xml_text = StructField {
            name: "#text".into(),
            is_positional: false,
            node: dummy.clone(),
        };
        assert_eq!(
            struct_field_header(&xml_text, true, Some("price")),
            Some("price")
        );
        assert_eq!(struct_field_header(&xml_text, true, None), None);
        // Without sibling fields (has_xml_text = false), literal name stays.
        assert_eq!(
            struct_field_header(&xml_text, false, Some("price")),
            Some("#text")
        );

        let tuple_field = StructField {
            name: "0".into(),
            is_positional: true,
            node: dummy,
        };
        assert_eq!(struct_field_header(&tuple_field, false, Some("pair")), None);
    }

    #[test]
    fn zero_sample_contract_matches_spec_for_direct_container_json_and_model() {
        // Direct-mapped DATE with 0 rows keeps label at confidence 1.0, samples 0.
        let date_node = TypeNode {
            node_id: 0,
            duckdb_type: "DATE".into(),
            kind: TypeNodeKind::DirectLeaf {
                kind: DirectLeafKind::Date,
            },
        };
        assert_eq!(
            finalize_profile_root(&date_node, None, None),
            ("datetime.date.iso".into(), 1.0, "DATE".into())
        );
        let d = finalize_detail_node(&date_node, None, None);
        assert_eq!(d.label, "datetime.date.iso");
        assert_eq!(d.confidence, 1.0);
        assert_eq!(d.samples, 0);

        // All-null JSON falls back to container.object.json at confidence 1.0, samples 0.
        let json_node = TypeNode {
            node_id: 0,
            duckdb_type: "JSON".into(),
            kind: TypeNodeKind::ModelLeaf {
                slot: 0,
                kind: ModelLeafKind::Json,
            },
        };
        assert_eq!(
            finalize_profile_root(&json_node, None, None),
            ("container.object.json".into(), 1.0, "JSON".into())
        );

        // All-null INTEGER returns unknown at 0.0 preserving INTEGER duckdb_type.
        let int_node = TypeNode {
            node_id: 0,
            duckdb_type: "INTEGER".into(),
            kind: TypeNodeKind::ModelLeaf {
                slot: 0,
                kind: ModelLeafKind::Int,
            },
        };
        assert_eq!(
            finalize_profile_root(&int_node, None, None),
            ("unknown".into(), 0.0, "INTEGER".into())
        );

        // All-null SQLNULL returns unknown at 0.0 with VARCHAR duckdb_type.
        let null_node = TypeNode {
            node_id: 0,
            duckdb_type: "VARCHAR".into(),
            kind: TypeNodeKind::DirectLeaf {
                kind: DirectLeafKind::SqlNull,
            },
        };
        assert_eq!(
            finalize_profile_root(&null_node, None, None),
            ("unknown".into(), 0.0, "VARCHAR".into())
        );

        // VARIANT with 0 rows keeps container.object.variant at 1.0, samples 0.
        let var_node = TypeNode {
            node_id: 0,
            duckdb_type: "VARIANT".into(),
            kind: TypeNodeKind::Variant,
        };
        let vd = finalize_detail_node(&var_node, None, None);
        assert_eq!(vd.label, "container.object.variant");
        assert_eq!(vd.confidence, 1.0);
        assert_eq!(vd.container, Some("variant"));
        assert_eq!(vd.samples, 0);
    }

    #[test]
    fn retain_random_keeps_requested_count_and_reaches_tail() {
        let mut values: Vec<String> = (0..50).map(|i| format!("v{i}")).collect();
        let mut rng = RNG_SEED;
        retain_random(&mut values, 7, &mut rng);
        assert_eq!(values.len(), 7);
        let mut sorted = values.clone();
        sorted.sort();
        sorted.dedup();
        assert_eq!(sorted.len(), 7);

        let mut seen_tail = false;
        for seed in 0..32u64 {
            let mut vals: Vec<String> = (0..50).map(|i| format!("v{i}")).collect();
            let mut r = RNG_SEED ^ seed;
            retain_random(&mut vals, 5, &mut r);
            if vals
                .iter()
                .any(|v| v.trim_start_matches('v').parse::<usize>().unwrap() >= 25)
            {
                seen_tail = true;
                break;
            }
        }
        assert!(seen_tail);
    }
}
