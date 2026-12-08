//! Profile I/O helpers: JSON/CSV input reading and JSON output reconstruction.

use super::*;

// ═══════════════════════════════════════════════════════════════════════════════
// PROFILE HELPERS — JSON/CSV input reading and JSON output reconstruction
// ═══════════════════════════════════════════════════════════════════════════════

/// Read JSON or NDJSON input into (headers, columns, row_count).
pub(crate) fn read_json_input(
    file: &std::path::Path,
    ext: &str,
) -> Result<(Vec<String>, Vec<Vec<String>>, usize)> {
    use finetype_core::json_reader;

    if ext == "json" {
        let content = std::fs::read_to_string(file)?;
        let value: serde_json::Value = serde_json::from_str(&content)
            .map_err(|e| anyhow::anyhow!("Malformed JSON in {:?}: {}", file, e))?;

        match &value {
            serde_json::Value::Array(arr) => {
                // Top-level array → treat as multi-row
                let mut all_paths: indexmap::IndexMap<String, Vec<Option<String>>> =
                    indexmap::IndexMap::new();
                let row_count = arr.len();
                for item in arr {
                    let item_map = json_reader::collect_json(item);
                    for (path, values) in item_map.all_paths() {
                        let entry = all_paths.entry(path.clone()).or_default();
                        entry.extend(values.iter().cloned());
                    }
                    // Fill missing paths with None
                    for (path, values) in &mut all_paths {
                        if !item_map.all_paths().contains_key(path) {
                            values.push(None);
                        }
                    }
                }
                let headers: Vec<String> = all_paths.keys().cloned().collect();
                let columns: Vec<Vec<String>> = all_paths
                    .values()
                    .map(|vals| {
                        vals.iter()
                            .filter_map(|v| v.clone())
                            .filter(|v| !v.is_empty())
                            .collect()
                    })
                    .collect();
                eprintln!(
                    "Found {} paths across {} array elements",
                    headers.len(),
                    row_count
                );
                Ok((headers, columns, row_count))
            }
            serde_json::Value::Object(_) => {
                let path_map = json_reader::collect_json(&value);
                let headers: Vec<String> = path_map.paths().cloned().collect();
                let columns: Vec<Vec<String>> = headers
                    .iter()
                    .map(|h| {
                        path_map
                            .get(h)
                            .map(|vals| {
                                vals.iter()
                                    .filter_map(|v| v.clone())
                                    .filter(|v| !v.is_empty())
                                    .collect()
                            })
                            .unwrap_or_default()
                    })
                    .collect();
                let row_count = path_map.row_count();
                eprintln!("Found {} paths in single JSON document", headers.len());
                Ok((headers, columns, row_count))
            }
            _ => {
                anyhow::bail!(
                    "JSON input must be an object or array of objects, got scalar value in {:?}",
                    file
                );
            }
        }
    } else {
        // NDJSON/JSONL: read line by line
        let reader = std::fs::File::open(file)?;
        let path_map = json_reader::collect_ndjson(reader)
            .map_err(|e| anyhow::anyhow!("Error reading NDJSON from {:?}: {}", file, e))?;

        let headers: Vec<String> = path_map.paths().cloned().collect();
        let columns: Vec<Vec<String>> = headers
            .iter()
            .map(|h| {
                path_map
                    .get(h)
                    .map(|vals| {
                        vals.iter()
                            .filter_map(|v| v.clone())
                            .filter(|v| !v.is_empty())
                            .collect()
                    })
                    .unwrap_or_default()
            })
            .collect();
        let row_count = path_map.row_count();
        eprintln!(
            "Found {} paths across {} NDJSON documents",
            headers.len(),
            row_count
        );
        Ok((headers, columns, row_count))
    }
}

/// True when a trimmed field is missing. A value is missing only when it is
/// NULL, which duckdb renders as the empty string under the pinned
/// `.nullvalue ''`. A literal such as `NA`, `None` or `null` is data: `NA` is
/// North America's continent code and Namibia's country code, so dropping it
/// would tell a reader of the profile that those values are absent.
fn is_missing(trimmed: &str) -> bool {
    trimmed.is_empty()
}

