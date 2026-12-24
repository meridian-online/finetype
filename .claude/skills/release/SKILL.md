---
description: >-
  Release FineType — `model <dir>` publishes trained weights to HuggingFace and swaps the default symlink; `binary` bumps the workspace version, tags, and triggers the GitHub release workflow that produces cross-platform binaries + Homebrew tap update; no-arg form does both. Network + git push, so run pre-flight checks first and stop on any failure.
when_to_use: User says "release", "ship", "cut a release", "publish the model", "tag a version", or names a model dir and asks to upload it. Treat as a deliberate, reviewed action — never auto-fire mid-task.
argument-hint: "[model <model-dir> | binary]"
arguments: mode target
allowed-tools: Bash, Read, Edit
---

# /release

Two release types: **model** (publish trained weights to HuggingFace) and **binary** (cut a GitHub release with cross-platform binaries + Homebrew update). A binary release also **surfaces the separate DuckDB community-channel refresh** — that channel is not part of `release.yml`, so the skill prompts for it rather than letting it drift silently.

## Versioning Policy

**Prefer patch releases** (0.6.x) over minor bumps. Reserve minor (0.x.0) for breaking changes to the CLI interface, DuckDB extension API, or taxonomy structure.

## Usage

```
/release model <model_dir>    # Publish model to HuggingFace
/release binary               # Cut a GitHub release (bump version, tag, push)
/release                      # Both: publish model + cut binary release
```

### Model Release

Where `<model_dir>` is a path under `models/` (e.g. `models/sherlock-v11`).

## Instructions

### 1. Pre-flight Checks

Run these checks and **stop on any failure**:

1. **Model artifacts exist** — verify `<model_dir>` contains:
   - `model.safetensors` (required — the weights)
   - `config.json` (required — architecture config; for dual-encoder models it must
     carry `value_embed_model` and `type_index_keys`)
   - `label_map.json` (required — class index mapping)
   - `value_model2vec/` (required for dual-encoder models — the co-located value
     encoder; profile-time loading fails without it, an empty snapshot masquerades as
     a model failure)
   - `validation_snapshot.json` (required for a model trained against the frozen
     validation snapshot — the loader reads it beside `model.safetensors`; a model
     published without it validates against whatever rules the reader compiled in)
   - `results.json` (optional — training metrics)

2. **Tests pass** — `cargo test -p finetype-model` must pass with zero failures.

3. **Zero warnings** — `cargo build --workspace 2>&1 | grep "^warning\[" | head -1` must be empty (build.rs info lines are fine).

4. **Config sanity** — read `config.json` and print key fields: `n_classes`, `activation`, `head_type`. Confirm `n_classes` matches the live taxonomy count from `./target/release/finetype taxonomy | grep -cE "^[a-z]"` — never a hardcoded number (a stale `239` here once outlived three taxonomy expansions). Recovery-only leaves are model-invisible by design, so an intentional gap must be stated in the release notes, not silently accepted.

5. **Current default** — read `models/default` symlink and show what's being replaced.

Present the pre-flight summary and wait for confirmation before proceeding.

### 2. Upload to HuggingFace

Upload the required files to `meridian-online/finetype-model`:

```python
from huggingface_hub import HfApi
api = HfApi()

files = ["model.safetensors", "config.json", "label_map.json"]
# Dual-encoder models additionally ship the co-located value encoder:
from pathlib import Path
ve = Path(model_dir) / "value_model2vec"
if ve.is_dir():
    files += [f"value_model2vec/{p.name}" for p in ve.iterdir() if p.is_file()]

for file in files:
    api.upload_file(
        path_or_fileobj=f"{model_dir}/{file}",
        path_in_repo=f"{model_name}/{file}",
        repo_id="meridian-online/finetype-model",
        repo_type="model",
        commit_message=f"Add {model_name}/{file}"
    )

# The model's frozen validation rules go beside its weights.
snapshot = Path(model_dir) / "validation_snapshot.json"
if snapshot.is_file():
    api.upload_file(
        path_or_fileobj=str(snapshot),
        path_in_repo=f"{model_name}/validation_snapshot.json",
        repo_id="meridian-online/finetype-model",
        repo_type="model",
        commit_message=f"Add {model_name}/validation_snapshot.json"
    )
```

Where `model_name` is the directory basename (e.g. `sherlock-v11`).

