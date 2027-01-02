# Release & Model Promotion

This runbook covers cutting a FineType release, moving the DuckDB extension to a new DuckDB version, and promoting a newly trained default model to Hugging Face and CI.

## Runtime Dependency: the `duckdb` CLI

`profile` and `validate` shell out to the external `duckdb` CLI for all CSV and Parquet ingestion, so `duckdb` is a hard runtime dependency on `PATH`. The Homebrew formula template (`.github/workflows/release.yml`) declares `depends_on "duckdb"`. Because this is a shell-out rather than a static link, the cross-platform release build links no `libduckdb` and does not face the Windows/MSVC amalgamation risk that applies to a bundled `duckdb` crate pin bump. Any CI job running `profile` or `validate` end to end installs the `duckdb` CLI (the smoke job does).

## Where macOS Is Built

Pull requests, pushes to `main`, and scheduled workflows start no jobs on GitHub-hosted Macs. Only a version tag does: `release.yml` builds the macOS CLI binaries, and `MainDistributionPipeline.yml` adds the `osx_arm64` and `osx_amd64` extension builds on tag runs. Untagged runs of `MainDistributionPipeline.yml` build the three Linux and Windows extension binaries, so the stamp job expects three binaries on untagged runs and five on a tag. `weekly-duckdb-compat.yml` builds no macOS binary, and `weekly-readme-version-table.yml` re-measures `docs/DEVELOPMENT.md`'s DuckDB version table on Linux (on 2026-11-18 a Linux measurement matched every row taken on `osx_arm64`).

GitHub's free plan caps concurrent macOS jobs at five across the organisation, so hosted CI covers Linux and Windows while macOS checks run locally during development and on release tags before publication.

No macOS 27 host loads the extension before publication. The tag build runs SQL tests on `osx_arm64` under macOS 15 (which does not enforce string-table alignment) and runs none on cross-compiled `osx_amd64`. On tags, `scripts/check_extension_stamp.py` therefore inspects the macOS binary bytes and refuses any library whose string table is misaligned for macOS 27 (exit `10`), while passing misaligned libraries compiled with an SDK older than 27.0. Command-line executables are not checked because macOS runs misaligned executables.

## What a Release Tag Must Be

A pushed tag starts a release only when it matches `v[0-9]+.[0-9]+.[0-9]+` (for example, `v0.6.63`). Both `release.yml` and `MainDistributionPipeline.yml` filter on that pattern, so tags such as `v19-train-state` or `v0.7.0-rc1` start neither workflow.

`MainDistributionPipeline.yml` builds all five extension binaries on version tags, and the three Linux and Windows binaries on pushes to `main` and on pull requests touching paths the extension build reads: `crates/finetype-duckdb`, `crates/finetype-duckdb-sys`, `crates/finetype-checksum`, `crates/finetype-core`, `crates/finetype-model`, `labels/`, `models/default`, `test/sql/`, `test/data/`, `Cargo.toml`, `Cargo.lock`, `rust-toolchain.toml`, `.cargo/`, `Makefile`, `.github/model-revision`, `extension-ci-tools`, `.gitmodules`, `scripts/check_extension_stamp.py`, or the workflow itself. Adding a new workspace crate to the extension's dependency graph requires adding it to that `paths` filter. No required check comes from this workflow, so a pull request it skips can still merge.

A version tag must pass `release.yml`'s first job, `tag-guard`, before any build or publish job starts. `scripts/check_release_tag.py` refuses the tag when:

- the tag is not a valid `vX.Y.Z` version (exit `3`);
- the tag version differs from `[workspace.package].version` in `Cargo.toml` (exit `4`);
- `CHANGELOG.md` has no `## [X.Y.Z]` heading for that version (exit `5`), or the section under that heading is empty (exit `6`).

The GitHub release body is extracted directly from that `CHANGELOG.md` section and passed to `Create release` as a job output (GitHub auto-generated notes are disabled). Write the changelog entry before tagging.

Pull requests verify this contract ahead of tagging: `ci.yml`'s `doc-surface` job runs `scripts/check_release_tag.py --wiring` (checking workflow tag filters, the guard step, and release-body wiring) and `--release-rehearsal` (running the `tag-guard` command against a scratch copy of the tree with the current version and each refusal case). `--self-test` mutates each condition and verifies the check refuses. Earlier versions without changelog entries are not backfilled; the guard reads only the version being tagged.

## Moving to a New DuckDB Release

