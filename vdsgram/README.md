# VDSgram

A Telegram client written in Rust, independent of any platform, with a bridge for the Android app.

The workspace has no third-party crates. Everything from AES to the JSON codec is in here, so it
builds with a plain Rust toolchain and nothing else.

## Crates

| Crate | What it does |
| --- | --- |
| `vdsgram-crypto` | AES-256-IGE, SHA-1, SHA-256, CRC-32, RSA, big integers, random numbers |
| `vdsgram-tl` | TL serialization: the wire format of Telegram objects |
| `vdsgram-tlgen` | the generator that turns the schema into `vdsgram-api` |
| `vdsgram-api` | the generated Telegram API, layer 235 |
| `vdsgram-mtproto` | MTProto 2.0: key exchange, sessions, message encryption |
| `vdsgram-client` | the client: transports, key exchange, requests, typed calls, updates |
| `vdsgram-ui` | the interface: state, view tree, JSON protocol, text renderer |
| `vdsgram-preview` | an HTML preview of the interface with demo data |
| `vdsgram-android` | the JNI bridge of the Android app |

## Building and testing

Rust 1.75 or newer is enough.

```sh
cd vdsgram
cargo build --workspace
cargo test --workspace
```

The generated code of `vdsgram-api` is checked in. It is regenerated from the schema with

```sh
cargo run -p vdsgram-tlgen -- schema/telegram_api.tl crates/vdsgram-api/src/generated
```

## The preview

`vdsgram-preview` draws the interface without a network: a small demo backend answers the actions.

```sh
cargo run -p vdsgram-preview -- serve --port 8080
```

Then open <http://localhost:8080>. The actions that are sent are kept in `preview-actions.log`
(`--actions FILE` moves it), so the page survives a restart.

The other two commands print one screen and exit:

```sh
cargo run -p vdsgram-preview -- html --screen chat --dark > chat.html
cargo run -p vdsgram-preview -- text --screen chats --width 80
```

## The Android app

`vdsgram-android` is built as `libvdsgram.so` and is loaded by `org.vdsgram.bridge.VdsgramNative`
(in `TMessagesProj/src/main/java/org/vdsgram/bridge`).

```sh
rustup target add aarch64-linux-android armv7-linux-androideabi x86_64-linux-android
cargo install cargo-ndk
vdsgram/tools/build-android.sh
```

The script puts the libraries into `TMessagesProj/jniLibs/<abi>/`, where Gradle picks them up; the
rest of the app is built as usual. Without `cargo-ndk`, set `ANDROID_NDK_HOME` and the script uses
the linkers of the NDK itself.

The Java side:

```java
Vdsgram vdsgram = new Vdsgram(configJson, listener);
vdsgram.start();                  // a thread waits for changes
vdsgram.send(actionJson);         // what the user did
String viewJson = vdsgram.view(); // the screen, as a tree of nodes
vdsgram.close();
```

`configJson` needs `api_id` and `api_hash` from <https://my.telegram.org>; `data_dir` is where the
auth keys are kept and should be a private directory of the app.

## The sandbox

When there is no Rust toolchain, `tools/sandbox/check.py` drives a WASI build of `rustc` and zig's
`wasm-ld` to type-check and run the tests of a crate:

```sh
python3 vdsgram/tools/sandbox/check.py check vdsgram-ui
python3 vdsgram/tools/sandbox/check.py test vdsgram-ui
```

It expects `rustc.wasm`, `sysroot/`, `rustc.js` and `run.js` in `$VDSGRAM_SANDBOX` (default
`/tmp/probe`), zig in `$ZIG` and Node.js. The first two come from the npm package
`@code-playpad/toolchain-for-rust` (`rustc.wasm.gz` and `sysroot.tar.gz`), zig from the `ziglang`
wheel on PyPI; the Node wrappers and the driver are in `tools/sandbox`.