After upload, verify the files are accessible (include one value_model2vec file for
dual-encoder models — `download-model.sh` fetches them and a partial upload 404s at
install time, not at release time):
```bash
curl -sfI "https://huggingface.co/meridian-online/finetype-model/resolve/main/{model_name}/model.safetensors"
curl -sfI "https://huggingface.co/meridian-online/finetype-model/resolve/main/{model_name}/value_model2vec/model.safetensors"  # dual-encoder only
curl -sfI "https://huggingface.co/meridian-online/finetype-model/resolve/main/{model_name}/validation_snapshot.json"   # download-model.sh reads this one
```
A reader that cannot fetch the snapshot does not fail; it falls back to its compiled-in rules, so a missing
upload only shows up as a model that disagrees with its training.

#### 2b. Serve the model to the DuckDB extension (only when the extension should switch to it)

The DuckDB extension reads the repo **root**: `model.safetensors`, `config.json`, `label_map.json`,
`model2vec/` and `validation_snapshot.json`. It does not fetch `value_model2vec/`
(`resolve_model_dir` in `crates/finetype-duckdb/src/lib.rs`), so a **dual-encoder model** (one whose
`config.json` sets `value_embed_model`, as the current default does) cannot be served at the root until
the extension fetches that directory; serve a single-encoder model, or change the extension first.

Publish the root set as one set, from the same model, in one commit: a root snapshot paired with another
model's weights validates that model against the wrong rules without any warning, and separate uploads
leave a window where the root is mixed. Stage the files and commit them together:
```python
import os
from huggingface_hub import HfApi, CommitOperationAdd, CommitOperationDelete
api = HfApi()
files = ["model.safetensors", "config.json", "label_map.json", "validation_snapshot.json"]
ops = [CommitOperationAdd(path_in_repo=name, path_or_fileobj=f"{model_dir}/{name}")
       for name in files if os.path.exists(f"{model_dir}/{name}")]
# The header encoder is shared across models, at models/model2vec.
header_dir = "models/model2vec"
if not os.path.isdir(header_dir):
    raise SystemExit(f"header encoder not found at {header_dir}; the root set needs model2vec/")
ops += [CommitOperationAdd(path_in_repo=f"model2vec/{f}", path_or_fileobj=f"{header_dir}/{f}")
        for f in os.listdir(header_dir)]
# A model with no snapshot must not leave an old root snapshot in place, but there
# is only something to delete when the root has one:
if (not os.path.exists(f"{model_dir}/validation_snapshot.json")
        and api.file_exists("meridian-online/finetype-model", "validation_snapshot.json", repo_type="model")):
    ops.append(CommitOperationDelete(path_in_repo="validation_snapshot.json"))
api.create_commit(repo_id="meridian-online/finetype-model", repo_type="model", operations=ops,
                  commit_message=f"Serve {model_name} at the root")
```
(`upload_folder` from a directory holding just those files also commits once.)

`models/hf-root/validation_snapshot.json` is the exception: it freezes the rules the extension served
at 0.6.63, before validation snapshots existed, so publishing it changes no extension output. For any other model trained before
snapshots existed, which has none, write its snapshot from the labels of **that
model's training commit**, never from the current `labels/`, whose rules the model was not trained under:
```bash
git worktree add ../finetype-train-labels <training-commit>
cargo run -q -p finetype-build-tools --bin write_validation_snapshot -- <model_dir> --labels ../finetype-train-labels/labels
git worktree remove ../finetype-train-labels
```
Then check the root copy:
```bash
curl -sfI "https://huggingface.co/meridian-online/finetype-model/resolve/main/validation_snapshot.json"
```
Release the extension afterwards; it logs a warning when it finds no snapshot.

### 3. Update All Five Model Pins & Revision Pin

Point `models/default` at the new model and update the four companion pins to `{model_name}`:

```bash
ln -sfn {model_name} models/default
```

- `FINETYPE_CI_MODEL` in `.github/workflows/ci.yml` and `.github/workflows/release.yml` (workflow-level `env:` blocks)
- `DEFAULT_MODEL` in `crates/finetype-cli/build.rs`
- The `models/{model_name}/` line in `.gitignore`

Then move the revision pin. CI, the release build and the extension's SQL tests download only
from the HuggingFace commit `.github/model-revision` names, never `main`, so until it moves they
cannot see the upload. Set it to the model repository's current head, which holds the upload:

