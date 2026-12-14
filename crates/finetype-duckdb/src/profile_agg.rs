//! `finetype_profile` and `finetype_detail` as true DuckDB aggregates.
//!
//! `SELECT finetype_profile(email) FROM people` is the call a reader reaches for
//! first. It is an aggregate: DuckDB pools the column's values into one state
//! per group and hands the pooled sample to the classifier once, which is
//! exactly the shape the column-oriented model wants.
//!
//! `SELECT finetype_detail(email) FROM people` is the question asked straight after
//! it: why that type, and what else it could have been. It is the same
//! aggregate with a different finalize — same state, same reservoir, same
//! seeded sampling, same header capture — so the explanation it returns is of
//! the verdict `finetype_profile` gave over the same rows, not of a different sample.
//! Its finalize writes the full classification as a JSON string (`type`,
//! `confidence`, `duckdb_type`, `samples`, `votes`, and `disambiguation` when a
//! rule fired) where `finetype_profile`'s writes three fields of it.
//!
//! ## Registration shape
//!
//! Each aggregate has ONE signature, `(col VARCHAR, header VARCHAR)`, with
//! `header` optional and defaulting to NULL. DuckDB's v2 C API refuses a second
//! aggregate registered at a name it already holds (`GetAlterInfo not
//! implemented for this type`, measured on DuckDB 2.0.1) and has no function
//! sets, so two arities cannot be two overloads. One signature with an optional
//! parameter keeps both call shapes, `finetype_profile(col)` and
//! `finetype_profile(col, header)`, and `update` receives a header vector
//! either way: all NULL when the caller left it out.
//!
//! An aggregate also cannot take a name a SCALAR already holds, which is why
//! `finetype_profile` is not a scalar over `LIST`. A table macro at the same
//! name is fine: DuckDB routes by call position, so `FROM finetype_profile('t')`
//! binds the macro and `finetype_profile(col)` in a projection binds this
//! aggregate.
//!
//! ## Two things the callbacks must do that are not obvious
//!
//! **`combine` has to carry the header across.** DuckDB's final combine merges
//! each group's accumulated state into a freshly initialised state that never
//! saw a row, so a header captured during `update` is lost unless `combine`
//! propagates it source → target. It copies rather than moves: the same source
//! may be combined again, and is destroyed either way.
//!
//! **The merge has to respect how much each side saw.** Two capped samples are
//! not interchangeable — one may summarise a thousand rows and the other three.
//! Merging by concatenate-and-truncate biases the result toward whichever
//! partial state was merged first. Each side instead contributes a share of the
//! cap proportional to the row count behind it, drawn without replacement, so
//! every value in the group keeps roughly the same chance of reaching the
//! classifier however DuckDB happened to partition the scan.
//!
//! ## An aggregate-level `ORDER BY`
//!
//! `finetype_profile(col ORDER BY col)` and `finetype_detail(col ORDER BY col)`
//! work. DuckDB's sorted-aggregate path hands `update` the same state for many
//! rows, which the v2 API says outright (row `i` belongs to state `i`, and
//! different rows may share a state) and this `update` reads per row.
//! `test/sql/finetype_order_by.test` runs both aggregates under one. On
//! DuckDB 1.5 the same query read out of bounds inside DuckDB
//! (duckdb/duckdb#21537, fixed in 2.0 by duckdb/duckdb#26455); that is a note
//! about the builds DuckDB 1.5 users still have, not about this one.

use crate::capi::{
    self, run_callback, AggregateCallbacks, AggregateFunction, Finalize, Parameter, Registrar,
    Update,
};
use crate::column_fn::{format_column_result_json, PROFILE_SAMPLE_CAP};
use crate::{for_each_name, get_column_classifier, type_mapping};

use finetype_duckdb_sys::{
    duckdb_v2_aggregate_function_combine_info_handle,
    duckdb_v2_aggregate_function_destroy_info_handle,
    duckdb_v2_aggregate_function_finalize_info_handle,
    duckdb_v2_aggregate_function_init_info_handle, duckdb_v2_aggregate_function_size_info_handle,
    duckdb_v2_aggregate_function_update_info_handle, duckdb_v2_error_info_handle,
};
use finetype_model::ColumnResult;
use std::panic::AssertUnwindSafe;

