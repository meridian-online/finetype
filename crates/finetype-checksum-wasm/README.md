# finetype-checksum-wasm

FineType's check-digit verdicts for JavaScript. It wraps the same Rust code finetype runs (`finetype-checksum`), built to WebAssembly, so a page that shows whether a value's check digit holds gives the verdict finetype gives.

## Build

```bash
rustup target add wasm32-unknown-unknown
wasm-pack build crates/finetype-checksum-wasm --target web --release --out-dir <pkg>
node crates/finetype-checksum-wasm/tests/parity.mjs <pkg>   # every vector matches native
```

The output directory is a complete npm package (`package.json`, `.js`, `.d.ts`, `.wasm`). At 0.6.68 the `.wasm` is 37 KB, 14 KB gzipped. It is not published to npm yet; load it from the built directory or a vendored copy.

## Use

```js
import init, { verify, verifyLabel, schemeForLabel, schemes, checksumLabels } from "./pkg/finetype_checksum_wasm.js";
await init();

verify("isin", "US0378331005");                    // true
verify("isin", "US0378331009");                    // false: right shape, wrong check digit
verify("no-such-scheme", "1");                     // undefined
verifyLabel("identity.commerce.isbn", "9780306406157"); // true
schemeForLabel("identity.commerce.upc");           // "gs1"
```

`verify` and `verifyLabel` answer `undefined` for a scheme or label with no checksum, so a caller can tell "no such check" from "the check digit is wrong". They give a yes/no verdict only; they do not show the arithmetic.

## What holds it to finetype

`tests/vectors.json` lists every checksum label's taxonomy samples and each single-digit change to them, with the native verdict. `cargo test -p finetype-checksum-wasm` fails when the file differs from what the native code now says, and `tests/parity.mjs` fails when the built package disagrees with any vector. CI runs `cargo test` in its `Test` job and `tests/parity.mjs` in the `Checksum WebAssembly package` job. A site that keeps its own worked arithmetic can test that working against the same file.