```bash
REV=$(curl -sf https://huggingface.co/api/models/meridian-online/finetype-model | python3 -c 'import json,sys; print(json.load(sys.stdin)["sha"])')
printf '%s' "$REV" | grep -Eq '^[0-9a-f]{40}$' || { echo "could not read the model repository's head; pin left unchanged"; exit 1; }
sed -i.bak "s/^[0-9a-f]\{40\}$/$REV/" .github/model-revision && rm .github/model-revision.bak
curl -sfI "https://huggingface.co/meridian-online/finetype-model/resolve/$REV/{model_name}/model.safetensors" >/dev/null && echo "pinned $REV"
```

All five model pins and `.github/model-revision` move in the same pull request.

### 4. Update Card & CLAUDE.md

If eval results exist (check `<model_dir>/eval/` or `eval/eval_output/profile_results.json`):

1. **CLAUDE.md** — update the **Shipped default Sense-stage model** line under Project state and the gold corpus score under Current sprint and Eval baseline
2. **Eval baseline** — record the new baseline wherever eval goals are tracked.

If no eval results exist, note this and skip — the eval must run before CLAUDE.md can be updated.

### 5. Commit & Push

Verify all five pins agree before staging and committing:
```bash
.github/scripts/check-ci-model-drift.sh
git add models/default .github/workflows/ci.yml .github/workflows/release.yml crates/finetype-cli/build.rs .gitignore .github/model-revision CLAUDE.md
git commit -m "Publish {model_name} to HuggingFace, update default model"
git push
```

### 6. Verify CI Download

The CI download script (`.github/scripts/download-model.sh`) reads `models/default` to determine which model to fetch, and fetches it from the commit `.github/model-revision` pins. After pushing, CI downloads the new model on its next run.

Optionally, dry-run the download script locally:
```bash
.github/scripts/download-model.sh
```

### 7. Summary

Report:
```
Released {model_name} to HuggingFace.

  HF repo:  meridian-online/finetype-model
  Files:    {model_name}/model.safetensors, config.json, label_map.json, validation_snapshot.json
  Root:     served to the DuckDB extension? (2b: model files + validation_snapshot.json as one set, or not changed)
  Default:  models/default → {model_name}
  Eval:     {score}/{total} ({pct}% label)

  DuckDB extension and CI will download automatically.
```

### Binary Release

Cut a GitHub release with cross-platform binaries.

#### 1. Pre-flight Checks

Run these and **stop on any failure** — a binary release that fails build ships nothing (publish jobs skip when builds fail), so every gap here is caught the hard way in CI.

1. **CI is green** — all jobs on the current main branch must pass.
2. **No uncommitted changes** — `git status` must be clean.
3. **Tests pass locally** — `cargo test -p finetype-model` must pass.
4. **Zero warnings** — `cargo build --workspace 2>&1 | grep "^warning\[" | head -1` must be empty.
5. **All five model pins agree:** `embed-models` (default feature) bakes the `models/default` target into the binary via `crates/finetype-cli/build.rs`, CI downloads the model named by `FINETYPE_CI_MODEL`, and a `cargo install` build (where no symlink ships) embeds `DEFAULT_MODEL`. If `models/default` cannot be resolved, `build.rs` panics with `Cannot resolve models/default at "<path>"`; if it points at a model CI did not download (or a directory missing `label_map.json` / `config.json`), every platform build fails with `models/default ("<path>") is not a multi-branch model (missing label_map.json / config.json)`. Run the drift check to assert all five pins (`models/default`, `FINETYPE_CI_MODEL` in `.github/workflows/ci.yml` and `.github/workflows/release.yml`, `DEFAULT_MODEL` in `crates/finetype-cli/build.rs`, and the `models/<name>/` line in `.gitignore`) agree:

   ```bash
   .github/scripts/check-ci-model-drift.sh
   # Exits non-zero and names every pin that disagrees with models/default.
   # Fix any drift before tagging so all five pins name the same model.
   ```

