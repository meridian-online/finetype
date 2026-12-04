//! FineType Core
//!
//! Core library for precision format detection taxonomy and data generation.
//!
//! - `taxonomy` — domain.category.type label format with transformation contracts
//! - `generator` — synthetic data generation for all 252 types
//! - `checker` — taxonomy ↔ generator alignment validation
//! - `tokenizer` — text tokenization for model training
//! - `json_schema`, `datapackage` — JSON Schema and Frictionless Data Package emitters
//! - `datapackage_labels` — reads the labels and nominations a Data Package records

pub mod checker;
pub mod checksum;
pub mod constraint_fit;
pub mod datapackage;
pub mod datapackage_labels;
pub mod datetime_format;
pub mod discrimination;
pub mod display;
pub mod enum_domain;
pub mod fast_path;
pub mod frictionless_vocabulary;
pub mod generator;
pub mod grade;
pub mod infer;
pub mod json_reader;
pub mod json_schema;
pub mod locale_data;
pub mod membership;
pub mod ossie;
pub mod quality;
pub mod structure;
pub mod table_validator;
pub mod taxonomy;
pub mod tokenizer;
pub mod validation_veto;
pub mod validator;
pub mod validator_snapshot;

pub use checker::{format_report, CheckReport, Checker};
pub use constraint_fit::{fit_pattern_to_observed, PatternFit, MAX_OBSERVED_SHAPES};
pub use display::DisplayBlock;
pub use fast_path::deterministic_fast_path;
pub use frictionless_vocabulary::{
    constraint_allowed, constraint_vocabulary, is_profile_field_type, PROFILE_FIELD_TYPES,
};
pub use generator::{Generator, Sample};
pub use grade::{grade_value_for_label, Grade, Note, NoteKind, NotesError, NotesMatcher};
pub use json_reader::{collect_json, collect_ndjson, JsonPathMap};
pub use quality::{
    compute_column_quality, compute_file_grade, ColumnQualityScore, FileQualityGrade,
};
pub use table_validator::{
    check_value_against_property, split_rows, validate_table, CellError, ColumnNotes,
    ColumnValidationStats, RowErrors, TableValidationResult, TableValidatorError, ValueCheck,
};
#[cfg(feature = "embedded-taxonomy")]
pub use taxonomy::{frictionless_for, publication_for};
pub use taxonomy::{
    DdlInfo, Definition, Designation, Frictionless, GeneratePolicy, Label, LabelPublication,
    PatternSource, Taxonomy, TierGraph, TierGraphSummary, Validation, FRICTIONLESS_TYPES,
};
pub use tokenizer::Tokenizer;
pub use validation_veto::{
    audited_safe_labels, evaluate_validation_veto, veto_shape_fallback, ValidationVeto,
    VETO_THRESHOLD,
};
pub use validator::{
    resolve_label_validator, validate_column, validate_column_for_label, validate_value,
    validate_value_for_label, ColumnStats, ColumnValidationResult, CompiledValidator,
    InvalidStrategy, LabelValidator, QuarantinedValue, ValidationCheck, ValidationError,
    ValidationResult, ValidatorError,
};
