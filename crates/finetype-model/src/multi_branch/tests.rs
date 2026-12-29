//! Tests for the multi-branch model.

use super::*;

#[test]
fn test_config_deserialization() {
    // Old-style config without header/activation/layer_norm fields (backward compat)
    let json = r#"{
            "char_dim": 960,
            "embed_dim": 512,
            "stats_dim": 27,
            "char_hidden": [300, 300],
            "embed_hidden": [200, 200],
            "stats_hidden": [128, 64],
            "merge_hidden": [500, 500],
            "n_classes": 250,
            "dropout": 0.35,
            "head_type": "Flat"
        }"#;
    let config: MultiBranchConfig = serde_json::from_str(json).unwrap();
    assert_eq!(config.char_dim, 960);
    assert_eq!(config.embed_dim, 512);
    assert_eq!(config.stats_dim, 27);
    assert_eq!(config.header_dim, 0); // default
    assert_eq!(config.header_hidden, [0, 0]); // default
    assert!(!config.has_header_branch());
    assert_eq!(config.n_classes, 250);
    assert_eq!(config.merged_dim(), 564); // 3-branch only
                                          // New fields default to backward-compatible values
    assert_eq!(config.activation, Activation::ReLU);
    assert!(!config.use_layer_norm);
}

#[test]
fn test_config_validation_branch_without_type_index_keys() {
    // A config with a trained validation branch but NO type_index_keys (the
    // potion-8M training-pipeline bug). It must deserialise with an enabled
    // validation branch and EMPTY type_index_keys — the precondition for the
    // taxonomy-derived fallback in resolve_validation_extractor (without which
    // the branch is silently fed zeros and the model mis-predicts).
    let json = r#"{
            "char_dim": 960,
            "embed_dim": 1024,
            "stats_dim": 27,
            "header_dim": 128,
            "char_hidden": [450, 450],
            "embed_hidden": [300, 300],
            "stats_hidden": [192, 96],
            "header_hidden": [192, 96],
            "valid_dim": 244,
            "valid_hidden": [192, 128],
            "merge_hidden": [750, 750],
            "n_classes": 244,
            "dropout": 0.35,
            "head_type": "Flat",
            "activation": "ReLU",
            "use_layer_norm": false
        }"#;
    let config: MultiBranchConfig = serde_json::from_str(json).unwrap();
    assert!(config.has_validation_branch());
    assert_eq!(config.valid_dim, 244);
    assert!(
        config.type_index_keys.is_empty(),
        "missing type_index_keys must default to empty so the taxonomy-derived fallback fires"
    );
}

#[test]
fn test_config_deserialization_with_header() {
    let json = r#"{
            "char_dim": 960,
            "embed_dim": 512,
            "stats_dim": 27,
            "header_dim": 128,
            "char_hidden": [300, 300],
            "embed_hidden": [200, 200],
            "stats_hidden": [128, 64],
            "header_hidden": [128, 64],
            "merge_hidden": [500, 500],
            "n_classes": 250,
            "dropout": 0.35,
            "head_type": "Flat"
        }"#;
    let config: MultiBranchConfig = serde_json::from_str(json).unwrap();
    assert_eq!(config.header_dim, 128);
    assert_eq!(config.header_hidden, [128, 64]);
    assert!(config.has_header_branch());
    assert_eq!(config.merged_dim(), 628); // 300+200+64+64
}

#[test]
fn test_config_deserialization_gelu_layer_norm() {
    // New-style config with GELU + LayerNorm (autoresearch winner)
    let json = r#"{
            "char_dim": 960,
            "embed_dim": 512,
            "stats_dim": 27,
            "header_dim": 128,
            "char_hidden": [450, 450],
            "embed_hidden": [300, 300],
            "stats_hidden": [192, 96],
            "header_hidden": [750, 750],
            "merge_hidden": [500, 500],
            "n_classes": 250,
            "dropout": 0.35,
            "head_type": "Flat",
            "activation": "GELU",
            "use_layer_norm": true
        }"#;
    let config: MultiBranchConfig = serde_json::from_str(json).unwrap();
    assert_eq!(config.activation, Activation::GELU);
    assert!(config.use_layer_norm);
    assert!(config.has_header_branch());
}