/// Name of the constant column `read_csv_input` appends to every row it reads
/// through duckdb, so that no row re-emits as an empty line. Dropped by
/// position, so a source column that happens to share the name is unaffected.
const ROW_MARKER: &str = "__finetype_row_marker";

/// One `sniff_csv` verdict: the dialect it settled on, how many columns it
/// claims, and the ready-made `read_csv(...)` call duckdb itself wrote for it.
///
/// `quote` carries duckdb's `(empty)` sentinel verbatim when the sniffer chose
/// no quote character; `EMPTY_SENTINEL` is the only place that string is
/// interpreted.
#[derive(Debug, Clone)]
struct CsvSniff {
    delim: String,
    quote: String,
    skip: usize,
    ncols: usize,
    /// duckdb's own `FROM read_csv(...);` rendering, stripped to the call.
    call: String,
}

/// `sniff_csv` renders an empty dialect character as this literal string
/// rather than as an empty field.
const EMPTY_SENTINEL: &str = "(empty)";

/// Run `sniff_csv` once and parse its verdict, or `None` if duckdb refused the
/// file or emitted something we cannot read. A refusal is not an error here:
/// the caller ranks whatever verdicts it got and falls back when it has none.
///
/// `pin_first_row` passes `skip=0` to `sniff_csv` itself, so duckdb's own
/// sniffer is not free to trade a wider column count for a `SkipRows` that
/// makes some later row look more consistent — it reports the dialect and
/// column count the file's actual first row supports.
fn sniff_csv(
    file: &std::path::Path,
    delimiter: Option<char>,
    null_padding: bool,
    pin_first_row: bool,
) -> Option<CsvSniff> {
    let raw_path = file.to_string_lossy();
    let input_literal = crate::sql::sql_quote(&raw_path);
    let mut opts = String::from("all_varchar=true");
    if null_padding {
        opts.push_str(", null_padding=true");
    }
    if pin_first_row {
        opts.push_str(", skip=0");
    }
    if let Some(delim) = delimiter {
        opts.push_str(", sep=");
        opts.push_str(&crate::sql::sql_quote(&delim.to_string()));
    }
    // `SkipRows` is a UBIGINT, and from duckdb 2.0.1 the `-json` output mode
    // renders UBIGINT as a quoted string ("100") where 2.0.0 rendered a
    // number. A string fails `as_u64`, every sniff came back `None`, and the
    // read fell through to the bare auto-detect call that can widen the
    // schema. Casting both counts to BIGINT, which every release renders as a
    // JSON number, keeps the parse independent of that rendering.
    let query = format!(
        "SELECT Delimiter AS delim, Quote AS quote, SkipRows::BIGINT AS skip, \
         len(Columns)::BIGINT AS ncols, Columns AS columns, Prompt AS prompt \
         FROM sniff_csv({input_literal}, {opts});"
    );
    let out = std::process::Command::new("duckdb")
        .arg("-json")
        .arg("-c")
        .arg(&query)
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let rows: serde_json::Value = serde_json::from_slice(&out.stdout).ok()?;
    let row = rows.get(0)?;
    let prompt = row.get("prompt")?.as_str()?;
    let columns: Vec<(String, String)> = row
        .get("columns")?
        .as_array()?
        .iter()
        .map(|c| {
            Some((
                c.get("name")?.as_str()?.to_string(),
                c.get("type")?.as_str()?.to_string(),
            ))
        })
        .collect::<Option<_>>()?;
    let call = escape_rendered_call(&read_call_from_prompt(prompt)?, &raw_path, &columns)?;
    Some(CsvSniff {
        delim: row.get("delim")?.as_str()?.to_string(),
        quote: row.get("quote")?.as_str()?.to_string(),
        skip: row.get("skip")?.as_u64()? as usize,
        ncols: row.get("ncols")?.as_u64()? as usize,
        call,
    })
}

