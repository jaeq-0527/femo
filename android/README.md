# FEMO for Android

Kotlin + Jetpack Compose app on top of the same Rust engine as the Windows app
(`crates/femo-core`), reached through `crates/femo-ffi` (UniFFI).

- Folders are picked with Android's folder picker (Storage Access Framework).
  No storage permissions; FEMO only sees the folders you pick.
- `SafTree.kt` finds files and opens them; Rust does all reading, writing,
  backups and image work on the file descriptors it's given.
- Run logs live in the app's private storage and can be shared from the log viewer.

## Build

1. `bash android/build-rust.sh` (needs the Rust Android targets, `cargo-ndk` and
   `ANDROID_NDK_HOME`): builds `libfemo_ffi.so` for arm64-v8a and armeabi-v7a
   (ARM; every Android handheld) and generates the Kotlin bindings.
2. `gradle -p android assembleRelease`

GitHub Actions does both and uploads `FEMO.apk` (artifact `FEMO-android`).