6. **Default model is published at the pinned commit** — bumping `FINETYPE_CI_MODEL` is useless if the weights aren't at the HuggingFace commit `.github/model-revision` pins; release.yml downloads from that commit only, so it 404s or embeds older weights. Confirm the `models/default` target is fetchable there before tagging:

   ```bash
   DEFAULT=$(readlink models/default)
   REV=$(grep -E '^[0-9a-f]{40}$' .github/model-revision)
   curl -sfI "https://huggingface.co/meridian-online/finetype-model/resolve/$REV/$DEFAULT/model.safetensors" >/dev/null \
     && echo "$DEFAULT published at $REV" || echo "MISSING at $REV — run /release model first, or move the pin"
   # Dual-encoder defaults: the value encoder must be fetchable too, or
   # download-model.sh installs a model that cannot load at profile time.
   [ -d "models/$DEFAULT/value_model2vec" ] && \
     { curl -sfI "https://huggingface.co/meridian-online/finetype-model/resolve/$REV/$DEFAULT/value_model2vec/model.safetensors" >/dev/null \
       && echo "$DEFAULT value encoder published" || echo "VALUE ENCODER MISSING — rerun /release model"; }
   ```

   If it 404s, the model has not been released — run the **Model Release** flow first.

7. **Windows bundled-DuckDB risk (only if the duckdb pin changed)** — `finetype-cli` pulls `libduckdb-sys` transitively (finetype-cli → finetype-train → duckdb), so a workspace `duckdb` pin bump recompiles bundled DuckDB C++ on every platform, including Windows MSVC. New DuckDB releases have broken MSVC builds (e.g. 1.5.3 fmt `checked_array_iterator` C2061). If `git diff v{prev}..HEAD -- Cargo.toml` touches the `duckdb`/`libduckdb-sys` pins, confirm a Windows build has gone green on a PR before tagging — the local toolchain can't reproduce the MSVC failure.

#### 2. Bump Version

Bump the **patch** version in the workspace `Cargo.toml` (e.g. `0.6.12` → `0.6.13`). All crates use `version.workspace = true` so this is the only file to change.

```bash
# Update version in Cargo.toml
# Then verify it compiles:
cargo check --workspace
```

#### 3. Update CHANGELOG.md