#[test]
fn test_config_deserialization_hierarchical() {
    let json = r#"{
            "char_dim": 960,
            "embed_dim": 512,
            "stats_dim": 27,
            "char_hidden": [300, 300],
            "embed_hidden": [200, 200],
            "stats_hidden": [128, 64],
            "merge_hidden": [500, 500],
            "n_classes": 250,
            "dropout": 0.35,
            "head_type": "Hierarchical"
        }"#;
    let config: MultiBranchConfig = serde_json::from_str(json).unwrap();
    assert_eq!(config.head_type, HeadType::Hierarchical);
    assert_eq!(config.n_classes, 250);
}

#[test]
fn ac05_config_deserialization_with_validation_branch() {
    let json = r#"{
            "char_dim": 960,
            "embed_dim": 512,
            "stats_dim": 27,
            "header_dim": 128,
            "valid_dim": 239,
            "char_hidden": [300, 300],
            "embed_hidden": [200, 200],
            "stats_hidden": [128, 64],
            "header_hidden": [128, 64],
            "valid_hidden": [128, 64],
            "merge_hidden": [500, 500],
            "n_classes": 250,
            "dropout": 0.35,
            "head_type": "Flat",
            "type_index_keys": ["container.data.csv", "datetime.date.iso_8601"]
        }"#;
    let config: MultiBranchConfig = serde_json::from_str(json).unwrap();
    assert_eq!(config.valid_dim, 239);
    assert_eq!(config.valid_hidden, [128, 64]);
    assert!(config.has_validation_branch());
    assert_eq!(config.type_index_keys.len(), 2);
    // 5-branch merged_dim: 300 + 200 + 64 + 64 + 64 = 692
    assert_eq!(config.merged_dim(), 692);
}

#[test]
fn ac06_config_backward_compat_no_validation() {
    // Old config without valid_dim/valid_hidden — should default to no validation
    let json = r#"{
            "char_dim": 960,
            "embed_dim": 512,
            "stats_dim": 27,
            "header_dim": 128,
            "char_hidden": [300, 300],
            "embed_hidden": [200, 200],
            "stats_hidden": [128, 64],
            "header_hidden": [128, 64],
            "merge_hidden": [500, 500],
            "n_classes": 250,
            "dropout": 0.35,
            "head_type": "Flat"
        }"#;
    let config: MultiBranchConfig = serde_json::from_str(json).unwrap();
    assert_eq!(config.valid_dim, 0);
    assert_eq!(config.valid_hidden, [0, 0]);
    assert!(!config.has_validation_branch());
    assert!(config.type_index_keys.is_empty());
    // 4-branch merged_dim: 300 + 200 + 64 + 64 = 628
    assert_eq!(config.merged_dim(), 628);
}

#[test]
fn test_is_multi_branch_dir_missing_files() {
    // Use a path that definitely doesn't contain model files
    assert!(!MultiBranchClassifier::is_multi_branch_dir(
        "/tmp/nonexistent-finetype-test"
    ));
}

#[test]
fn ac06_config_deserialization_v13_validation_branch() {
    // v13 config with valid_hidden=[192, 128] (wider validation branch).
    let json = r#"{
            "char_dim": 960,
            "embed_dim": 512,
            "stats_dim": 27,
            "header_dim": 128,
            "valid_dim": 240,
            "char_hidden": [450, 450],
            "embed_hidden": [300, 300],
            "stats_hidden": [192, 96],
            "header_hidden": [192, 96],
            "valid_hidden": [192, 128],
            "merge_hidden": [750, 750],
            "n_classes": 240,
            "dropout": 0.35,
            "head_type": "Flat"
        }"#;
    let config: MultiBranchConfig = serde_json::from_str(json).unwrap();
    assert_eq!(config.valid_dim, 240);
    assert_eq!(config.valid_hidden, [192, 128]);
    assert!(config.has_validation_branch());
    // v13 merged_dim: 450 + 300 + 96 + 96 + 128 = 1070
    assert_eq!(config.merged_dim(), 1070);
}