/// Stamped into every state by `init` and checked by every other callback, so a
/// state that was never initialised is visibly different from one that was.
const PROFILE_MAGIC: u64 = 0x4654_5052_4F46_0001;

/// Fixed seed. Sampling decisions are then reproducible for a given sequence of
/// callback calls, which is as deterministic as an aggregate can be — DuckDB
/// decides how a scan is partitioned, and that is not ours to fix.
const RNG_SEED: u64 = 0x9E37_79B9_7F4A_7C15;

/// The answer for a group with nothing classifiable in it.
const UNKNOWN_LABEL: &str = "unknown";
const UNKNOWN_DUCKDB_TYPE: &str = "VARCHAR";
/// `finetype_detail`'s answer for the same group.
const UNKNOWN_DETAIL_JSON: &str =
    r#"{"type":"unknown","confidence":0.0,"duckdb_type":"VARCHAR","samples":0}"#;

/// Per-group aggregate state.
///
/// DuckDB hands out raw, uninitialised memory of `state_size` bytes, so
/// everything here is a plain machine word and the growable parts live behind
/// owning raw pointers that `init` nulls and the destructor frees.
#[repr(C)]
struct ProfileState {
    /// `PROFILE_MAGIC` once `init` has run.
    inited: u64,
    /// Owning pointer to the reservoir, or null before the first value.
    sample: *mut Vec<String>,
    /// Owning pointer to the header hint, or null if the group has not seen a
    /// non-empty one.
    header: *mut String,
    /// Every non-empty value the group has seen, not just the kept ones. The
    /// merge needs it to weight the two sides.
    seen: u64,
    /// Sampling PRNG.
    rng: u64,
}

// ═══════════════════════════════════════════════════════════════════════════════
// SAMPLING
// ═══════════════════════════════════════════════════════════════════════════════

/// SplitMix64. Small, seedable and dependency-free; the sampling here needs
/// spread, not cryptographic quality.
fn next_u64(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// Keep the first `k` elements of a uniformly drawn subset, in place.
///
/// Partial Fisher-Yates: each of the first `k` slots takes a uniform pick from
/// the not-yet-chosen tail, so every element has the same chance of surviving.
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

/// Offer one value to a group's reservoir (Algorithm R).
///
/// # Safety
/// `state` must point at an initialised `ProfileState`.
unsafe fn reservoir_push(state: &mut ProfileState, value: String) {
    if state.sample.is_null() {
        state.sample = Box::into_raw(Box::new(Vec::with_capacity(PROFILE_SAMPLE_CAP)));
    }
    let sample = &mut *state.sample;
    state.seen += 1;
    if sample.len() < PROFILE_SAMPLE_CAP {
        sample.push(value);
        return;
    }
    let slot = (next_u64(&mut state.rng) % state.seen) as usize;
    if slot < PROFILE_SAMPLE_CAP {
        sample[slot] = value;
    }
}

/// Fold `source`'s reservoir into `target`'s, weighting each side by how many
/// values it stands for.
///
/// # Safety
/// Both must point at initialised `ProfileState`s.
unsafe fn merge_reservoirs(target: &mut ProfileState, source: &ProfileState) {
    let source_sample: &[String] = if source.sample.is_null() {
        &[]
    } else {
        let owned: &Vec<String> = &*source.sample;
        &owned[..]
    };
    if source_sample.is_empty() {
        target.seen += source.seen;
        return;
    }
    if target.sample.is_null() {
        target.sample = Box::into_raw(Box::new(Vec::with_capacity(PROFILE_SAMPLE_CAP)));
    }
    let target_sample = &mut *target.sample;

    if target_sample.len() + source_sample.len() <= PROFILE_SAMPLE_CAP {
        target_sample.extend_from_slice(source_sample);
        target.seen += source.seen;
        return;
    }

    let total = target.seen.saturating_add(source.seen).max(1);
    let mut from_source =
        ((PROFILE_SAMPLE_CAP as u128 * source.seen as u128) / total as u128) as usize;
    from_source = from_source.min(source_sample.len());
    let mut from_target = PROFILE_SAMPLE_CAP - from_source;
    if from_target > target_sample.len() {
        let spare = from_target - target_sample.len();
        from_target = target_sample.len();
        from_source = (from_source + spare).min(source_sample.len());
    }

    let mut rng = target.rng;
    retain_random(target_sample, from_target, &mut rng);
    let mut taken = source_sample.to_vec();
    retain_random(&mut taken, from_source, &mut rng);
    target_sample.extend(taken);
    target.rng = rng;
    target.seen += source.seen;
}

// ═══════════════════════════════════════════════════════════════════════════════
// CALLBACKS
// ═══════════════════════════════════════════════════════════════════════════════

unsafe extern "C" fn profile_state_size(
    info: duckdb_v2_aggregate_function_size_info_handle,
    err: *mut duckdb_v2_error_info_handle,
) {
    // SAFETY: `info` and `err` are the handles DuckDB passed this callback.
    unsafe { run_callback(err, || capi::set_state_size::<ProfileState>(info)) }
}

unsafe extern "C" fn profile_init(
    info: duckdb_v2_aggregate_function_init_info_handle,
    err: *mut duckdb_v2_error_info_handle,
) {
    // SAFETY: `info` and `err` are the handles DuckDB passed this callback, and
    // each state points at `size_of::<ProfileState>()` bytes of raw memory,
    // which is written field by field without reading it first.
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
                    sample: std::ptr::null_mut(),
                    header: std::ptr::null_mut(),
                    seen: 0,
                    rng: RNG_SEED,
                });
            }
            Ok(())
        })
    }
}

