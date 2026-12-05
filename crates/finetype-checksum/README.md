# finetype-checksum

Check-digit validation for identifier types, as [FineType](https://github.com/meridian-online/finetype) runs it. Each scheme is a total `fn(&str) -> bool`: `true` when the value carries a valid check digit, `false` otherwise, including malformed input.

```rust
assert!(finetype_checksum::isin("US0378331005"));   // real check digit
assert!(!finetype_checksum::isin("US0378331009"));  // right shape, wrong digit

let verify = finetype_checksum::resolve("iban").unwrap();
assert!(verify("GB82WEST12345698765432"));

assert_eq!(finetype_checksum::scheme_for_label("identity.commerce.upc"), Some("gs1"));
```

Schemes: `aba`, `abn`, `cas`, `cusip`, `dea`, `figi`, `gs1`, `iban`, `isbn`, `isin`, `iso6346`, `issn`, `lei`, `luhn`, `npi`, `orcid`, `sedol`.

The crate has no dependencies and builds for `wasm32-unknown-unknown`. `finetype-core` re-exports it as `finetype_core::checksum`; `finetype-checksum-wasm` wraps it for JavaScript.