The DuckDB extension loads on one DuckDB release at a time because it registers through DuckDB's unstable v2 C API (see "One DuckDB release per build" in [DEVELOPMENT.md](DEVELOPMENT.md#duckdb-extension-build)). When DuckDB ships a new release, `weekly-duckdb-compat.yml` opens an issue. Update in one pull request:

1. **Vendor the headers.** Copy `src/include/duckdb_v2.h`, `src/include/duckdb_extension_v2.h`, and `LICENSE` from DuckDB at the new tag into `crates/finetype-duckdb-sys/vendor/` byte for byte, and update the tag, commit, and date in `vendor/SOURCE.txt`.
2. **Regenerate the bindings.** Run `scripts/regenerate_duckdb_v2_bindings.sh` and inspect the diff of `crates/finetype-duckdb-sys/src/bindings.rs`; any changed signature called by `crates/finetype-duckdb/src/capi.rs` requires a matching code update.
3. **Update every version pin** to the new tag: `API_VERSION` in `crates/finetype-duckdb-sys/src/lib.rs`, `MIN_DUCKDB_VERSION` in `crates/finetype-duckdb/src/lib.rs` (the build fails if they disagree), `TARGET_DUCKDB_VERSION` in `Makefile`, `duckdb_version` in `MainDistributionPipeline.yml` and `release.yml`, `EXTENSION_DUCKDB_VERSION` in `release.yml`, the artefact name pattern in `MainDistributionPipeline.yml`, and the `duckdb` CLI downloads in `release.yml` and `ci.yml` (`doc-surface`, `check`, `smoke`, and `label-stability` jobs). Run `git grep -n 'v2\.0\.1'` to locate every pin.
4. **Run the gates** against the new DuckDB CLI: `make build-extension`, `make check-docs`, `make check-extension-readonly`, and `make configure release test_release` (which runs `test/sql`).
5. **Release, then update the community registry entry** to the released commit. The community registry builds one FineType commit per DuckDB version, leaving older DuckDB versions on their existing builds.

If `extension-ci-tools` publishes a tag or branch for the new DuckDB release, update the submodule and the two workflow pins in the same pull request.

## Model Promotion Flow

CI is decoupled from the `models/default` symlink so every workflow and build resolves the same pinned model and Hugging Face commit. Promote a new default model in four steps:

1. **Publish to Hugging Face:** upload the trained model directory to `meridian-online/finetype-model` (pack the value encoder to F16 first; see Step 0 below).
2. **Bump the pins:** update `FINETYPE_CI_MODEL` in `.github/workflows/ci.yml` and `.github/workflows/release.yml`, `DEFAULT_MODEL` in `crates/finetype-cli/build.rs`, and the `models/<new-model>/` line in `.gitignore`.
3. **Flip `models/default`:** run `ln -sfn <new-model> models/default`.
4. **Move the revision pin:** set `.github/model-revision` to the Hugging Face commit hash containing the upload.

Ship steps 2 to 4 in one pull request. CI fails if any of the five pins disagrees with `models/default`, and CI downloads from the pinned commit, so step 1 must finish before step 2 or CI returns HTTP 404.

**The revision pin.** Every model download in CI, release builds, and the DuckDB extension fetches the exact commit recorded in `.github/model-revision`, never Hugging Face `main`. `.github/scripts/download-model.sh` refuses branch names there, `crates/finetype-duckdb/build.rs` compiles both `.github/model-revision` and `models/default` into the extension (so the extension downloads the same model and dual encoders as the CLI), and `Makefile` exports the commit to `make test_release` as `FINETYPE_MODEL_REVISION`. Setting `FINETYPE_MODEL_REVISION` overrides the compiled-in pin, and `FINETYPE_MODEL_DIR` bypasses Hugging Face completely. Any change uploaded to Hugging Face (including a new validation snapshot or encoder file) requires moving `.github/model-revision`.

**Quality gates before promotion.** A candidate model clears the promotion scoreboard before flipping pins: gold-anchor efficacy -> destination-drift proxy pre-check -> gold corpus and rare-type scoreboard -> representative accuracy (advisory) -> external-data band (advisory) -> paired-disagreement gate (advisory, model retrains only) -> corpus-honest gate (blocking).

