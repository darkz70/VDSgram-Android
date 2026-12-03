// WASI runner for rustc.wasm under Node.
//
// Node's native WASI import bindings segfault with this particular module, so
// every import is routed through a plain JS wrapper (which makes V8 use its
// generic JS-to-wasm call path instead). Set TRACE=1 to log every WASI call.
//
// usage: node rustc.js [--sysroot DIR] [--preopen NAME=DIR]... -- <rustc args...>
const fs = require('node:fs');
const path = require('node:path');
const { WASI } = require('node:wasi');

const argv = process.argv.slice(2);
let sysroot = path.resolve(__dirname, 'sysroot');
const preopens = { '/sysroot': sysroot, '/work': path.resolve(__dirname, 'work') };
const args = ['rustc'];
let i = 0;
for (; i < argv.length; i++) {
  const a = argv[i];
  if (a === '--') { i++; break; }
  if (a === '--sysroot') { sysroot = path.resolve(argv[++i]); preopens['/sysroot'] = sysroot; }
  else if (a === '--preopen') { const [n, d] = argv[++i].split('='); preopens[n] = path.resolve(d); }
  else { args.push(a); }
}
for (; i < argv.length; i++) args.push(argv[i]);

const wasi = new WASI({
  version: 'preview1',
  args,
  env: { ...process.env },
  preopens,
  returnOnExit: true,
});
const trace = !!process.env.TRACE;

(async () => {
  const mod = await WebAssembly.compile(fs.readFileSync(path.join(__dirname, 'rustc.wasm')));
  const imports = wasi.getImportObject();
  let n = 0;
  for (const [name, fn] of Object.entries(imports.wasi_snapshot_preview1)) {
    imports.wasi_snapshot_preview1[name] = function (...a) {
      if (trace) { n++; console.error(`[${n}] ${name}(${a.join(',')})`); }
      return fn.apply(this, a);
    };
  }
  const inst = await WebAssembly.instantiate(mod, imports);
  process.exit(wasi.start(inst));
})().catch((e) => { console.error('runner error:', e); process.exit(101); });
