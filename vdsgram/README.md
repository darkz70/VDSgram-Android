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
| `vdsgram-cli` | the terminal client, built on `vdsgram-ui` and `vdsgram-android` |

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

## The terminal client

`vdsgram-cli` is the same interface in a terminal: the state and the text renderer of
`vdsgram-ui`, the runtime and the client of `vdsgram-android`. It needs `api_id` and `api_hash`
from <https://my.telegram.org>.

```sh
cd vdsgram
cargo build --release -p vdsgram-cli   # or: cargo install --path crates/vdsgram-cli

export VDSGRAM_API_ID=12345
export VDSGRAM_API_HASH=0123456789abcdef0123456789abcdef

vdsgram auth                    # phone number, code, and a name for a new account
vdsgram chats                   # the chat list
vdsgram history u123            # the messages of a chat
vdsgram send u123 hello there   # send a message
vdsgram read u123               # mark a chat as read
vdsgram                         # an interactive session; `help` lists its commands
```

Peers are written as `u123` (a user), `c123` (a basic group) or `ch123` (a channel). The auth keys
are kept in `~/.vdsgram` (`--data-dir` moves them), so signing in happens once. `vdsgram help`
lists every option; `COLUMNS` sets the width of the screen, and colours are used when the output
is a terminal (`--color` and `--no-color` override that).

### Experimental grammers CLI

The `tg` commands use the new Rust Telegram backend and a **separate** SQLite
session (`~/.vdsgram/grammers.session`, or under `--data-dir`). They do not
reuse the legacy session. Only run one client
using that session at a time. The session file grants account access: keep it
private and never share it.

```sh
vdsgram check                  # connectivity only; no sign-in
vdsgram tg auth                # interactive sign-in, including 2FA
vdsgram tg chats               # private and basic group dialogs
vdsgram tg history u123        # recent messages; does not mark them read
vdsgram tg send u123 hello     # send a text message
vdsgram tg watch               # show live messages; Ctrl-C stops it
vdsgram tg repl                # interactive commands and live updates
vdsgram tg read u123           # explicitly mark a conversation read
vdsgram tg logout              # confirm, revoke and remove this session
```

The login code and 2FA password are entered without terminal echo. New Telegram
accounts must first be registered using an official Telegram app. Test with a
separate number: new application credentials can trigger account restrictions.
These commands have not yet been verified against a signed-in account. Live
updates are not a durable history; after a resync warning, reload the chat list
and history. Broadcast channels, supergroups, media transfer, `--test`, and
`--dc` are not supported by these commands yet. The other commands and Android
still use the previous backend.

### Experimental Android grammers bridge

The JNI bridge can opt into the unfinished grammers backend by supplying
`"backend":"grammers"` and an app-private `data_dir` in `nativeOpen`'s JSON
configuration. It uses `grammers.session` in that directory, separately from
legacy credentials. Do not open the same session from the CLI or another
process at the same time. Test mode and custom datacenters are rejected.

This is not yet the app's default and has not been tested with an authenticated
account or on a device. It supports login (including two-step verification),
dialogs, text history/sending, read receipts and basic updates. Supergroups, logout and server-confirmed deletion are supported in the
experimental bridge. Broadcast channels remain unavailable until sponsored
messages are implemented; media is a placeholder. After logout close and
reopen the native session before signing in again. A send timeout has an uncertain result: check the chat before
retrying. Start with a separate test account; unofficial clients can put an
account at risk. The CI ARM64 build produces the JNI library, not an APK. In GitHub, open
**Actions → CI → a successful run → Artifacts** and download
`vdsgram-android-arm64-jni`. It contains `arm64-v8a/libvdsgram.so`; this is
not a standalone application and does not automatically replace the Android
app's existing UI or backend. Run CI manually using **Run workflow** on this
branch if needed.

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