/// Double the quotes duckdb leaves raw in the `read_csv(...)` call it renders.
///
/// duckdb writes the file path and every sniffed column name into that call
/// verbatim, so a single quote in either (`it's`, `o'brien.csv`) ends the SQL
/// string early and the whole read fails, not just the column. Both strings
/// are known exactly — the path is the one we passed, the names come from
/// `Columns` — so their raw renderings are found by exact match and replaced
/// with properly quoted literals. A call with no quote in either is returned
/// unchanged. `None` when a rendering that needs escaping is not where duckdb
/// puts it, so the caller treats the sniff as unusable rather than run a call
/// that would not parse.
fn escape_rendered_call(
    call: &str,
    raw_path: &str,
    columns: &[(String, String)],
) -> Option<String> {
    use crate::sql::sql_quote;
    let needs_escape = raw_path.contains('\'')
        || columns
            .iter()
            .any(|(name, ty)| name.contains('\'') || ty.contains('\''));
    if !needs_escape {
        return Some(call.to_string());
    }
    let raw_head = format!("read_csv('{raw_path}', ");
    let rest = call.strip_prefix(&raw_head)?;
    let render = |quote: &dyn Fn(&str) -> String| {
        let fields: Vec<String> = columns
            .iter()
            .map(|(name, ty)| format!("{}: {}", quote(name), quote(ty)))
            .collect();
        format!("columns={{{}}}", fields.join(", "))
    };
    let raw_columns = render(&|s: &str| format!("'{s}'"));
    let (before, after) = rest.split_once(&raw_columns)?;
    Some(format!(
        "read_csv({}, {before}{}{after}",
        sql_quote(raw_path),
        render(&|s: &str| sql_quote(s)),
    ))
}

/// Strip duckdb's `Prompt` rendering down to the bare `read_csv(...)` call.
/// `FROM read_csv('f', …);` → `read_csv('f', …)`.
fn read_call_from_prompt(prompt: &str) -> Option<String> {
    let trimmed = prompt.trim().trim_end_matches(';').trim();
    let call = trimmed.strip_prefix("FROM ")?.trim();
    if !call.starts_with("read_csv(") || !call.ends_with(')') {
        return None;
    }
    Some(call.to_string())
}

/// Append an option inside an existing `read_csv(...)` call.
fn with_option(call: &str, option: &str) -> String {
    format!("{}, {option})", &call[..call.len() - 1])
}

/// How many fields the row at `sniff.skip` splits into under `sniff`'s own
/// dialect, or `None` when the dialect is not one the csv crate can express
/// (a multi-byte delimiter), the file cannot be read, or no row of actual
/// data follows the one `sniff.skip` lands on.
///
/// This is the arbiter between two sniffs that disagree: a CSV's first row
/// names its columns, so a sniff claiming more columns than that row has
/// fields has invented the difference. Requiring a row to follow the one
/// being confirmed is what keeps a sniff from confirming itself against the
/// file's own last row: a `SkipRows` that lands there is not naming a header
/// for anything, and duckdb's sniffer will propose exactly that skip when no
/// real delimiter agrees across the whole file but the lone row left over
/// happens to split consistently under one.
fn header_field_count(file: &std::path::Path, sniff: &CsvSniff) -> Option<usize> {
    let delim = single_byte(&sniff.delim)?;
    let mut builder = csv::ReaderBuilder::new();
    builder.delimiter(delim).has_headers(false).flexible(true);
    match single_byte(&sniff.quote) {
        Some(q) => {
            builder.quoting(true).quote(q);
        }
        None => {
            builder.quoting(false);
        }
    }
    let handle = std::fs::File::open(file).ok()?;
    let mut reader = builder.from_reader(handle);
    let mut records = reader.records();
    for _ in 0..sniff.skip {
        records.next()?.ok()?;
    }
    let header = records.next()?.ok()?;
    records.next()?.ok()?;
    Some(header.len())
}

/// The single byte a dialect character stands for, or `None` for duckdb's
/// `(empty)` sentinel, the empty string, or anything wider than one byte.
fn single_byte(s: &str) -> Option<u8> {
    if s.is_empty() || s == EMPTY_SENTINEL || s.len() != 1 {
        return None;
    }
    Some(s.as_bytes()[0])
}

