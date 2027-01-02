# Entity Classifier: Integration Specification

> **Not in the shipped pipeline.** The multi-branch model is the only active inference path, and neither the CLI nor the DuckDB extension loads this classifier (nothing calls `set_entity_classifier`). The code remains in `crates/finetype-model/src/entity.rs` and is trained by `crates/finetype-train/src/bin/train_entity.rs`. This reference records how it worked when attached to the earlier CharCNN path.

The entity classifier is a post-vote column-level model that distinguishes person names from other named entities (places, organisations, and creative works). In the older CharCNN pipeline it operated as a binary demotion gate: when CharCNN voted `identity.person.full_name` and the entity classifier predicted a non-person class above threshold, the column was demoted to `representation.text.entity_name`.

## Architecture

**Deep Sets MLP** (Zaheer et al. 2017):

```text
Column values (N strings)
    ↓
Model2Vec encode each value (frozen, potion-base-4M, 128-dim)
    ↓
Aggregate: mean embedding (128) + std embedding (128) + statistical features (44) = 300-dim
    ↓
MLP: BatchNorm -> 256 -> ReLU/Drop -> 256 -> ReLU/Drop -> 128 -> ReLU/Drop -> 4
    ↓
Softmax -> probabilities per class (person, place, organization, creative_work)
    ↓
Binary decision: if max(non-person probs) > threshold -> demote to entity_name
```

## Model Artefacts

```text
models/entity-classifier/
  model.safetensors    # MLP weights (694 KB)
  config.json          # Architecture, feature spec, threshold, evaluation results
  label_index.json     # Class names: ["person", "place", "organization", "creative_work"]
```

## Feature Specification

The model takes a 300-dimensional feature vector per column:

| Range | Dimensions | Description |
|---|---|---|
| 0 to 127 | 128 | Mean of Model2Vec value embeddings |
| 128 to 255 | 128 | Standard deviation of Model2Vec value embeddings |
| 256 to 299 | 44 | Statistical features (listed below) |

### Statistical features (44)

See `config.json:stat_feature_names` for the ordered list and `compute_stat_features` in `crates/finetype-model/src/entity.rs` for the implementation:

- **Length distribution (5):** `mean_len`, `std_len`, `median_len`, `p25_len`, `p75_len`
- **Word count distribution (5):** `mean_words`, `std_words`, `single_word_ratio`, `two_word_ratio`, `three_plus_ratio`
- **Character class ratios (5):** `mean_alpha_ratio`, `mean_digit_ratio`, `mean_space_ratio`, `mean_punct_ratio`, `has_digits_ratio`
- **Structural patterns (8):** `title_case_ratio`, `all_caps_ratio`, `has_comma_ratio`, `has_parens_ratio`, `has_ampersand_ratio`, `has_apostrophe_ratio`, `has_hyphen_ratio`, `has_dot_ratio`
- **Domain patterns (6):** `org_suffix_ratio`, `person_title_ratio`, `place_indicator_ratio`, `creative_indicator_ratio`, `the_prefix_ratio`, `numeric_prefix_ratio` (patterns defined in `entity.rs`)
- **Value diversity (5):** `uniqueness`, `token_diversity`, `avg_word_len`, `cap_words_mean`, `cap_word_ratio`
- **Distributional shape (7):** `word_density`, `short_value_ratio`, `long_value_ratio`, `cv_length`, `preposition_ratio`, `contains_number_ratio`, `has_quotes_ratio`
- **Column metadata (3):** `column_size`, `max_value_len`, `max_word_count`

## Integration Point

In `crates/finetype-model/src/column/mod.rs`, the entity classifier runs inside `classify_column()` after vote aggregation and disambiguation rules, and before header-hint application.

### Trigger condition

The classifier fires when both conditions hold:

1. The majority vote label is `identity.person.full_name`.
2. An entity classifier model has been attached via `set_entity_classifier`.

### Demotion logic

```rust
// Pseudocode for integration
if majority_label == "identity.person.full_name" {
    if let Some(entity_model) = &self.entity_classifier {
        let features = compute_entity_features(values, &self.model2vec);
        let probs = entity_model.forward(features);  // [person, place, organization, creative_work]
        let max_nonperson_prob = probs[1..].iter().max();
        if max_nonperson_prob > DEMOTION_THRESHOLD {
            result.label = "representation.text.entity_name".to_string();
            result.disambiguation_rule = Some("entity_demotion:nonperson".to_string());
        }
    }
}
```

### Threshold

Default: **0.6** (configurable via `config.json:demotion_threshold`).

- **Balanced SOTAB test data (threshold 0.6):** 92.2% demotion precision (7.8% of demotions are true person columns) and 65.9% coverage of non-person columns.
- **Production base rates (~96% of `full_name` predictions non-person):** approximately 99% demotion precision under Bayesian adjustment.

## Evaluation Results

**4-class accuracy:** 75.8% on held-out SOTAB test (2,117 columns).

| Class | Precision | Recall | F1 |
|---|---|---|---|
| `person` | 74.3% | 76.3% | 75.3% |
| `place` | 75.4% | 76.8% | 76.1% |
| `organization` | 66.7% | 68.9% | 67.8% |
| `creative_work` | 85.6% | 79.8% | 82.6% |

- **Training data:** 2,911 SOTAB validation columns (`person`: 816, `place`: 719, `organization`: 647, `creative_work`: 729).
- **Test data:** 2,117 SOTAB test columns (`person`: 595, `place`: 462, `organization`: 466, `creative_work`: 594).

## Implementation Status

The classifier is implemented in `crates/finetype-model/src/entity.rs` using shared Model2Vec resources and statistical feature computation. A caller may load it via `EntityClassifier::load` or `load_shared` and attach it with `set_entity_classifier`; no binary or extension in this repository does so.