/// `header` is declared optional, so DuckDB passes a second vector on every
/// call, all NULL when the caller left it out. Whether it is there is still
/// read off the argument count rather than assumed.
unsafe extern "C" fn profile_update(
    info: duckdb_v2_aggregate_function_update_info_handle,
    err: *mut duckdb_v2_error_info_handle,
) {
    // SAFETY: `info` and `err` are the handles DuckDB passed this callback;
    // every non-NULL state was initialised by `profile_init`, which the magic
    // check confirms before it is used.
    unsafe {
        run_callback(err, || {
            let update = Update::<ProfileState>::new(info)?;
            let columns = update.arg_count()?;
            if columns == 0 {
                return Ok(());
            }
            let values = update.varchar_arg(0)?;
            let headers = if columns >= 2 {
                Some(update.varchar_arg(1)?)
            } else {
                None
            };

            for (row, value) in values.iter().enumerate() {
                let state = update.states.get(row);
                if state.is_null() || (*state).inited != PROFILE_MAGIC {
                    continue;
                }
                if let Some(text) = value {
                    let trimmed = finetype_core::fast_path::trim_sample(text);
                    if !trimmed.is_empty() {
                        reservoir_push(&mut *state, trimmed.to_string());
                    }
                }
                // First non-empty header a group sees wins. A NULL or empty
                // hint is not a hint, and a group whose first row carries one
                // is still entitled to the next row's.
                if (*state).header.is_null() {
                    if let Some(Some(hint)) = headers.as_ref().map(|headers| &headers[row]) {
                        if !hint.is_empty() {
                            (*state).header = Box::into_raw(Box::new(hint.clone()));
                        }
                    }
                }
            }
            Ok(())
        })
    }
}

unsafe extern "C" fn profile_combine(
    info: duckdb_v2_aggregate_function_combine_info_handle,
    err: *mut duckdb_v2_error_info_handle,
) {
    // SAFETY: as for `profile_update`.
    unsafe {
        run_callback(err, || {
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
                // Copy, never move: the same source may be combined again, and
                // will be destroyed whether it was or not. A disagreement
                // degrades to the target's hint rather than throwing — GROUP BY
                // ROLLUP legitimately merges groups with different headers into
                // a grand-total row.
                if (*target_state).header.is_null() && !(*source_state).header.is_null() {
                    let carried = (*(*source_state).header).clone();
                    (*target_state).header = Box::into_raw(Box::new(carried));
                }
                merge_reservoirs(&mut *target_state, &*source_state);
            }
            Ok(())
        })
    }
}

/// What classifying one group came to. Both finalizes read this, so
/// `finetype_profile` and `finetype_detail` over the same rows are one classification.
enum Verdict {
    /// Nothing classifiable reached the group.
    Empty,
    /// The classifier returned an error or panicked; the message says which.
    Failed(String),
    Classified(Box<ColumnResult>),
}