/// Pick the column list to read with. Ranks the sniffs widest-first and takes
/// the first one the header row confirms; ties keep the strict sniff, which is
/// listed first and which `sort_by_key` is stable for. A sniff whose `skip`
/// leaves no data row behind it never confirms — see `header_field_count` —
/// so it is passed over here for the other candidate exactly as any other
/// unconfirmed sniff would be.
///
/// When nothing confirms, the fallback is not an unconfirmed guess: it
/// re-sniffs with `SkipRows` pinned to zero, the dialect and column count the
/// file's row that is actually first supports, with no skip search free to
/// trade that for a wider count. Only when duckdb cannot even do that does
/// this fall back to whichever raw candidate exists.
fn choose_sniff(
    file: &std::path::Path,
    delimiter: Option<char>,
    strict: Option<&CsvSniff>,
    padded: Option<&CsvSniff>,
) -> Option<CsvSniff> {
    let mut ranked: Vec<&CsvSniff> = strict.into_iter().chain(padded).collect();
    ranked.sort_by_key(|c| std::cmp::Reverse(c.ncols));
    ranked
        .iter()
        .copied()
        .find(|c| header_field_count(file, c) == Some(c.ncols))
        .cloned()
        .or_else(|| sniff_csv(file, delimiter, false, true))
        .or_else(|| strict.or(padded).cloned())
}

