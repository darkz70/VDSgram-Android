// Generic WASI preview1 runner under Node (imports are wrapped in JS to work
// around a V8 crash with the raw Node WASI import bindings).
// usage: node run.js <file.wasm> [args...]
const fs = require('node:fs');
const path = require('node:path');
const { WASI } = require('node:wasi');

const [file, ...rest] = process.argv.slice(2);
if (!file) { console.error('usage: node run.js <file.wasm> [args...]'); process.exit(2); }
const wasi = new WASI({
  version: 'preview1',
  args: [path.basename(file), ...rest],
  env: { ...process.env },
  preopens: { '/work': path.resolve(__dirname, 'work') },
  returnOnExit: true,
});
(async () => {
  const mod = await WebAssembly.compile(fs.readFileSync(file));
  const imports = wasi.getImportObject();
  for (const [name, fn] of Object.entries(imports.wasi_snapshot_preview1)) {
    imports.wasi_snapshot_preview1[name] = function (...a) { return fn.apply(this, a); };
  }
  const inst = await WebAssembly.instantiate(mod, imports);
  process.exit(wasi.start(inst));
})().catch((e) => { console.error('runner error:', e); process.exit(101); });
