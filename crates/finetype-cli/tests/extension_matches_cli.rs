//! `finetype profile` and the DuckDB extension give a column the same answer.
//!
//! Both call `ColumnClassifier::profile_column`. This runs the two built
//! artefacts over the first 100 rows of the evaluation files, which is the whole
//! of what either samples, so a step added to one path alone fails here. It
//! compares the two with each other and pins no label, so a new model does not
//! break it.
//!
//! It needs the loadable extension (`make build-extension`), a model and the
//! `duckdb` CLI, so it is ignored by default and run by the CI job that has all
//! three:
//!
//! ```sh
//! make build-extension
//! cargo test --release -p finetype-cli --test extension_matches_cli -- --include-ignored
//! ```

use std::path::{Path, PathBuf};
use std::process::Command;

/// Both paths sample 100 values, so 100 rows leave neither a choice of sample.
const ROWS: usize = 100;

/// `NA` among dates and numbers, where it is missing, and as a continent code,
/// where it is a value. The evaluation files hold the vetoed labels.
const NA_COLUMNS: &str = "\
due,reading,continent
2024-01-05,1.5,EU
NA,NA,NA
2024-02-11,2.25,AS
NA,NA,NA
2024-03-19,3.75,EU
2024-04-23,4.5,SA
NA,NA,NA
2024-05-30,6.25,AF
";

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("workspace root")
}

fn csv_files(dir: &Path) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir)
        .unwrap_or_else(|e| panic!("read {}: {e}", dir.display()))
        .map(|entry| entry.expect("directory entry").path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "csv"))
        .collect();
    files.sort();
    assert!(!files.is_empty(), "no CSV files in {}", dir.display());
    files
}

fn literal(text: &str) -> String {
    format!("'{}'", text.replace('\'', "''"))
}

fn ident(text: &str) -> String {
    format!("\"{}\"", text.replace('"', "\"\""))
}

fn duckdb(sql: &str) -> String {
    let out = Command::new("duckdb")
        .args(["-unsigned", "-no-init", "-noheader", "-list", "-c", sql])
        .env(
            "FINETYPE_MODEL_DIR",
            workspace_root().join("models/default"),
        )
        .env_remove("AI_AGENT")
        .current_dir(workspace_root())
        .output()
        .expect("run the duckdb CLI");
    assert!(
        out.status.success(),
        "duckdb failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).expect("utf8")
}

/// What one path said of a column.
#[derive(Debug, PartialEq)]
struct Answer {
    label: String,
    confidence: f64,
    rule: Option<String>,
    vetoed_type: Option<String>,
}

fn answer(record: &serde_json::Value, rule_key: &str) -> Answer {
    let text = |key: &str| record[key].as_str().map(str::to_string);
    Answer {
        label: text("type").expect("a type"),
        confidence: (record["confidence"].as_f64().expect("a confidence") * 1000.0).round(),
        // The extension names the model when no rule fired; the command line
        // leaves the key out.
        rule: text(rule_key).filter(|rule| rule != "multi-branch"),
        vetoed_type: text("vetoed_type"),
    }
}

/// Each column of `csv` as `finetype profile` types it.
fn cli_answers(csv: &Path) -> Vec<(String, Answer)> {
    let out = Command::new(env!("CARGO_BIN_EXE_finetype"))
        .args(["profile", "-o", "json", "-f"])
        .arg(csv)
        .current_dir(workspace_root())
        .output()
        .expect("run finetype profile");
    assert!(
        out.status.success(),
        "finetype profile failed on {}: {}",
        csv.display(),
        String::from_utf8_lossy(&out.stderr)
    );
    let profile: serde_json::Value = serde_json::from_slice(&out.stdout).expect("JSON");
    profile["columns"]
        .as_array()
        .expect("columns")
        .iter()
        .map(|c| {
            let name = c["column"].as_str().expect("a name").to_string();
            (name, answer(c, "disambiguation_rule"))
        })
        .collect()
}

/// The same columns as the extension types them. `finetype_profile`'s type must
/// also be the one `finetype_detail` explains.
fn extension_answers(extension: &Path, csv: &Path, names: &[&str]) -> Vec<Answer> {
    let per_column: Vec<String> = names
        .iter()
        .enumerate()
        .map(|(i, name)| {
            let (col, header) = (ident(name), literal(name));
            format!(
                "SELECT {i} AS i, finetype_profile({col}, {header}).type AS label, \
                 finetype_detail({col}, {header}) AS detail FROM t"
            )
        })
        .collect();
    let out = duckdb(&format!(
        "SET threads = 1; LOAD {}; \
         CREATE TEMP TABLE t AS SELECT * FROM read_csv({}, header = true, all_varchar = true); \
         SELECT json_object('label', label, 'detail', detail::JSON) FROM ({}) ORDER BY i;",
        literal(&extension.to_string_lossy()),
        literal(&csv.to_string_lossy()),
        per_column.join(" UNION ALL "),
    ));
    out.lines()
        .filter(|line| line.starts_with('{'))
        .map(|line| {
            let row: serde_json::Value = serde_json::from_str(line).expect("a JSON row");
            let answer = answer(&row["detail"], "disambiguation");
            assert_eq!(row["label"], answer.label.as_str(), "profile and detail");
            answer
        })
        .collect()
}

#[test]
#[ignore = "needs `make build-extension`, a model and the duckdb CLI; CI runs it with --include-ignored"]
fn the_extension_and_the_command_line_agree_on_every_column() {
    let root = workspace_root();
    let extension = std::env::var_os("FINETYPE_EXTENSION")
        .map(PathBuf::from)
        .unwrap_or_else(|| root.join("target/release/finetype.duckdb_extension"));
    assert!(
        extension.is_file(),
        "no extension at {}: run `make build-extension` first",
        extension.display()
    );

    let work = tempfile::tempdir().expect("temp dir");
    let na_columns = work.path().join("na_columns.csv");
    std::fs::write(&na_columns, NA_COLUMNS).expect("write fixture");
    let mut files = csv_files(&root.join("eval/datasets/gold_external"));
    files.extend(csv_files(&root.join("eval/datasets/csv")));
    files.push(na_columns);

    let (mut columns, mut vetoed, mut disagree) = (0, 0, Vec::new());
    for file in &files {
        let name = file.file_name().expect("a file name").to_string_lossy();
        let first_rows = work.path().join(format!("first_rows_{name}"));
        duckdb(&format!(
            "COPY (SELECT * FROM read_csv({}, header = true, all_varchar = true) LIMIT {ROWS}) \
             TO {} (HEADER);",
            literal(&file.to_string_lossy()),
            literal(&first_rows.to_string_lossy()),
        ));
        let cli = cli_answers(&first_rows);
        let names: Vec<&str> = cli.iter().map(|(name, _)| name.as_str()).collect();
        let ext = extension_answers(&extension, &first_rows, &names);
        assert_eq!(cli.len(), ext.len(), "{name}: a row per column");
        for ((column, cli), ext) in cli.iter().zip(&ext) {
            columns += 1;
            vetoed += usize::from(cli.vetoed_type.is_some());
            if cli != ext {
                disagree.push(format!(
                    "{name} {column}:\n    command line {cli:?}\n    extension    {ext:?}"
                ));
            }
        }
    }
    assert!(
        disagree.is_empty(),
        "{} of {columns} columns differ:\n  {}",
        disagree.len(),
        disagree.join("\n  ")
    );
    // Without a vetoed column the files would not exercise the shared step.
    assert!(vetoed > 0, "no column was vetoed in {columns}");
}