/// Classify one group's reservoir, with its header hint if it captured one.
///
/// # Safety
/// `state` must point at an initialised `ProfileState`, or be null.
unsafe fn classify_state(state: *const ProfileState) -> Verdict {
    if state.is_null() || (*state).inited != PROFILE_MAGIC || (*state).sample.is_null() {
        return Verdict::Empty;
    }
    let sample: &Vec<String> = &*(*state).sample;
    if sample.is_empty() {
        return Verdict::Empty;
    }
    let header = if (*state).header.is_null() {
        None
    } else {
        Some((*(*state).header).clone())
    };

    // The classifier loads a model on first use and can fail. This is a C
    // callback, so an unwind past it would abort the process — a degraded
    // answer is strictly better than a dead session.
    let classified = std::panic::catch_unwind(AssertUnwindSafe(|| {
        let classifier = get_column_classifier();
        match header {
            Some(hint) => classifier.classify_column_with_header(sample, &hint),
            None => classifier.classify_column(sample),
        }
    }));

    match classified {
        Ok(Ok(result)) => Verdict::Classified(Box::new(result)),
        Ok(Err(error)) => Verdict::Failed(error.to_string()),
        Err(_) => Verdict::Failed("the classifier panicked".to_string()),
    }
}

/// `finetype_profile`'s three fields. A group that could not be classified is
/// `unknown`, not an error.
fn profile_fields(verdict: Verdict) -> (String, f64, String) {
    match verdict {
        Verdict::Classified(result) => {
            let result = *result;
            let duckdb_type = type_mapping::to_duckdb_type(&result.label).to_string();
            (result.label, result.confidence as f64, duckdb_type)
        }
        Verdict::Empty | Verdict::Failed(_) => (
            UNKNOWN_LABEL.to_string(),
            0.0,
            UNKNOWN_DUCKDB_TYPE.to_string(),
        ),
    }
}

/// `finetype_detail`'s JSON string. A failure keeps the `unknown` shape and adds an
/// `error` key naming why, so the explanation call explains its own failure.
fn detail_json(verdict: Verdict) -> String {
    match verdict {
        Verdict::Classified(result) => format_column_result_json(&result),
        Verdict::Empty => UNKNOWN_DETAIL_JSON.to_string(),
        Verdict::Failed(message) => format!(
            r#"{{"type":"unknown","confidence":0.0,"duckdb_type":"VARCHAR","samples":0,"error":{}}}"#,
            serde_json::Value::String(message)
        ),
    }
}