#[test]
fn snapshot_is_resolved_or_refused() {
    let keys = vec!["a.b.c".to_string()];
    let good = br#"{"format":1,"keys":["a.b.c"],"validations":{}}"#;

    assert!(build_validation_extractor(true, &keys, Some(b"not json")).is_err());
    assert!(build_validation_extractor(false, &keys, Some(b"not json")).is_err());
    assert!(build_validation_extractor(true, &[], Some(good)).is_err());
    assert!(build_validation_extractor(false, &keys, Some(good)).is_err());
    assert!(build_validation_extractor(true, &keys, Some(good))
        .unwrap()
        .is_some());
    assert!(build_validation_extractor(true, &keys, None)
        .unwrap()
        .is_some());
    assert!(build_validation_extractor(true, &[], None)
        .unwrap()
        .is_none());
    assert!(build_validation_extractor(false, &keys, None)
        .unwrap()
        .is_none());
}

const MINIMAL_TOKENIZER_JSON: &str = r###"{
    "version": "1.0",
    "model": {
        "type": "WordPiece",
        "unk_token": "[UNK]",
        "continuing_subword_prefix": "##",
        "max_input_chars_per_word": 100,
        "vocab": { "[PAD]": 0, "[UNK]": 1, "email": 2 }
    },
    "normalizer": {
        "type": "BertNormalizer",
        "clean_text": true,
        "handle_chinese_chars": true,
        "strip_accents": null,
        "lowercase": true
    },
    "pre_tokenizer": { "type": "BertPreTokenizer" }
}"###;

fn write_test_m2v_dir(dir: &Path, dim: usize) {
    std::fs::create_dir_all(dir).unwrap();
    std::fs::write(dir.join("tokenizer.json"), MINIMAL_TOKENIZER_JSON).unwrap();
    let data = vec![0.25f32; 3 * dim];
    let embeddings = Tensor::from_vec(data, (3, dim), &Device::Cpu).unwrap();
    let mut tensors = std::collections::HashMap::new();
    tensors.insert("embeddings".to_string(), embeddings);
    candle_core::safetensors::save(&tensors, dir.join("model.safetensors")).unwrap();
}

#[test]
fn load_model2vec_finds_sibling_directory() {
    let tmp = tempfile::tempdir().unwrap();
    let model_dir = tmp.path().join("m2v8m-s43");
    std::fs::create_dir_all(&model_dir).unwrap();
    write_test_m2v_dir(&tmp.path().join("model2vec"), 6);

    let res = MultiBranchClassifier::load_model2vec(&model_dir).unwrap();
    assert_eq!(res.embed_dim().unwrap(), 6);
}

#[test]
fn load_model2vec_prefers_local_over_sibling() {
    let tmp = tempfile::tempdir().unwrap();
    let model_dir = tmp.path().join("m2v8m-s43");
    write_test_m2v_dir(&model_dir.join("model2vec"), 4);
    write_test_m2v_dir(&tmp.path().join("model2vec"), 8);

    let res = MultiBranchClassifier::load_model2vec(&model_dir).unwrap();
    assert_eq!(res.embed_dim().unwrap(), 4);
}

#[test]
fn load_value_model2vec_resolves_relative_to_model_dir() {
    let tmp = tempfile::tempdir().unwrap();
    let model_dir = tmp.path().join("m2v8m-s43");
    write_test_m2v_dir(&model_dir.join("value_model2vec"), 12);

    let dual_cfg = br#"{
        "char_dim": 960, "embed_dim": 1024, "stats_dim": 27,
        "char_hidden": [300, 300], "embed_hidden": [200, 200], "stats_hidden": [128, 64],
        "merge_hidden": [500, 500], "n_classes": 244, "dropout": 0.35, "head_type": "Flat",
        "value_embed_model": "value_model2vec"
    }"#;
    let res = MultiBranchClassifier::load_value_model2vec(&model_dir, dual_cfg)
        .unwrap()
        .expect("dual-encoder config must load value_model2vec");
    assert_eq!(res.embed_dim().unwrap(), 12);

    let single_cfg = br#"{
        "char_dim": 960, "embed_dim": 512, "stats_dim": 27,
        "char_hidden": [300, 300], "embed_hidden": [200, 200], "stats_hidden": [128, 64],
        "merge_hidden": [500, 500], "n_classes": 240, "dropout": 0.35, "head_type": "Flat"
    }"#;
    assert!(
        MultiBranchClassifier::load_value_model2vec(&model_dir, single_cfg)
            .unwrap()
            .is_none()
    );
}
