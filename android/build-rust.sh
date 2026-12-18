#!/usr/bin/env bash
# Builds the FEMO engine (Rust) for Android and generates its Kotlin bindings.
# Needs: Rust Android targets, cargo-ndk, and ANDROID_NDK_HOME. Run before Gradle.
set -euo pipefail
cd "$(dirname "$0")/.."

cargo ndk -t arm64-v8a -t armeabi-v7a \
    -o android/app/src/main/jniLibs build --release -p femo-ffi

# Bindings are read from an unstripped build for this computer (same interface).
cargo build -p femo-ffi --lib
case "$(uname -s)" in
    Darwin) lib=target/debug/libfemo_ffi.dylib ;;
    *) lib=target/debug/libfemo_ffi.so ;;
esac
cargo run -p femo-ffi --bin uniffi-bindgen -- generate \
    --library "$lib" --language kotlin --out-dir android/app/src/main/java --no-format
