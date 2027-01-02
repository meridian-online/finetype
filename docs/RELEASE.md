# Release & Model Promotion

Reference for promoting a new model and cutting a release.

## Runtime dependency: the `duckdb` CLI (choice 0100, v0.6.32)

`profile` and `validate` shell out to the external `duckdb` CLI for all
CSV/Parquet ingestion, so it is a **hard runtime dependency** (on PATH). The
Homebrew formula template (`.github/workflows/release.yml`) declares
`depends_on "duckdb"`. This is a **shell-out, not a link** — the cross-platform
release build is unchanged (no `libduckdb` compile), so the Windows/MSVC
amalgamation risk that applies to a `duckdb` *pin bump* (see the binary-release
pre-flight) does **not** apply to ingestion. Any CI job that runs `profile`/
`validate` end-to-end must install the `duckdb` CLI (the smoke job does).

## Where macOS is built

A pull request, a push to `main` and a scheduled workflow start no job on a GitHub-hosted Mac. Only a release tag does: `release.yml` builds the macOS binaries, and `MainDistributionPipeline.yml` adds the `osx_arm64` and `osx_amd64` extension builds to its tag run. Its untagged runs build the three Linux and Windows extension binaries, and its stamp job expects three binaries there and five on a tag. `weekly-duckdb-compat.yml` builds no macOS binary, and `weekly-readme-version-table.yml` re-measures `docs/DEVELOPMENT.md`'s DuckDB version table on Linux; on 2026-11-18 a Linux measurement matched every row of the table taken on `osx_arm64`.

The project owner ruled this on 2026-11-18. GitHub's free plan runs at most five macOS jobs at a time across the whole organisation, and every other repository's runs queue behind them. Every development session already builds and tests on a Mac, so hosted CI covers Linux and Windows and the macOS check is local. A change that only breaks the macOS build therefore shows up on the developer's Mac or, failing that, on the release tag, before anything is published.

No macOS 27 machine loads the extension before it is published. The tag build runs the SQL tests on the `osx_arm64` extension on macOS 15, which does not enforce the string table's alignment, and runs none on `osx_amd64`, which it cross-compiles. So on the tag `scripts/check_extension_stamp.py` reads the macOS binaries' bytes and refuses one that macOS 27 would not load because its string table is misaligned (exit 10). It passes a misaligned library built with an SDK older than 27.0, which macOS accepts, and says so. Command-line binaries are not checked: macOS runs a misaligned executable.

## What a release tag must be

A pushed tag starts a release only when it is `v` followed by three dot-separated numbers, such as `v0.6.63`. Both `release.yml` and `MainDistributionPipeline.yml` filter their tag trigger on `v[0-9]+.[0-9]+.[0-9]+`, so a tag such as `v19-train-state` or `v0.7.0-rc1` starts neither workflow.

`MainDistributionPipeline.yml` builds all five extension binaries on every push to main and every version tag, but on a pull request only when the pull request changes something the build reads: the four crates the extension compiles (`finetype-duckdb`, `finetype-checksum`, `finetype-core`, `finetype-model`), `labels/`, `models/default`, `.github/model-revision`, `test/sql/`, the workspace manifests and toolchain files, the `Makefile`, `extension-ci-tools`, `scripts/check_extension_stamp.py` or the workflow itself. The list is the workflow's `paths` filter; a new workspace crate in the extension's dependencies has to be added to it. No required check comes from this workflow, so a pull request it skips can still merge.

A version tag then has to pass `release.yml`'s first job, `tag-guard`, before anything else runs. Every other job in the workflow waits on it, so a refusal stops the run before a binary is built, a release is created or the Homebrew formula is written. `scripts/check_release_tag.py` refuses when:

- the tag is not a version (exit 3), which is the second line of defence behind the trigger filter;
- the tag's number differs from `version` under `[workspace.package]` in `Cargo.toml` (exit 4);
- `CHANGELOG.md` has no `## [X.Y.Z]` heading for that number (exit 5), or the heading has nothing under it (exit 6).

The release body is that heading's section of `CHANGELOG.md`, passed from `tag-guard` to `Create release` as a job output. GitHub's generated notes are off. So the changelog entry is what readers of the release page see: write it before tagging, not after.