/// Read CSV (or Parquet) input into (headers, columns, row_count) by shelling
/// out to the external `duckdb` CLI (choice 0100). This replaces the bespoke
/// csv-crate reader: DuckDB's parallel CSV sniffer handles dialect detection,
/// quoting, and ragged rows, while Parquet is read by the same path with every
/// column cast to VARCHAR.
///
/// DuckDB reads the file (`read_csv(auto_detect, all_varchar, null_padding)` or
/// `read_parquet` with a VARCHAR cast) and re-emits it as a canonical CSV on
/// stdout via the `-csv` output mode (cross-platform; no Unix-only
/// `/dev/stdout`). We parse that canonical CSV with
/// the `csv` crate — quoting/escaping is well-defined, so no value is mangled —
/// and drop only missing values (NULL, which renders as the empty string) into
/// per-column `Vec<String>`. Literal tokens such as `NA` are kept as values.
///
/// HARD DEPENDENCY: `duckdb` must be on PATH (ac-02). When it is absent we fail
/// with the same actionable error shape validate already uses.
pub(crate) fn read_csv_input(
    file: &std::path::Path,
    delimiter: Option<char>,
) -> Result<(Vec<String>, Vec<Vec<String>>, usize)> {
    let is_parquet = file
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| s.eq_ignore_ascii_case("parquet"))
        .unwrap_or(false);

    let input_literal = crate::sql::sql_quote(&file.to_string_lossy());

    // Build the SELECT source. Parquet: cast every column to VARCHAR so the
    // engine sees the same VARCHAR cells the CSV path produces (matches
    // validate.rs's `COLUMNS(*)::VARCHAR` contract).
    //
    // CSV: SNIFF THE SHAPE FIRST, THEN READ WITH THE COLUMN LIST THE SNIFF
    // PINNED. `null_padding=true` is what pads a short ragged row with NULLs —
    // the duckdb analogue of the csv crate's `flexible(true)` — and it is the
    // reason this option is here at all. What it COSTS, and what nobody wrote
    // down until it shipped a wrong descriptor, is that it also licenses the
    // SNIFFER to widen the schema: with widths no longer required to agree, a
    // delimiter that splits only some rows becomes an acceptable delimiter.
    // Measured on duckdb v1.5.5 against tests/fixtures/label_stability/
    // naics_description.csv — one column of prose, written by duckdb's own
    // COPY — `auto_detect=true, all_varchar=true, null_padding=true` reports
    // EIGHT columns (`description`, `column1` … `column7`), splitting the prose
    // on `;`, while the same call without `null_padding` reports one. The seven
    // extra columns reach the descriptor carrying labels and confidences, and
    // the real column is then measured on fragments cut at the first semicolon.
    //
    // Separating the two questions keeps both properties: the column count is a
    // SCHEMA question and belongs to the sniff, the padding is a ROW question
    // and belongs to the read. So we sniff, fix the column list, and pass it to
    // `read_csv` explicitly alongside `null_padding=true` — which then pads
    // short rows without being able to move the column count.
    //
    // Both sniffs are needed, because neither is right on its own. The strict
    // sniff (no `null_padding`) is the one that gets the prose file right, but
    // on a genuinely ragged file it finds NO delimiter whose widths agree and
    // collapses the whole file to a single column named after the header line.
    // The padded sniff is the one that gets the ragged file right. The header
    // row arbitrates: a CSV's first row names its columns, so a sniff claiming
    // more columns than that row has fields has invented the difference. Widest
    // header-confirmed sniff wins; a tie keeps the strict one.
    //
    // A sniff's own `SkipRows` can invent that agreement rather than find it:
    // failing to find one delimiter that splits every row consistently,
    // duckdb's sniffer will sometimes propose skipping ahead until only one
    // row is left, which trivially "agrees" with itself under whatever
    // delimiter it contains. `header_field_count` refuses to confirm a sniff
    // against a row nothing follows, so that candidate is passed over for the
    // other one, and if neither confirms `choose_sniff` re-sniffs with
    // `SkipRows` pinned to zero rather than trust either guess.
    let (source, csv_call) = if is_parquet {
        (
            format!("SELECT COLUMNS(*)::VARCHAR FROM read_parquet({input_literal})"),
            None,
        )
    } else {
        let strict = sniff_csv(file, delimiter, false, false);
        let padded = sniff_csv(file, delimiter, true, false);
        let call = match choose_sniff(file, delimiter, strict.as_ref(), padded.as_ref()) {
            Some(chosen) => {
                // The padded sniff's own prompt already carries the option; the
                // strict sniff's does not, and the read needs it either way.
                if chosen.call.contains("null_padding=") {
                    chosen.call
                } else {
                    with_option(&chosen.call, "null_padding=true")
                }
            }
            // Last resort: duckdb refused to sniff the file at all, so there is
            // no column list to pin and auto-detection is the only option left.
            None => {
                let mut opts =
                    String::from("auto_detect=true, all_varchar=true, null_padding=true");
                if let Some(delim) = delimiter {
                    // Render the delimiter as a SQL literal so quotes and
                    // backslashes are escaped safely.
                    opts.push_str(", sep=");
                    opts.push_str(&crate::sql::sql_quote(&delim.to_string()));
                }
                format!("read_csv({input_literal}, {opts})")
            }
        };
        (format!("SELECT * FROM {call}"), Some(call))
    };

    // Re-emit as canonical CSV on the child's stdout via duckdb's `-csv` output
    // mode, then read it back with the csv crate. `-csv` is cross-platform (no
    // `/dev/stdout`, which is Unix-only and would break the Windows path that is
    // the whole point of choice 0100); duckdb writes RFC-4180 CSV — header row,
    // comma-delimited, quoted where needed — straight to stdout.
    //
    // `.nullvalue ''` is pinned as a leading command so a genuine NULL (an empty
    // cell, or a short row padded by `null_padding`) always renders as the empty
    // string — which `is_missing` drops. WITHOUT this the null rendering would
    // inherit the user's `~/.duckdbrc` `.nullvalue`: if it were set to a
    // non-empty token (e.g. "\\N"), a real NULL would survive as a kept value
    // and corrupt the column. Pinning it makes ingestion environment-
    // independent.
    //
    // Every row also carries a trailing constant column, dropped by position
    // after parsing. Without it, a one-column row whose value is NULL renders
    // as an empty line, which the csv crate skips, so the row would vanish
    // from `row_count` and lower the null rate. With it, that row renders as
    // `,1` and is read like any other.
    let run_duckdb = |source: &str| -> Result<std::process::Output> {
        let query = format!("SELECT *, 1 AS {ROW_MARKER} FROM ({source});");
        std::process::Command::new("duckdb")
            .arg("-csv")
            .arg("-c")
            .arg(".nullvalue ''")
            .arg("-c")
            .arg(&query)
            .output()
            .map_err(|e| {
                anyhow::anyhow!(
                    "could not invoke duckdb CLI (is duckdb on PATH?): {e}. \
                     Install it from https://duckdb.org/docs/installation"
                )
            })
    };

    let mut out = run_duckdb(&source)?;

    // duckdb's PARALLEL CSV scanner rejects `null_padding` combined with a
    // quoted field containing a newline ("parallel scanner does not support
    // null_padding in conjunction with quoted new lines"). Its own remedy is
    // `parallel=false`, so on a first-pass read failure we retry single-threaded
    // before giving up: clean files keep the fast parallel path, while
    // ragged/quoted files now parse rather than aborting the profile (and, in
    // batch mode, taking the rest of the run down with them).
    if !out.status.success() {
        if let Some(call) = csv_call {
            let retry = format!("SELECT * FROM {}", with_option(&call, "parallel=false"));
            out = run_duckdb(&retry)?;
        }
    }
    if !out.status.success() {
        anyhow::bail!(
            "duckdb failed to read {:?}: {}",
            file,
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }

    // Parse the canonical CSV duckdb emitted. It is well-formed (quoted where
    // needed, comma-delimited, single header row), so the csv crate reads it
    // back losslessly.
    let mut reader = csv::ReaderBuilder::new().from_reader(out.stdout.as_slice());

    let mut headers: Vec<String> = reader.headers()?.iter().map(|h| h.to_string()).collect();
    // Drop the row marker appended to the query; it is always the last column.
    headers.pop();
    let n_cols = headers.len();
    eprintln!("Found {} columns: {:?}", n_cols, headers);

    let mut columns: Vec<Vec<String>> = vec![Vec::new(); n_cols];
    let mut row_count = 0;

    for result in reader.records() {
        let record = result?;
        row_count += 1;
        for (i, field) in record.iter().enumerate() {
            if i < n_cols {
                let trimmed = field.trim();
                if !is_missing(trimmed) {
                    columns[i].push(trimmed.to_string());
                }
            }
        }
    }

    Ok((headers, columns, row_count))
}

