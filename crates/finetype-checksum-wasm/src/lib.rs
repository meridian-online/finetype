//! FineType's check-digit verdicts for JavaScript.
//!
//! A thin `wasm-bindgen` wrapper over `finetype-checksum`, the code finetype
//! itself runs, so a page that shows whether a value's check digit holds gives
//! the same verdict finetype would. Build it with
//! `wasm-pack build crates/finetype-checksum-wasm --target web --release`.
//!
//! Every function answers `undefined` (Rust `None`) for a scheme or label it
//! does not know, so a caller can tell "no such scheme" apart from "the check
//! digit is wrong".

use wasm_bindgen::prelude::wasm_bindgen;

/// Whether `value` carries a valid check digit under `scheme` (`"isbn"`,
/// `"iban"`, `"luhn"`, …). `undefined` when the scheme is unknown.
#[wasm_bindgen]
pub fn verify(scheme: &str, value: &str) -> Option<bool> {
    finetype_checksum::resolve(scheme).map(|check| check(value))
}

/// Whether `value` carries a valid check digit for the scheme a taxonomy
/// label declares (`"identity.commerce.isbn"`). `undefined` when the label
/// declares no checksum.
#[wasm_bindgen(js_name = verifyLabel)]
pub fn verify_label(label: &str, value: &str) -> Option<bool> {
    finetype_checksum::checker_for_label(label).map(|check| check(value))
}

/// The scheme name a taxonomy label declares, or `undefined` when it declares
/// none.
#[wasm_bindgen(js_name = schemeForLabel)]
pub fn scheme_for_label(label: &str) -> Option<String> {
    finetype_checksum::scheme_for_label(label).map(str::to_owned)
}

/// Every scheme name `verify` knows, sorted.
#[wasm_bindgen]
pub fn schemes() -> Vec<String> {
    finetype_checksum::schemes().map(str::to_owned).collect()
}

/// Every taxonomy label that declares a checksum, sorted.
#[wasm_bindgen(js_name = checksumLabels)]
pub fn checksum_labels() -> Vec<String> {
    finetype_checksum::CHECKSUM_LABELS
        .iter()
        .map(|(label, _)| (*label).to_owned())
        .collect()
}

/// The finetype version this package was built from.
#[wasm_bindgen]
pub fn version() -> String {
    env!("CARGO_PKG_VERSION").to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn verify_tells_unknown_scheme_from_bad_digit() {
        assert_eq!(verify("isin", "US0378331005"), Some(true));
        assert_eq!(verify("isin", "US0378331009"), Some(false));
        assert_eq!(verify("not-a-scheme", "US0378331005"), None);
    }

    #[test]
    fn verify_label_follows_the_label_scheme() {
        assert_eq!(
            verify_label("identity.commerce.isbn", "9780306406157"),
            Some(true)
        );
        assert_eq!(
            verify_label("identity.commerce.isbn", "9780306406158"),
            Some(false)
        );
        assert_eq!(verify_label("representation.text.word", "anything"), None);
        assert_eq!(
            scheme_for_label("identity.commerce.upc").as_deref(),
            Some("gs1")
        );
    }

    #[test]
    fn lists_match_the_checksum_crate() {
        assert_eq!(schemes().len(), finetype_checksum::schemes().count());
        assert_eq!(
            checksum_labels().len(),
            finetype_checksum::CHECKSUM_LABELS.len()
        );
    }
}