- The **representative band** (`eval/repr/representative_corpus.tsv`, scored with `score_gold_anchor.py ... --reframe`) reports the candidate-vs-baseline delta alongside gold and flags a drop as advisory, never blocking on its own.
- The **external-data band** (`scripts/external_band.py` over `eval/datasets/gold_external/`, held labels derived from `gold_corpus.tsv`) profiles unseen external tables and reports the same advisory delta.
- The **paired-disagreement gate** (`scripts/paired_disagreement_gate.py`; see [PAIRED_DISAGREEMENT_GATE.md](PAIRED_DISAGREEMENT_GATE.md)) evaluates a stratified sample of disagreements with a blind panel, reports a 95% win-rate interval, and waits on the project owner's review of `spot_check.tsv`.
- Only **gold** and the **corpus-honest relocation gate** block promotion.

The pin check (`.github/scripts/check-ci-model-drift.sh`) fails the `Model pins agree` job whenever `models/default`, `FINETYPE_CI_MODEL` in `ci.yml` and `release.yml`, `DEFAULT_MODEL` in `crates/finetype-cli/build.rs`, or the `models/<name>/` line in `.gitignore` disagree. Run `.github/scripts/check-ci-model-drift.sh --self-test` to exercise it over scratch trees.

### Step 0: Pack encoders in half precision before uploading

A Model2Vec encoder's `model.safetensors` is a lookup table, not a trained graph. `Model2VecResources::from_bytes` up-casts it to F32 before embedding any token, so F16 storage is transparent to inference while halving download size, `include_bytes!` payload size in the release binary, and resident parse memory. The `models/model2vec` header encoder already ships as F16; convert the value encoder before uploading:

```bash
scripts/encoder_dtype.py inspect models/<model>/value_model2vec/model.safetensors
scripts/encoder_dtype.py to-f16 models/<model>/value_model2vec/model.safetensors
```

The script exits `1` without writing if any value overflows F16 to `inf`, reports values rounding to zero, and is a no-op on files already stored in F16. Rounding uses IEEE round-half-to-even via Python's `struct`, producing identical bytes across laptops and CI runners.

Measured on `m2v8m-s43` (`osx_arm64`): the encoder file shrinks from 30,236,760 to 15,118,424 bytes, and the release binary shrinks from 67,388,816 to 52,148,240 bytes (-22.6%). The extra 122,240-byte binary reduction comes from one 4,096-byte page boundary in 16 KB-aligned `__TEXT` plus 118,144 bytes of fewer SHA-256 code-signature page hashes in `__LINKEDIT`. Full measurements live in `evidence/half-precision-value-encoder.md`.

Re-run the gold evaluation on the converted artefact through the real `profile` path (`scripts/score_gold_anchor.py predict ... --binary ./target/release/finetype`, pointing `FINETYPE_MODEL` at each variant) to verify labels did not move.

Understand what `predict` checks: it writes `file_content_sha256`, `column_name`, `predicted_label`, and an empty `confidence` column (because `_profile_column` returns only `x-finetype-label`). Identical prediction files prove label invariance only; confidence, quality band, runner-up, disambiguation, and detected locale can shift without changing that file's SHA-256. Under F16 on `gold-2026-07-14`, confidences shifted on 170 of 843 resolvable gold columns (maximum |delta| `0.0007`) with 0 label changes and 0 quality-band changes.

To verify whole-record stability, run `scripts/encoder_dtype_record_diff.py` (which profiles every gold column with `finetype profile -o csv` and diffs every emitted field; use `scripts/compare_composed_records.py` for fields Sharpen can move).

Three measurement pitfalls to avoid:

- **Run a same-binary repeat first when diffing whole records.** Although `detect_locale_from_validation` now omits locale on ties so `detected_locale` is deterministic across runs, a same-binary repeat establishes the noise floor before attributing any field change to dtype conversion.
- **Do not use the fast corpus-honest gate to test an encoder change.** `scripts/corpus_honest_gate_fast.sh` builds a single raw-Sense cache from the candidate binary and resharpens it with both binaries; `resharpen` never runs the value encoder, so both arms share identical encoder output and pass by construction.
- **`resharpen` reads the taxonomy from `labels/` in the working directory**, not from the binary. Running from an older checkout changes labels and looks like nondeterminism; pin the taxonomy directory explicitly with `--taxonomy <dir>` when running across checkouts.

Always re-score through `profile` rather than the offline `predict_multibranch` scorer. `predict_multibranch` reads precomputed branch features from an FTMB file, so for models without a `value_attention` block (including `m2v8m-s43`, where `value_embed_model` is resolved by the inference loader) it never opens the value encoder at all.

See [DEVELOPMENT.md](DEVELOPMENT.md#model-name-env-vars) for the model-selection environment variables (`FINETYPE_CI_MODEL`, `FINETYPE_MODEL`, `FINETYPE_MODEL_DIR`, and `FINETYPE_MODEL_REVISION`).