Pull requests check this without a tag. `ci.yml`'s `doc-surface` job runs `check_release_tag.py --wiring`, which reads both tag filters, the guard step and the release body out of the workflows, and `--release-rehearsal`, which executes the `tag-guard` job's own `run:` line against a copy of the tree with this tree's version and with each refusal. Both run on every pull request, so a version bump without its changelog heading fails before it can be tagged. `--self-test` mutates each of those and requires the check to refuse. What no check here can run is GitHub's own tag matching; `--wiring` reads the filter text, and the guard's exit 3 sits behind it.

Earlier versions with no changelog entry are not backfilled; the guard only reads the version being tagged.

## Moving to a new DuckDB release

The DuckDB extension loads on exactly one DuckDB release, because it registers through DuckDB's v2 C API, which is unstable (see "One DuckDB release per build" in [DEVELOPMENT.md](DEVELOPMENT.md#duckdb-extension-build)). When DuckDB ships a release, `INSTALL finetype FROM community` has no build for it until these steps are done and released. `weekly-duckdb-compat.yml` opens an issue when that happens. In one pull request:

1. **Vendor the headers.** Copy `src/include/duckdb_v2.h`, `src/include/duckdb_extension_v2.h` and `LICENSE` from DuckDB at the new tag into `crates/finetype-duckdb-sys/vendor/`, byte for byte, and update the tag, commit and date in `vendor/SOURCE.txt`.
2. **Regenerate the bindings.** `scripts/regenerate_duckdb_v2_bindings.sh`, then read the diff of `crates/finetype-duckdb-sys/src/bindings.rs`: a changed signature of a function `crates/finetype-duckdb/src/capi.rs` calls is a code change, not only a pin change.
3. **Move each version pin** to the new tag: `API_VERSION` in `crates/finetype-duckdb-sys/src/lib.rs`, `MIN_DUCKDB_VERSION` in `crates/finetype-duckdb/src/lib.rs` (the build fails if those two differ), `TARGET_DUCKDB_VERSION` in the `Makefile`, `duckdb_version` in `MainDistributionPipeline.yml` and `release.yml`, `EXTENSION_DUCKDB_VERSION` in `release.yml`, the artifact name pattern in `MainDistributionPipeline.yml`, and the `duckdb` CLI download in `release.yml` and in `ci.yml`'s `doc-surface`, `check`, `smoke` and `label-stability` jobs. `git grep -n 'v2\.0\.1'` finds them all.
4. **Run the gates** on that DuckDB's CLI: `make build-extension`, `make check-docs`, `make check-extension-readonly`, and `make configure release test_release`, which runs `test/sql`.
5. **Release, then move the registry entry** to the released commit. The registry builds one finetype commit for each DuckDB version it serves, so the releases already published for older DuckDB versions stay as they are.

If `extension-ci-tools` has a tag or branch for the new release, move the submodule and the two workflow pins to it in the same pull request.

## Promotion flow (new model → release)

After the v0.6.17 release we decoupled CI from the `models/default` symlink (see `spec 2026-04-20-ci-decouple-default-symlink`). The 4-step flow:

1. **Publish to HuggingFace** — upload the trained model directory to `meridian-online/finetype-model` on HF.
2. **Bump the pins** — `FINETYPE_CI_MODEL` in `.github/workflows/ci.yml` and `.github/workflows/release.yml` (workflow-level `env:` blocks), `DEFAULT_MODEL` in `crates/finetype-cli/build.rs`, and the `models/<new-model>/` line in `.gitignore`.
3. **Flip `models/default`** — `ln -sfn <new-model> models/default`.
4. **Move the revision pin** — set `.github/model-revision` to the HuggingFace commit that holds the upload (the model repository's commit history lists it).

Steps 2 to 4 ship in the same PR: CI fails while any of the five pins names a model other than `models/default`'s, and CI downloads from the pinned commit, so until step 4 it cannot see the new upload. Step 1 must precede step 2 — CI's download 404s on a model that is not on HuggingFace yet.

**The revision pin.** Every model CI, the release build and the DuckDB extension download comes from the one commit `.github/model-revision` names, never the model repository's `main`. A commit id cannot move, so a re-upload on HuggingFace changes neither a pull request's result nor what an installed extension loads until a commit in this repository moves the pin. `.github/scripts/download-model.sh` refuses a branch name there, `crates/finetype-duckdb/build.rs` compiles both the commit from `.github/model-revision` and the model directory name from `models/default` into the extension (so the extension downloads the same model and dual encoders as the CLI), and the Makefile exports the commit to `make test_release` as `FINETYPE_MODEL_REVISION`. Setting `FINETYPE_MODEL_REVISION` overrides the compiled-in pin, and `FINETYPE_MODEL_DIR` bypasses HuggingFace altogether. Any change on HuggingFace that CI or the extension should see, a new snapshot or encoder file included, moves the pin.

**Quality gates before any of this.** A candidate clears the promotion-order scoreboard *before* the flip (CLAUDE.md "Promotion order"): gold-anchor → drift proxy → gold + rare-type scoreboard → **representative accuracy (advisory)** → **external-data band (advisory)** → **paired-disagreement gate (advisory, model retrains only)** → corpus-honest gate (**blocking**). The representative band (`eval/repr/representative_corpus.tsv`, scored `score_gold_anchor.py … --reframe`) is reported alongside gold and flags an advisory drop on the candidate-vs-v19 delta; it never blocks on its own. The external-data band (`scripts/external_band.py` over `eval/datasets/gold_external/`, held labels live-derived from `gold_corpus.tsv`) profiles whole real external tables the model never trained on and reports the same candidate-vs-baseline delta; also advisory, also never blocking. For a retrained model, the paired-disagreement gate (`scripts/paired_disagreement_gate.py`, see `docs/PAIRED_DISAGREEMENT_GATE.md`) has a blind panel judge a stratified sample of the columns where the candidate and the shipped model disagree and reports the candidate's win rate with a 95% interval; it is advisory, and the swap waits on the author's own pass over its spot-check sheet. Only gold + the corpus-honest relocation gate block. See specs `2026-06-18-representative-accuracy-gate` and `output/external-band/2026-07-11-first-reading.md`.

The pin check (`.github/scripts/check-ci-model-drift.sh`) fails the `Model pins agree` job when any of the five places that name the default model disagrees with `models/default`: `FINETYPE_CI_MODEL` in `ci.yml` and in `release.yml`, `DEFAULT_MODEL` in `crates/finetype-cli/build.rs`, and the `models/<name>/` line in `.gitignore`. A promotion edits all five in one pull request. Run it with `--self-test` to exercise it over scratch trees.

### Step 0: pack the encoders in half precision before uploading

A Model2Vec encoder's `model.safetensors` is a **lookup table**, not a trained graph.
`Model2VecResources::from_bytes` up-casts it to F32 before a single token is embedded, so
whether it was stored F16 or F32 is invisible to inference — and F32 costs twice the
download, twice the `include_bytes!` payload in the release binary, and twice the resident
bytes while the file is being parsed. The `models/model2vec` header encoder has always
shipped F16; the dual-encoder value branch did not, which is the whole of the difference.

Convert before uploading to HuggingFace, once per encoder directory:

```sh
scripts/encoder_dtype.py inspect models/<model>/value_model2vec/model.safetensors
scripts/encoder_dtype.py to-f16 models/<model>/value_model2vec/model.safetensors
```

The tool refuses (exit 1, nothing written) rather than storing a value F16 cannot hold as
`inf`, reports any element that rounds to zero, and is a no-op on a file that is already
F16 — so running it twice, or on a directory you are not sure about, is safe. Rounding is
IEEE round-half-to-even out of CPython's `struct`, which is why the same input produces
the same bytes on a laptop and on a CI runner: these bytes get compiled into a binary, and
a per-platform difference there is a byte-drift failure waiting to happen.

What it is worth, measured on `m2v8m-s43` (macOS arm64): the artifact goes 30,236,760 →
15,118,424 bytes and the release binary 67,388,816 → **52,148,240**, −22.6 %. The binary
sheds 122,240 bytes more than the artifact does, and that is expected rather than a
mystery: 4,096 of it is the 16 KB-aligned `__TEXT` segment crossing one further page
boundary, and 118,144 is `__LINKEDIT` carrying 3,692 fewer sha256 code-signature page
hashes at 32 bytes each. Full workings in `evidence/half-precision-value-encoder.md`.

Then re-check the promotion scoreboard **on the converted artifact**. Half precision is a
packaging change, not a free one: it perturbs the encoder's rows in the last few
thousandths, and an argmax over 244 classes is entitled to move. The gold re-score through
the real `profile` path (`scripts/score_gold_anchor.py predict … --binary
./target/release/finetype`, with `FINETYPE_MODEL` pointed at each variant) is what
establishes the **labels** did not.

Know what that scorer can see, because it is less than it looks. `predict` writes one row
per column — `file_content_sha256`, `column_name`, `predicted_label`, and a `confidence`
field it declares in the header and then writes as the empty string for every row, because
`_profile_column` returns `x-finetype-label` and nothing else. Two identical prediction
files therefore establish **label**-invariance and nothing more: confidence, quality band,
runner-up, disambiguation and detected locale can all move without shifting that file's
sha256. Under half precision the confidences *do* move — **170 of 843** resolvable gold
columns, maximum |Δ| **0.0007**, with **0** label and **0** quality-band changes, on fixture
`gold-2026-07-14`. That is the arithmetic consequence of the storage change and not a
regression, but a release note that calls the output unchanged on the strength of that file
is overstating what was measured.

For a whole-record claim, diff the whole record. `scripts/encoder_dtype_record_diff.py`
does exactly that — it drives `finetype profile -o csv` once per gold column and compares
every emitted field — and `evidence/half-precision-value-encoder.md` is the record it
produced, with the committed diff JSONs beside it. Use
`scripts/compare_composed_records.py` for the fields Sharpen can move.

Three traps that measurement found, each of which will bite the next person:

- **Always run a same-binary repeat first when measuring a whole-record diff.** Earlier builds before locale tie-handling was fixed moved `detected_locale` from run to run on tied locale patterns (eight consecutive profiles of one fixed column returned six distinct locales); `detect_locale_from_validation` now omits locale on ties so `detected_locale` is run-to-run stable, but running a same-binary repeat first still verifies the noise floor before attributing any field flip to a dtype change.
- **The fast corpus-honest gate cannot see an encoder change at all.**
  `scripts/corpus_honest_gate_fast.sh` builds its raw-Sense cache once, from the candidate
  binary, then resharpens that one cache with both binaries — and `resharpen` composes from
  cached sense labels without the value encode. Both arms therefore carry the *same*
  encoder output whatever the artifact says, so the gate returns green by construction. Do
  not quote it here.
- **`resharpen` reads the taxonomy from `labels/` in the working directory**, not from the
  binary. Run from a checkout with older YAML, the same binary labels columns differently:
  a run from a checkout that predated the alpha-3 country-code leaf lost all 24 of its
  recoveries on the 33k sample, and a rerun from an up-to-date checkout regained them,
  which looked like nondeterminism. Each run now prints the taxonomy it loaded and warns
  when it is not the one the binary was built with; pin it with `--taxonomy <dir>` when the
  output lives in another checkout.

Use the `profile` path, not the offline one, and know why. The offline scorer,
`predict_multibranch`, takes its branch features **precomputed** from an FTMB, so whether
it opens the value encoder at all depends on the model config. For a config with **no**
`value_attention` block — which is every model currently shipped, including `m2v8m-s43`,
whose value encoder is wired through `value_embed_model` and resolved by the *inference*
loader instead — it never reads the encoder, and a "no difference" from that path would
measure nothing. For a config that **does** carry `value_attention`, it loads the
directory given by `--value-encoder` to build the attention pool and hard-errors if that
flag is missing, so there it does see the change. Either way `profile` is the path a user
runs, so that is the one the re-score has to go through.

See also: `DEVELOPMENT.md` for the three model-name env vars (`FINETYPE_CI_MODEL`, `FINETYPE_MODEL`, `FINETYPE_MODEL_DIR`).