unsafe extern "C" fn detail_finalize(
    info: duckdb_v2_aggregate_function_finalize_info_handle,
    err: *mut duckdb_v2_error_info_handle,
) {
    // SAFETY: `info` and `err` are the handles DuckDB passed this callback, and
    // the result is VARCHAR by the registered return type.
    unsafe {
        run_callback(err, || {
            let finalize = Finalize::<ProfileState>::new(info)?;
            let mut output = finalize.output();
            for i in 0..finalize.states.len() {
                let json = detail_json(classify_state(finalize.states.get(i)));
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
    // SAFETY: `info` and `err` are the handles DuckDB passed this callback, and
    // the result is the STRUCT of `PROFILE_RETURNS` by the registered return
    // type, whose fields are written in that order.
    unsafe {
        run_callback(err, || {
            let finalize = Finalize::<ProfileState>::new(info)?;
            let mut type_child = finalize.struct_child(0)?;
            let mut confidence_child = finalize.struct_child(1)?;
            let mut duckdb_type_child = finalize.struct_child(2)?;
            for i in 0..finalize.states.len() {
                let (label, confidence, duckdb_type) =
                    profile_fields(classify_state(finalize.states.get(i)));
                type_child.set_varchar(i, &label)?;
                confidence_child.set_double(i, confidence)?;
                duckdb_type_child.set_varchar(i, &duckdb_type)?;
            }
            Ok(())
        })
    }
}

/// Frees what each state owns. DuckDB ignores an error reported from here.
unsafe extern "C" fn profile_destroy(
    info: duckdb_v2_aggregate_function_destroy_info_handle,
    err: *mut duckdb_v2_error_info_handle,
) {
    // SAFETY: as for `profile_update`; each owning pointer is nulled once
    // freed, so a state destroyed twice is freed once.
    unsafe {
        run_callback(err, || {
            let states = capi::destroy_states::<ProfileState>(info)?;
            for i in 0..states.len() {
                let state = states.get(i);
                if state.is_null() || (*state).inited != PROFILE_MAGIC {
                    continue;
                }
                if !(*state).sample.is_null() {
                    drop(Box::from_raw((*state).sample));
                    (*state).sample = std::ptr::null_mut();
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

/// The shape `profile_finalize` writes, and the one the table macro projects
/// out of.
const PROFILE_RETURNS: &str =
    r#"STRUCT("type" VARCHAR, "confidence" DOUBLE, "duckdb_type" VARCHAR)"#;

/// `finetype_detail`'s JSON string.
const DETAIL_RETURNS: &str = "VARCHAR";

/// The value column, and the header hint a caller may leave out.
const PARAMETERS: [Parameter; 2] = [
    Parameter::required("col", "VARCHAR"),
    Parameter::optional("header", "VARCHAR"),
];

/// The callbacks both aggregates share, around the finalize that differs. The
/// common state, `update`, `combine` and destructor are what make
/// `finetype_detail` explain the verdict `finetype_profile` gave rather than
/// one drawn from a different sample.
fn callbacks(
    finalize: unsafe extern "C" fn(
        duckdb_v2_aggregate_function_finalize_info_handle,
        *mut duckdb_v2_error_info_handle,
    ),
) -> AggregateCallbacks {
    AggregateCallbacks {
        bind: None,
        size: profile_state_size,
        init: profile_init,
        update: profile_update,
        combine: profile_combine,
        finalize,
        destroy: profile_destroy,
    }
}

/// Register `finetype_profile` and `finetype_detail`, each as
/// `(col VARCHAR, header VARCHAR)` with `header` optional, and each again
/// under its deprecated `ft_` name.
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
                // Deliver NULLs to `update` instead of filtering the row out.
                // Without this DuckDB drops any row where ANY argument is
                // NULL, so `finetype_profile(v)`, whose header defaults to
                // NULL, would see no rows at all.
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

    fn state(seen: u64, values: &[&str]) -> ProfileState {
        ProfileState {
            inited: PROFILE_MAGIC,
            sample: Box::into_raw(Box::new(
                values.iter().map(|v| (*v).to_string()).collect::<Vec<_>>(),
            )),
            header: std::ptr::null_mut(),
            seen,
            rng: RNG_SEED,
        }
    }

    unsafe fn free(state: &mut ProfileState) {
        if !state.sample.is_null() {
            drop(Box::from_raw(state.sample));
            state.sample = std::ptr::null_mut();
        }
        if !state.header.is_null() {
            drop(Box::from_raw(state.header));
            state.header = std::ptr::null_mut();
        }
    }

    #[test]
    fn reservoir_keeps_every_value_until_the_cap() {
        let mut s = state(0, &[]);
        unsafe {
            free(&mut s);
            s.sample = std::ptr::null_mut();
            for i in 0..PROFILE_SAMPLE_CAP {
                reservoir_push(&mut s, format!("v{i}"));
            }
            assert_eq!((*s.sample).len(), PROFILE_SAMPLE_CAP);
            assert_eq!(s.seen, PROFILE_SAMPLE_CAP as u64);
            free(&mut s);
        }
    }

    #[test]
    fn reservoir_never_grows_past_the_cap() {
        let mut s = state(0, &[]);
        unsafe {
            free(&mut s);
            s.sample = std::ptr::null_mut();
            for i in 0..(PROFILE_SAMPLE_CAP * 40) {
                reservoir_push(&mut s, format!("v{i}"));
            }
            assert_eq!((*s.sample).len(), PROFILE_SAMPLE_CAP);
            assert_eq!(s.seen, (PROFILE_SAMPLE_CAP * 40) as u64);
            free(&mut s);
        }
    }

    #[test]
    fn reservoir_reaches_past_the_first_cap_values() {
        // Algorithm R must evict. If it never did, the sample would be exactly
        // the first PROFILE_SAMPLE_CAP values and this would find none of the
        // later ones.
        let mut s = state(0, &[]);
        unsafe {
            free(&mut s);
            s.sample = std::ptr::null_mut();
            for i in 0..(PROFILE_SAMPLE_CAP * 10) {
                reservoir_push(&mut s, format!("v{i}"));
            }
            let late = (*s.sample)
                .iter()
                .filter(|v| {
                    v.trim_start_matches('v').parse::<usize>().unwrap() >= PROFILE_SAMPLE_CAP
                })
                .count();
            assert!(late > 0, "reservoir kept only the first values");
            free(&mut s);
        }
    }

    #[test]
    fn merge_of_two_small_samples_keeps_both_whole() {
        let mut target = state(3, &["a", "b", "c"]);
        let source = state(2, &["d", "e"]);
        unsafe {
            merge_reservoirs(&mut target, &source);
            let merged = &*target.sample;
            assert_eq!(merged.len(), 5);
            assert_eq!(target.seen, 5);
            for v in ["a", "b", "c", "d", "e"] {
                assert!(merged.iter().any(|m| m == v), "{v} was dropped");
            }
            let mut source = source;
            free(&mut target);
            free(&mut source);
        }
    }

    #[test]
    fn merge_caps_the_result() {
        let big: Vec<String> = (0..PROFILE_SAMPLE_CAP).map(|i| format!("t{i}")).collect();
        let other: Vec<String> = (0..PROFILE_SAMPLE_CAP).map(|i| format!("s{i}")).collect();
        let mut target = state(1_000, &big.iter().map(|v| v.as_str()).collect::<Vec<_>>());
        let source = state(1_000, &other.iter().map(|v| v.as_str()).collect::<Vec<_>>());
        unsafe {
            merge_reservoirs(&mut target, &source);
            assert_eq!((*target.sample).len(), PROFILE_SAMPLE_CAP);
            assert_eq!(target.seen, 2_000);
            let mut source = source;
            free(&mut target);
            free(&mut source);
        }
    }

    #[test]
    fn merge_weights_each_side_by_what_it_saw() {
        // A partial state standing for a handful of rows must not displace one
        // standing for thousands. Concatenate-and-truncate would keep all 100
        // of whichever side went first; proportional allocation keeps the tiny
        // side's contribution tiny.
        let big: Vec<String> = (0..PROFILE_SAMPLE_CAP).map(|i| format!("t{i}")).collect();
        let small: Vec<String> = (0..PROFILE_SAMPLE_CAP).map(|i| format!("s{i}")).collect();
        let mut target = state(9_900, &big.iter().map(|v| v.as_str()).collect::<Vec<_>>());
        let source = state(100, &small.iter().map(|v| v.as_str()).collect::<Vec<_>>());
        unsafe {
            merge_reservoirs(&mut target, &source);
            let merged = &*target.sample;
            assert_eq!(merged.len(), PROFILE_SAMPLE_CAP);
            let from_source = merged.iter().filter(|v| v.starts_with('s')).count();
            assert_eq!(
                from_source,
                (PROFILE_SAMPLE_CAP * 100) / 10_000,
                "the small side's share should track its row count"
            );
            let mut source = source;
            free(&mut target);
            free(&mut source);
        }
    }

    #[test]
    fn merging_an_empty_source_still_carries_its_row_count() {
        let mut target = state(4, &["a", "b"]);
        let mut source = state(7, &[]);
        unsafe {
            merge_reservoirs(&mut target, &source);
            assert_eq!(target.seen, 11);
            assert_eq!((*target.sample).len(), 2);
            free(&mut target);
            free(&mut source);
        }
    }

    #[test]
    fn retain_random_keeps_the_requested_count() {
        let mut values: Vec<String> = (0..50).map(|i| format!("v{i}")).collect();
        let mut rng = RNG_SEED;
        retain_random(&mut values, 7, &mut rng);
        assert_eq!(values.len(), 7);
        let mut sorted = values.clone();
        sorted.sort();
        sorted.dedup();
        assert_eq!(sorted.len(), 7, "retain_random duplicated an element");
    }

    #[test]
    fn retain_random_can_reach_the_tail() {
        // A truncating implementation would only ever return the head.
        let mut seen_tail = false;
        for seed in 0..32u64 {
            let mut values: Vec<String> = (0..50).map(|i| format!("v{i}")).collect();
            let mut rng = RNG_SEED ^ seed;
            retain_random(&mut values, 5, &mut rng);
            if values
                .iter()
                .any(|v| v.trim_start_matches('v').parse::<usize>().unwrap() >= 25)
            {
                seen_tail = true;
                break;
            }
        }
        assert!(seen_tail, "retain_random never selected from the tail");
    }
}
