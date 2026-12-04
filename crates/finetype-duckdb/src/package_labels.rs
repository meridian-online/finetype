//! `finetype_package_labels(path)` — the labels a Data Package records.
//!
//! A table function, one row per field of every resource in a Frictionless
//! `datapackage.json`: `resource`, `field`, `label` (the field's
//! `x-finetype-label`, NULL when it has none) and `nominated` (whether it
//! carries `x-finetype-nominated: true`). A query joins it to skip
//! `finetype_profile` for columns whose label was already accepted.
//!
//! It is a table function rather than an argument on the `finetype_profile`
//! aggregate because an aggregate runs per column: a path argument there would
//! open the file once per column and still run the classifier on a column
//! whose answer is already known.
//!
//! The file is read with the host filesystem at bind time, relative to the
//! process's working directory; DuckDB's virtual filesystems (`http://`,
//! `s3://`) are not reachable from a Rust table function on this pin. A
//! resource whose `schema` is a path is read relative to the package's own
//! directory. The parsing is [`finetype_core::datapackage_labels`].

use duckdb::{
    core::{DataChunkHandle, Inserter, LogicalTypeHandle, LogicalTypeId},
    vtab::{BindInfo, InitInfo, TableFunctionInfo, VTab},
};
use finetype_core::datapackage_labels::{field_labels, FieldLabel};
use serde_json::Value;
use std::error::Error;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

pub struct PackageLabelsBind {
    rows: Vec<FieldLabel>,
}

pub struct PackageLabelsInit {
    next: AtomicUsize,
}

pub struct FineTypePackageLabels;

fn read_json(path: &Path) -> std::result::Result<Value, String> {
    let text = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    serde_json::from_str(&text).map_err(|e| format!("not valid JSON: {e}"))
}

/// Reads a descriptor from disk and lists its fields.
pub fn read_package(path: &Path) -> std::result::Result<Vec<FieldLabel>, String> {
    let descriptor = read_json(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let base: PathBuf = path.parent().map(Path::to_path_buf).unwrap_or_default();
    let rows = field_labels(&descriptor, |reference| {
        if reference.contains("://") {
            return Err("a schema at a URL is not read; only a local path is".into());
        }
        read_json(&base.join(reference))
    })
    .map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(rows)
}

impl VTab for FineTypePackageLabels {
    type InitData = PackageLabelsInit;
    type BindData = PackageLabelsBind;

    fn bind(bind: &BindInfo) -> std::result::Result<Self::BindData, Box<dyn Error>> {
        let varchar = || LogicalTypeHandle::from(LogicalTypeId::Varchar);
        bind.add_result_column("resource", varchar());
        bind.add_result_column("field", varchar());
        bind.add_result_column("label", varchar());
        bind.add_result_column("nominated", LogicalTypeHandle::from(LogicalTypeId::Boolean));

        let path = bind.get_parameter(0).to_string();
        let rows =
            read_package(Path::new(&path)).map_err(|e| format!("finetype_package_labels: {e}"))?;
        bind.set_cardinality(rows.len() as u64, true);
        Ok(PackageLabelsBind { rows })
    }

    fn init(_: &InitInfo) -> std::result::Result<Self::InitData, Box<dyn Error>> {
        Ok(PackageLabelsInit {
            next: AtomicUsize::new(0),
        })
    }

    fn func(
        func: &TableFunctionInfo<Self>,
        output: &mut DataChunkHandle,
    ) -> std::result::Result<(), Box<dyn Error>> {
        let rows = &func.get_bind_data().rows;
        let start = func.get_init_data().next.load(Ordering::Relaxed);
        let mut resource = output.flat_vector(0);
        let field = output.flat_vector(1);
        let mut label = output.flat_vector(2);
        let mut nominated = output.flat_vector(3);
        let n = rows.len().saturating_sub(start).min(resource.capacity());
        // SAFETY: column 3 is declared BOOLEAN, whose physical storage is one
        // byte per row, and no other reference to it is live.
        let flags = unsafe { nominated.as_mut_slice::<bool>() };
        for (i, row) in rows[start..start + n].iter().enumerate() {
            match &row.resource {
                Some(r) => resource.insert(i, r.as_str()),
                None => resource.set_null(i),
            }
            field.insert(i, row.field.as_str());
            match &row.label {
                Some(l) => label.insert(i, l.as_str()),
                None => label.set_null(i),
            }
            flags[i] = row.nominated;
        }
        func.get_init_data()
            .next
            .store(start + n, Ordering::Relaxed);
        output.set_len(n);
        Ok(())
    }

    fn parameters() -> Option<Vec<LogicalTypeHandle>> {
        Some(vec![LogicalTypeHandle::from(LogicalTypeId::Varchar)])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "finetype-package-labels-{name}-{}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn reads_a_schema_file_beside_the_package() {
        let dir = scratch("external");
        std::fs::write(
            dir.join("datapackage.json"),
            r#"{"resources":[{"name":"t","schema":"t.schema.json"}]}"#,
        )
        .unwrap();
        std::fs::write(
            dir.join("t.schema.json"),
            r#"{"fields":[{"name":"a","x-finetype-label":"datetime.date.iso","x-finetype-nominated":true}]}"#,
        )
        .unwrap();
        let rows = read_package(&dir.join("datapackage.json")).unwrap();
        assert_eq!(rows.len(), 1);
        assert!(rows[0].nominated);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_missing_file_names_its_path() {
        let err = read_package(Path::new("no/such/datapackage.json")).unwrap_err();
        assert!(err.contains("no/such/datapackage.json"), "{err}");
    }

    #[test]
    fn a_schema_url_is_refused_not_fetched() {
        let dir = scratch("url");
        std::fs::write(
            dir.join("datapackage.json"),
            r#"{"resources":[{"name":"t","schema":"https://example.com/s.json"}]}"#,
        )
        .unwrap();
        let err = read_package(&dir.join("datapackage.json")).unwrap_err();
        assert!(err.contains("URL"), "{err}");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
