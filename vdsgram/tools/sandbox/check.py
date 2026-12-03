#!/usr/bin/env python3
"""Sandbox build driver for the VDSgram workspace.

There is no cargo in this sandbox, so this script drives rustc.wasm (a WASI
build of rustc 1.99.1) directly, in dependency order, and links + runs the
unit tests with zig's wasm-ld and Node's WASI.

The toolchain lives in $VDSGRAM_SANDBOX (default /tmp/probe):
  rustc.wasm, rustc.js, run.js, sysroot/, work/ (with a `vdsgram` symlink to
  this workspace's `vdsgram` directory).

usage:
  check.py check <crate> [<crate> ...]     type-check crates (metadata only)
  check.py test  <crate> [<crate> ...]     build and run unit tests
  check.py gen   <crate> <args...>         build the crate's binary and run it
"""
import os
import shutil
import subprocess
import sys
import glob

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.abspath(os.path.join(HERE, '..', '..'))
PROBE = os.environ.get('VDSGRAM_SANDBOX', '/tmp/probe')
OUT = f'{PROBE}/work/out'
OBJ = f'{PROBE}/work/obj'
ZIG = os.environ.get('ZIG', '/tmp/zigenv/site/ziglang/zig')
SYSLIB = f'{PROBE}/sysroot/lib/rustlib/wasm32-wasip1/lib'

# crate -> (path relative to ROOT, [dependency crate names])
CRATES = {
    'vdsgram-crypto': ('crates/vdsgram-crypto', []),
    'vdsgram-tl': ('crates/vdsgram-tl', ['vdsgram-crypto']),
    'vdsgram-tlgen': ('crates/vdsgram-tlgen', ['vdsgram-crypto']),
    'vdsgram-api': ('crates/vdsgram-api', ['vdsgram-tl']),
    'vdsgram-mtproto': ('crates/vdsgram-mtproto', ['vdsgram-crypto', 'vdsgram-tl']),
    'vdsgram-client': ('crates/vdsgram-client', ['vdsgram-crypto', 'vdsgram-tl', 'vdsgram-mtproto', 'vdsgram-api']),
    'vdsgram-ui': ('crates/vdsgram-ui', []),
    'vdsgram-android': ('crates/vdsgram-android', ['vdsgram-crypto', 'vdsgram-tl', 'vdsgram-mtproto', 'vdsgram-api', 'vdsgram-client', 'vdsgram-ui']),
    'vdsgram-cli': ('crates/vdsgram-cli', ['vdsgram-crypto', 'vdsgram-tl', 'vdsgram-mtproto', 'vdsgram-api', 'vdsgram-client', 'vdsgram-ui', 'vdsgram-android']),
    'vdsgram-preview': ('crates/vdsgram-preview', ['vdsgram-ui']),
}


def clean(text):
    lines = []
    for line in text.splitlines():
        if line.startswith('[') or 'ExperimentalWarning' in line or 'trace-warnings' in line:
            continue
        lines.append(line)
    return '\n'.join(lines)


def run_rustc(args, crate, timeout=3600):
    cmd = ['node', f'{PROBE}/rustc.js', '--', '--sysroot', '/sysroot'] + args
    env = dict(os.environ)
    env['OUT_DIR'] = '/work/out'
    env['CARGO_PKG_VERSION'] = '0.1.0'
    env['CARGO_PKG_NAME'] = crate
    env['CARGO_MANIFEST_DIR'] = f'/work/vdsgram/{CRATES[crate][0]}'
    env['CARGO_CRATE_NAME'] = crate.replace('-', '_')
    r = subprocess.run(cmd, capture_output=True, text=True, timeout=timeout, env=env)
    return r.returncode, clean(r.stdout + r.stderr)


def extern_args(crate, kind):
    _, deps = CRATES[crate]
    out = []
    for d in deps:
        name = d.replace('-', '_')
        out += ['--extern', f'{name}=/work/out/lib{name}.{kind}']
    return out


def src_path(crate):
    rel, _ = CRATES[crate]
    return f'/work/vdsgram/{rel}/src/lib.rs'


def order(crates):
    seen, out = set(), []

    def visit(c):
        if c in seen:
            return
        seen.add(c)
        for d in CRATES[c][1]:
            visit(d)
        out.append(c)

    for c in crates:
        visit(c)
    return out


def check(crate):
    name = crate.replace('-', '_')
    os.makedirs(OUT, exist_ok=True)
    args = ['--edition', '2021', '--crate-type', 'lib', '--crate-name', name, '-L', '/work/out',
            '--emit=metadata', '-o', f'/work/out/lib{name}.rmeta', src_path(crate)]
    args += extern_args(crate, 'rmeta')
    code, out = run_rustc(args, crate)
    status = 'ok' if code == 0 else f'FAIL({code})'
    print(f'[check] {crate}: {status}')
    if out.strip():
        print(out)
    return code == 0


def build_rlib(crate):
    name = crate.replace('-', '_')
    os.makedirs(OUT, exist_ok=True)
    args = ['--edition', '2021', '--crate-type', 'lib', '--crate-name', name, '-L', '/work/out',
            '-C', 'opt-level=2', '--emit=link', '-o', f'/work/out/lib{name}.rlib', src_path(crate)]
    args += extern_args(crate, 'rlib')
    code, out = run_rustc(args, crate)
    if code != 0:
        print(f'[rlib] {crate}: FAIL({code})')
        print(out)
    return code == 0