/// Extract the leaf component from a JSON path for use as header hint.
/// "users[].address.city" → "city"
/// "users[]" → "users"
/// "email" → "email"
pub(crate) fn path_leaf(path: &str) -> String {
    // Remove trailing [] brackets
    let clean = path.trim_end_matches("[]");
    // Take the last component after dot
    if let Some(pos) = clean.rfind('.') {
        clean[pos + 1..].to_string()
    } else {
        clean.to_string()
    }
}

/// Reconstruct a nested JSON schema from flat path profiles.
/// Converts flat paths like "users[].address.city" into nested structure.
pub(crate) fn reconstruct_json_schema(
    profiles: &[(String, String, Option<String>, f32)],
) -> serde_json::Value {
    let mut root = serde_json::Map::new();

    for (name, label, broad_type, confidence) in profiles {
        if label == "unknown" {
            continue;
        }

        let type_info = {
            let mut obj = serde_json::Map::new();
            obj.insert("type".to_string(), json!(label));
            if let Some(bt) = broad_type {
                obj.insert("broad_type".to_string(), json!(bt));
            }
            obj.insert(
                "confidence".to_string(),
                json!(format!("{:.1}%", confidence * 100.0)),
            );
            serde_json::Value::Object(obj)
        };

        insert_path(&mut root, name, type_info);
    }

    serde_json::Value::Object(root)
}

