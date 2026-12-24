---
description: Package a trained FineType model for distribution — produces `finetype-<model-name>.tar.gz` plus SHA256 ready for HuggingFace upload and Homebrew tap update.
when_to_use: User says "package the model", "build a distributable", "prep for release", or names a model dir and asks how to ship it. Typically follows a passing `/eval` and precedes `/release`.
argument-hint: "<model-dir>"
arguments: model_dir
allowed-tools: Bash, Read
---

# Package a FineType Model

Run from the finetype repo root (`~/github/meridian-online/finetype/`).

> **The script does not accept a current model yet.** `scripts/package.sh` requires `config.yaml` and `labels.json`, and a multi-branch model has `config.json` and `label_map.json`. To publish a multi-branch model, follow "Promotion flow" in `docs/RELEASE.md`, which uploads the model directory itself.

## Quick Start

```bash
./scripts/package.sh models/char-cnn-v13
./scripts/package.sh models/char-cnn-v13 --output dist/
```

## What It Does

1. Validates the model directory has required files
2. Creates `finetype-<model-name>.tar.gz` containing:
   - `model.safetensors` — trained weights
   - `config.yaml` — model configuration
   - `labels.json` — label index
   - `manifest.json` — training provenance (if present)
3. Prints file size and SHA256 checksum

## After Packaging

### Upload to HuggingFace

```bash
# Upload the model directory (what CI expects)
huggingface-cli upload meridian-online/finetype-model models/<name>/ <name>/
```

### Update Homebrew Tap

The SHA256 from the package output is needed when updating the Homebrew formula. The release CI workflow handles this automatically for tagged releases.

### Update models/default Symlink

```bash
ln -sfn <name> models/default
```

The model pins and `.github/model-revision` move in the same pull request (`docs/RELEASE.md`).

## Typical Full Workflow

```bash
# Train three seeds. The config's valid_dim must equal the taxonomy's label count.
./scripts/research_potion.sh --config models/<config>.json --tag <tag>
./scripts/eval.sh --model models/<name>      # Breadth check
# Clear the promotion gates in docs/RELEASE.md, then follow its promotion flow
```