def link(objs, rlibs, wasm, label):
    sys_rlibs = [p for p in sorted(glob.glob(f'{SYSLIB}/*.rlib')) if 'libpanic_unwind' not in p]
    # wasm-ld defaults to a 64 KiB stack, which is not enough for the deep
    # call chains and the large API objects of the client tests.
    cmd = [ZIG, 'wasm-ld', '--gc-sections', '-O0', '-z', 'stack-size=1048576', '-o', wasm] + objs
    cmd += ['--whole-archive'] + rlibs + sys_rlibs + ['--no-whole-archive']
    cmd += [f'{SYSLIB}/self-contained/crt1-command.o', f'{SYSLIB}/self-contained/libc.a']
    r = subprocess.run(cmd, capture_output=True, text=True)
    if r.returncode != 0:
        print(f'{label}: link FAIL')
        print(clean(r.stdout + r.stderr)[:4000])
        return False
    return True


def test(crate):
    name = crate.replace('-', '_')
    objdir = f'{OBJ}/{name}'
    shutil.rmtree(objdir, ignore_errors=True)
    os.makedirs(objdir, exist_ok=True)
    args = ['--edition', '2021', '--test', '--crate-name', name, '-L', '/work/out', '-C', 'opt-level=2',
            '--emit=obj', '--out-dir', f'/work/obj/{name}', src_path(crate)]
    args += extern_args(crate, 'rlib')
    code, out = run_rustc(args, crate)
    if code != 0:
        print(f'[test] {crate}: compile FAIL({code})')
        print(out)
        return False
    objs = sorted(glob.glob(f'{objdir}/*.o'))
    if not objs:
        print(f'[test] {crate}: no objects produced')
        return False
    deps = [f'{OUT}/lib{d.replace("-", "_")}.rlib' for d in CRATES[crate][1]]
    wasm = f'{objdir}/{name}_test.wasm'
    if not link(objs, deps, wasm, f'[test] {crate}'):
        return False
    # VDSGRAM_TEST_ARGS='rsa::tests --exact' limits the run to matching tests.
    extra = os.environ.get('VDSGRAM_TEST_ARGS', '').split()
    run = subprocess.run(['node', f'{PROBE}/run.js', wasm, '--nocapture', '--test-threads=1'] + extra,
                         capture_output=True, text=True, timeout=3600)
    output = clean(run.stdout + run.stderr)
    passed = run.returncode == 0
    summary = [l for l in output.splitlines() if l.startswith('test result')]
    print(f'[test] {crate}: {"ok" if passed else "FAIL"} {summary[-1] if summary else ""}')
    if not passed or os.environ.get('VERBOSE'):
        print(output[:12000])
    return passed


def build_bin(crate, main='src/main.rs'):
    name = crate.replace('-', '_')
    objdir = f'{OBJ}/{name}_bin'
    shutil.rmtree(objdir, ignore_errors=True)
    os.makedirs(objdir, exist_ok=True)
    args = ['--edition', '2021', '--crate-type', 'bin', '--crate-name', f'{name}_bin', '-C', 'opt-level=2',
            '--emit=obj', '--out-dir', f'/work/obj/{name}_bin', f'/work/vdsgram/{CRATES[crate][0]}/{main}',
            '-L', '/work/out', '--extern', f'{name}=/work/out/lib{name}.rlib']
    args += extern_args(crate, 'rlib')
    code, out = run_rustc(args, crate)
    if code != 0:
        print(f'[bin] {crate}: compile FAIL({code})')
        print(out)
        return None
    objs = sorted(glob.glob(f'{objdir}/*.o'))
    if not objs:
        print(f'[bin] {crate}: no objects produced')
        return None
    rlibs = [f'{OUT}/lib{name}.rlib'] + [f'{OUT}/lib{d.replace("-", "_")}.rlib' for d in CRATES[crate][1]]
    wasm = f'{objdir}/{name}_bin.wasm'
    if not link(objs, rlibs, wasm, f'[bin] {crate}'):
        return None
    return wasm


def gen(crate, args):
    ok = True
    for c in order([crate]):
        ok &= build_rlib(c)
    if not ok:
        return False
    wasm = build_bin(crate)
    if not wasm:
        return False
    run = subprocess.run(['node', f'{PROBE}/run.js', wasm] + args, capture_output=True, text=True, timeout=3600)
    output = clean(run.stdout + run.stderr)
    print(f'[gen] {crate}: {"ok" if run.returncode == 0 else "FAIL"}')
    if output.strip():
        print(output[:12000])
    return run.returncode == 0


def main():
    if len(sys.argv) < 3 or sys.argv[1] not in ('check', 'test', 'gen'):
        print(__doc__)
        return 2
    mode = sys.argv[1]
    if mode == 'gen':
        return 0 if gen(sys.argv[2], sys.argv[3:]) else 1
    ok = True
    for c in order(sys.argv[2:]):
        if mode == 'check':
            ok &= check(c)
        else:
            for d in CRATES[c][1]:
                ok &= build_rlib(d)
            if ok:
                ok &= test(c)
    return 0 if ok else 1


if __name__ == '__main__':
    sys.exit(main())