/// Insert a type_info value at a nested path within a JSON map.
/// Handles both dot notation (a.b) and array notation (a[]).
pub(crate) fn insert_path(
    root: &mut serde_json::Map<String, serde_json::Value>,
    path: &str,
    value: serde_json::Value,
) {
    let parts: Vec<&str> = path.split('.').collect();

    if parts.len() == 1 {
        let key = parts[0];
        if let Some(name) = key.strip_suffix("[]") {
            let entry = root
                .entry(name.to_string())
                .or_insert_with(|| json!({"_array": true}));
            if let serde_json::Value::Object(obj) = entry {
                obj.insert("_items".to_string(), value);
            }
        } else {
            root.insert(key.to_string(), value);
        }
        return;
    }

    let key = parts[0];
    let rest = parts[1..].join(".");

    if let Some(name) = key.strip_suffix("[]") {
        let entry = root
            .entry(name.to_string())
            .or_insert_with(|| json!({"_array": true}));
        if let serde_json::Value::Object(obj) = entry {
            obj.insert("_array".to_string(), json!(true));
            let items = obj
                .entry("_items".to_string())
                .or_insert_with(|| serde_json::Value::Object(serde_json::Map::new()));
            if let serde_json::Value::Object(items_map) = items {
                insert_path(items_map, &rest, value);
            }
        }
    } else {
        let entry = root
            .entry(key.to_string())
            .or_insert_with(|| serde_json::Value::Object(serde_json::Map::new()));
        if let serde_json::Value::Object(obj) = entry {
            insert_path(obj, &rest, value);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cols(names: &[&str]) -> Vec<(String, String)> {
        names
            .iter()
            .map(|n| (n.to_string(), "VARCHAR".to_string()))
            .collect()
    }

    // The call as duckdb 2.0.1 renders it, with `path` and `names` written raw.
    fn rendered(path: &str, names: &[&str]) -> String {
        let fields: Vec<String> = names.iter().map(|n| format!("'{n}': 'VARCHAR'")).collect();
        format!(
            "read_csv('{path}', auto_detect=false, delim=',', quote='\"', escape='', \
             skip=0, header=true, columns={{{}}}, all_varchar=true)",
            fields.join(", ")
        )
    }

    #[test]
    fn escape_leaves_a_call_without_quotes_unchanged() {
        let call = rendered("q.csv", &["a", "b"]);
        assert_eq!(
            escape_rendered_call(&call, "q.csv", &cols(&["a", "b"])),
            Some(call)
        );
    }

    #[test]
    fn escape_doubles_quotes_in_column_names() {
        let names = ["it's", "b", "c': 'X"];
        let call = rendered("q.csv", &names);
        let fixed = escape_rendered_call(&call, "q.csv", &cols(&names)).unwrap();
        assert_eq!(
            fixed,
            "read_csv('q.csv', auto_detect=false, delim=',', quote='\"', escape='', \
             skip=0, header=true, columns={'it''s': 'VARCHAR', 'b': 'VARCHAR', \
             'c'': ''X': 'VARCHAR'}, all_varchar=true)"
        );
    }

    #[test]
    fn escape_doubles_quotes_in_the_path() {
        let call = rendered("o'brien.csv", &["a"]);
        let fixed = escape_rendered_call(&call, "o'brien.csv", &cols(&["a"])).unwrap();
        assert!(fixed.starts_with("read_csv('o''brien.csv', auto_detect=false"));
        assert!(fixed.contains("columns={'a': 'VARCHAR'}"));
    }

    #[test]
    fn escape_doubles_quotes_in_path_and_names_together() {
        let call = rendered("it's/o'q.csv", &["it's"]);
        let fixed = escape_rendered_call(&call, "it's/o'q.csv", &cols(&["it's"])).unwrap();
        assert!(fixed.starts_with("read_csv('it''s/o''q.csv', "));
        assert!(fixed.contains("columns={'it''s': 'VARCHAR'}"));
    }

    #[test]
    fn escape_refuses_a_rendering_it_cannot_find() {
        // A quote needs escaping, but the struct is not where duckdb puts it.
        let call = rendered("q.csv", &["it's"]);
        assert_eq!(
            escape_rendered_call(&call, "q.csv", &cols(&["it's", "b"])),
            None,
            "a columns struct that does not match is not silently passed through"
        );
        assert_eq!(
            escape_rendered_call(&call, "other.csv", &cols(&["it's"])),
            None,
            "a path that does not match is not silently passed through"
        );
    }

    #[test]
    fn sniff_survives_quotes_in_header_and_path() {
        let available = std::process::Command::new("duckdb")
            .arg("--version")
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false);
        if !available {
            eprintln!("duckdb not on PATH — skipping sniff test");
            return;
        }
        // Without the escaping every sniff is refused and the read falls back
        // to unpinned auto-detection, which reads these files the same way:
        // only the sniff itself can tell the two apart.
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("o'brien.csv");
        std::fs::write(&path, "\"it's\",b\n1,2\n3,4\n").unwrap();
        for null_padding in [false, true] {
            let sniff = sniff_csv(&path, None, null_padding, false)
                .expect("duckdb's sniff of a quoted header and path is usable");
            assert_eq!(sniff.ncols, 2);
            assert!(sniff.call.contains("o''brien.csv"));
            assert!(sniff.call.contains("'it''s': 'VARCHAR'"));
        }
    }
}