Move the `[Unreleased]` section contents into a new version heading. Follow [Keep a Changelog](https://keepachangelog.com/) format:

```markdown
## [0.6.X] - YYYY-MM-DD

### Changed
- ...

### Added
- ...

### Fixed
- ...
```

Categories: `Changed`, `Added`, `Fixed`, `Removed`, `Discovery` (for research findings).

Compile the changelog from:
1. `git log v{prev}..HEAD --oneline` — all commits since last release
2. The descriptions of the pull requests merged since the last release

Focus on user-visible changes: model accuracy, new commands/flags, bug fixes, performance. Skip internal refactors unless architecturally significant.

If prior releases have placeholder entries (`_Changelog not maintained_`), leave them — don't backfill.

#### 4. Update CLAUDE.md

Update the `**Version:**` line in CLAUDE.md to match the new version.

#### 5. Commit, Tag, Push

```bash
git add Cargo.toml CLAUDE.md CHANGELOG.md
git commit -m "Release v0.6.X"
git tag v0.6.X
git push && git push --tags
```

A `vX.Y.Z` tag triggers `.github/workflows/release.yml`; no other tag shape does. Its first job, `tag-guard`, refuses the tag before anything is built if its number is not `Cargo.toml`'s version or `CHANGELOG.md` has no non-empty `## [X.Y.Z]` heading (see `docs/RELEASE.md`, "What a release tag must be"). Then it:
- Builds cross-platform binaries (Linux x86/arm, macOS x86/arm, Windows)
- Creates a GitHub release whose body is the tag's `CHANGELOG.md` section
- Updates the Homebrew tap formula (`meridian-online/homebrew-tap`)
- Dispatches install script update to `install.meridian.online`

#### 6. Verify

1. Check the [release page](https://github.com/meridian-online/finetype/releases) for the new version
2. Verify all 5 platform builds completed
3. Test: `brew upgrade finetype` (after Homebrew tap updates)

### DuckDB community extension (separate channel — surface this every binary release)

`release.yml` does **not** touch the DuckDB community channel — the extension is a distinct
artifact, published by a manual PR to `duckdb/community-extensions`, which DuckDB's own CI
then rebuilds (including for each new DuckDB release, at the pinned `ref`). Because it sits
outside this automation it drifts silently, so **after every binary release, surface it and
ask the user** — don't skip quietly:

> The DuckDB community extension is on a separate channel, currently **{community_version}**
> (this release is **{new_version}**). Refresh it now? [y/N]

**Before any extension release, check the root snapshot.** Whenever the root `config.json` has
`type_index_keys`, the root must also hold `validation_snapshot.json`, or the extension feeds that model
the current rules rather than the ones it was trained under:
```bash
root=https://huggingface.co/meridian-online/finetype-model/resolve/main
cfg=$(curl -sfL "$root/config.json") || { echo "cannot fetch the root config.json; stop"; return 1 2>/dev/null || false; }
if grep -q type_index_keys <<<"$cfg"; then
  curl -sfIL "$root/validation_snapshot.json" >/dev/null \
    && echo "OK: root snapshot present" \
    || echo "root snapshot missing: upload models/hf-root/validation_snapshot.json before releasing the extension"
else
  echo "OK: root model has no type_index_keys"
fi
```
For the root model served today, `models/hf-root/validation_snapshot.json` is the file to upload. It freezes
the rules the extension served at 0.6.63, before validation snapshots existed, so publishing it changes no extension output;
that deliberately differs from the training-commit recipe in step 2b for other pre-snapshot models. If the
root model has changed, rebuild its snapshot as step 2b describes.

Read `{community_version}` from the descriptor (or the last merged upstream PR):

```bash
grep -m1 '^  version:' ../community-extensions/extensions/finetype/description.yml
gh pr list -R duckdb/community-extensions --search finetype --state merged -L 1
```

**Resubmit only when it earns an external PR — batch, don't PR per patch:**
- extension users should get materially newer finetype (new/renamed types or `finetype_` functions), or
- DuckDB shipped a release the extension has since moved to ("Moving to a new DuckDB release" in `docs/RELEASE.md`; `weekly-duckdb-compat.yml` opens the issue), which needs a new `ref`.

If **yes** — in the `community-extensions` repo (a fork of `duckdb/community-extensions`):
1. Edit `extensions/finetype/description.yml`: bump `version` → `{new_version}`, repoint
   `repo.ref` to the release commit/tag, and refresh the type count + function docs if they changed.
   `extended_description` and `hello_world` call the `finetype_` names: the `ft_` names remain
   registered as deprecated aliases, while `finetype_` is the preferred documented surface.
2. If the duckdb pin moved, confirm the `ref` builds on DuckDB's CI first (Windows MSVC is the
   usual break — see Binary pre-flight #7).
3. PR upstream to `duckdb/community-extensions` (branch `finetype-v{new_version}`); their CI
   rebuilds + redistributes on merge. This is an external, reviewed, outward-facing PR.

If **no** — note it and move on: CLI / Homebrew / install users are already current; extension
users stay on {community_version} until a deliberate resubmission.

### meridian.online docs (separate surface — surface this every binary release)

`release.yml` does **not** touch `meridian-online/web`. The finetype docs there carry two
kinds of claim that go stale on a release and that nothing in this repo can see:

1. **The type registry.** `web/src/data/taxonomy.json` is generated by
   `web/scripts/build-taxonomy.py` from `finetype taxonomy` output, and every type page is
   rendered from it. The "N types" sentences are typed by hand, and a check there
   (`scripts/check-taxonomy-count.mjs`) fails when one disagrees with the registry. The script resolves `finetype` on
   `PATH`, so it stamps whatever binary happened to be installed.
2. **The accuracy figure.** `content/docs/finetype/index.mdx` publishes the gold corpus
   score. It does **not** move with a release unless the eval behind it is re-run, and it is
   the number a prospective user reads.

**Ask after every binary release, the same way the community extension is surfaced:**

> meridian.online's type registry was generated from finetype **{web_stamp}** (this release is
> **{new_version}**). Refresh it now? [y/N]

Read `{web_stamp}` from the snapshot's own generator block:

```bash
jq -r '.generator.finetype_version // "unstamped"' ../web/src/data/taxonomy.json
```

**`unstamped` means the snapshot predates the stamp and its provenance is unknown — treat it
as stale.**

**Refresh only when this release changed what the registry publishes** — a taxonomy leaf added
or renamed, a `validation`/`transform`/`samples` edit, a description change. A release that
touches only Rust, CI or docs leaves `labels/` alone and the snapshot is still true. Check with:

```bash
git diff --stat <previous-tag>..HEAD -- labels/
```

If **yes** — in `web`:

1. **Upgrade the local binary first, and verify it.** `brew upgrade finetype && finetype
   --version` must print `{new_version}`. This is the step that actually goes wrong: the
   formula updates at release time but the installed binary does not, so a regeneration run
   straight after a release stamps the **old** version while looking like it worked.
2. `finetype taxonomy --full --output json > /tmp/ft_full.json`
3. `finetype taxonomy '*' -o json-schema > /tmp/ft_schemas.json`
4. `python3 scripts/build-taxonomy.py /tmp/ft_full.json /tmp/ft_schemas.json`
5. `node scripts/check-taxonomy-count.mjs` — fails when a count in `content/` disagrees with the
   regenerated registry, and names the file and line. This is the gate that turns a stale
   snapshot into a red build rather than a wrong sentence on a live page.
6. Open a PR. **Do not push to `web`'s `main`** — it auto-deploys meridian.online, and that is
   a HOLD.

**The accuracy figures are not covered by any of the above, and this is deliberate.** No
instrument re-derives them, so nothing here can tell you whether they are still true. If this
release changed model behaviour — a `models/` change, or a Sharpen rule that moves labels —
say so explicitly rather than leaving the percentages to stand by default:

> This release changed typing behaviour. The accuracy figures on meridian.online trace to a
> named earlier release and nothing re-measures them. Flag for re-measurement? [y/N]

If **no** to either — note it and move on. CLI, Homebrew and install users are current; the
docs stay as they are until a deliberate refresh.

### crates.io (library crates — published by the release workflow)

Pushing a `vX.Y.Z` tag publishes the four library crates (`finetype-core`, `finetype-model`,
`finetype-train`, `finetype-cli`) to crates.io along with the binaries. The
`publish-crates` job in `.github/workflows/release.yml` needs only the `release` job (which waits on `tag-guard`, so a refused tag publishes no crate) and runs
`.github/scripts/publish-crates.sh`; there is no separate publish step to run afterwards. A
release tag publishes them whether or not the release changed library-visible behaviour. A
taxonomy/validator change is **embedded into `finetype-core`** at build time, so the tag's
publish is how it reaches crate consumers (a `labels/*.yaml` change like the 0.6.41 checksum
guards is one).

The script is safe to re-run. It skips a crate whose tag version is already on crates.io, so
re-pushing a tag, or re-running after one crate failed, publishes only what is missing. With
no `CARGO_REGISTRY_TOKEN` secret it warns and does nothing, leaving the job green and the
crates unpublished. crates.io permits yanking a version, not deleting it, so a published
version stays public: settle what the library crates carry before you push the tag.

**Publish order — dependency order; each must be on crates.io before the crate that depends
on it:**

```
core → model → train → cli
```

`finetype-cli` depends on `finetype-train`, so it publishes first even though its README
marks it internal/no-stability. `finetype-mcp` is no longer built or published; its versions
already on crates.io stay there. The script walks the crates in that
order, and `cargo publish` blocks until each crate is in the index before the next one
resolves its internal dependencies. It publishes with `--no-verify`, so the workflow does not
compile the packaged crates.

**Gotcha — `include_str!` of a `labels/` file breaks packaging.**
`include_str!("../../../labels/…")` escapes the package root, so `cargo package`/`publish`
fails. Any `labels/` file a crate embeds MUST be reached through an in-crate `data/` symlink
(e.g. `crates/finetype-core/data/… → ../../../labels/…`); cargo dereferences it at packaging
while `labels/` stays canonical. Adding a **new** `include_str!` of a `labels/` file without
the matching `data/` symlink produces a crate that cannot compile, and the tag's publish does
not catch it: `--no-verify` skips the build that would fail, so it publishes the broken
version, which crates.io does not let anyone delete (this silently broke packaging once
already — see memory `company-reference-audit-2026-07`). Verify with `cargo package -p
finetype-core` before you push the tag; the workflow's `--no-verify` publish does not.

### Rollback

**Model rollback:**
1. Revert all five model pins (`models/default`, `FINETYPE_CI_MODEL` in `.github/workflows/ci.yml` and `.github/workflows/release.yml`, `DEFAULT_MODEL` in `crates/finetype-cli/build.rs`, and `.gitignore`) to the previous model and verify with `.github/scripts/check-ci-model-drift.sh`
2. Commit and push — CI and DuckDB extension will revert on next download
3. HuggingFace files can stay (old versions are still available by path)

**Binary rollback:**
1. Delete the GitHub release and tag if builds failed
2. If already published: cut a new patch release with the fix
3. Homebrew users get the fix on next `brew upgrade`
