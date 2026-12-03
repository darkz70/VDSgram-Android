#!/usr/bin/env bash
# Builds libvdsgram.so for the Android ABIs and puts it where Gradle looks for it.
#
#   vdsgram/tools/build-android.sh
#
# Environment:
#   ABIS             the ABIs to build (default: "arm64-v8a armeabi-v7a x86_64")
#   OUT              where the libraries go (default: TMessagesProj/jniLibs)
#   ANDROID_API      the Android API level to link against (default: 24)
#   ANDROID_NDK_HOME the NDK, when cargo-ndk is not installed
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
WORKSPACE="$ROOT/vdsgram"
OUT="${OUT:-$ROOT/TMessagesProj/jniLibs}"
ABIS="${ABIS:-arm64-v8a armeabi-v7a x86_64}"
API="${ANDROID_API:-24}"

if ! command -v cargo >/dev/null 2>&1; then
    echo "cargo is not installed: https://rustup.rs" >&2
    exit 1
fi

if cargo ndk --version >/dev/null 2>&1; then
    # cargo-ndk knows the NDK and the linkers of every target.
    targets=()
    for abi in $ABIS; do
        targets+=(-t "$abi")
    done
    (cd "$WORKSPACE" && cargo ndk "${targets[@]}" -o "$OUT" build --release -p vdsgram-android)
    exit 0
fi

# Without cargo-ndk every target needs its linker by hand.
NDK="${ANDROID_NDK_HOME:-${ANDROID_NDK_ROOT:-}}"
if [ -z "$NDK" ] || [ ! -d "$NDK/toolchains/llvm/prebuilt" ]; then
    echo "install cargo-ndk (cargo install cargo-ndk) or set ANDROID_NDK_HOME" >&2
    exit 1
fi
HOST="$(ls "$NDK/toolchains/llvm/prebuilt" | head -1)"

for abi in $ABIS; do
    case "$abi" in
        arm64-v8a) target=aarch64-linux-android ;;
        armeabi-v7a) target=armv7-linux-androideabi ;;
        x86_64) target=x86_64-linux-android ;;
        x86) target=i686-linux-android ;;
        *) echo "unknown ABI: $abi" >&2; exit 1 ;;
    esac
    variable="CARGO_TARGET_$(echo "$target" | tr 'a-z-' 'A-Z_')_LINKER"
    linker="$NDK/toolchains/llvm/prebuilt/$HOST/bin/${target}${API}-clang"
    if [ ! -x "$linker" ]; then
        echo "no linker for $target at $linker" >&2
        exit 1
    fi
    rustup target add "$target" >/dev/null 2>&1 || true
    echo "building $target"
    (cd "$WORKSPACE" && env "$variable=$linker" cargo build --release -p vdsgram-android --target "$target")
    mkdir -p "$OUT/$abi"
    cp "$WORKSPACE/target/$target/release/libvdsgram.so" "$OUT/$abi/libvdsgram.so"
done

echo "libraries are in $OUT"
