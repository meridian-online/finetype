//! Column-level constants shared by the `finetype_profile` and `finetype_detail` aggregates.
//!
//! Both aggregates live in `profile_agg.rs` and share one state per group: an
//! independent seeded Algorithm R reservoir of up to [`PROFILE_SAMPLE_CAP`]
//! values per model-classified leaf, plus per-node non-null observation
//! counters and the first header hint the group saw. `finetype_profile`
//! finalises that state into a three-field `STRUCT`; `finetype_detail`
//! finalises the same state into a JSON string (formatted via `detail_json.rs`)
//! covering both flat columns and recursive nested containers.

/// Sample cap per model-classified leaf for the `finetype_profile` and
/// `finetype_detail` aggregates. The classifier pools `sample_size` (100)
/// values, so keeping more is wasted work: each leaf holds at most this many
/// values however many rows it sees, which lets the aggregate run over a whole
/// column without materialising it.
pub const PROFILE_SAMPLE_CAP: usize = 100;
