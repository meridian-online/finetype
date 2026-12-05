// Run the built WebAssembly package over tests/vectors.json and fail on any
// verdict that differs from finetype's native code.
//
//   wasm-pack build crates/finetype-checksum-wasm --target web --release --out-dir <pkg>
//   node crates/finetype-checksum-wasm/tests/parity.mjs <pkg>
import { readFile } from "node:fs/promises";
import { resolve, dirname } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const pkg = process.argv[2];
if (!pkg) {
  console.error("usage: node parity.mjs <wasm-pack output directory>");
  process.exit(2);
}
const here = dirname(fileURLToPath(import.meta.url));
const mod = await import(pathToFileURL(resolve(pkg, "finetype_checksum_wasm.js")).href);
mod.initSync({ module: await readFile(resolve(pkg, "finetype_checksum_wasm_bg.wasm")) });

const { vectors } = JSON.parse(await readFile(resolve(here, "vectors.json"), "utf8"));
const failures = [];
for (const v of vectors) {
  const byScheme = mod.verify(v.scheme, v.value);
  const byLabel = mod.verifyLabel(v.label, v.value);
  if (byScheme !== v.valid || byLabel !== v.valid || mod.schemeForLabel(v.label) !== v.scheme) {
    failures.push(`${v.label} ${JSON.stringify(v.value)}: native ${v.valid}, wasm verify ${byScheme}, verifyLabel ${byLabel}`);
  }
}
if (mod.verify("not-a-scheme", "0") !== undefined) failures.push("unknown scheme did not answer undefined");
if (mod.verifyLabel("representation.text.word", "0") !== undefined) failures.push("label without a checksum did not answer undefined");
const labels = new Set(vectors.map((v) => v.label));
if (mod.checksumLabels().length !== labels.size) failures.push(`checksumLabels() lists ${mod.checksumLabels().length}, vectors cover ${labels.size}`);

if (failures.length) {
  console.error(`${failures.length} of ${vectors.length} vectors differ:\n` + failures.slice(0, 20).join("\n"));
  process.exit(1);
}
console.log(`finetype-checksum-wasm ${mod.version()}: ${vectors.length} vectors across ${labels.size} labels match native verdicts.`);
