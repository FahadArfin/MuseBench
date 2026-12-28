# MuseBench

MuseBench is a native Windows workspace for Muse AI and Muse Code. The desktop app uses Rust, GPUI and WebView2. Muse Code is installed separately.

**This is the active Rust source tree.** The [Electron edition](https://github.com/FahadArfin/MuseBench-Electron) is archived at commit `ec5dd1a6`. Existing releases and updater assets on this repository belong to the Electron edition until a release explicitly identifies itself as native. This source transition does not replace an installed app.

[Code signing policy](docs/native-signing.md) | [Privacy and local data](docs/native-privacy.md)

## Check the native workspace

Use Windows x64, Visual Studio C++ Build Tools with the Windows SDK, and rustup. The workspace pins its Rust toolchain in [rust-toolchain.toml](rust/rust-toolchain.toml). Run from the repository root in PowerShell.

```powershell
Set-Location rust
$env:CARGO_INCREMENTAL = "0"
cargo check --locked -p musebench-desktop --features standalone
cargo test --locked -p musebench-platform --lib muse_live
```

The standalone feature selects the native application. A bare Cargo executable is a build intermediate. Normal startup requires a validated package manifest and supporting resources. The [packaging tools](scripts/package-rust-native-only.mjs) require build and license evidence. This commit does not certify a release.

## Source map

- [Desktop](rust/crates/musebench-desktop) contains the GPUI shell, chats, composer, workspace tools and settings.
- [Platform](rust/crates/musebench-platform) handles Windows integration, profiles, media, storage and CLI processes.
- [Core](rust/crates/musebench-core), [bridge](rust/crates/musebench-bridge) and [public web](rust/crates/musebench-public-web) implement shared logic, protocol handling and web access.
- The remaining JavaScript, fixtures and assets support native builds, document rendering and compatibility checks. The Electron application and its release workflow live in the archive.

Use disposable profiles for development. Keep credentials outside the repository. Voice dictation uses a dedicated Meta API key configured under Settings → Voice. It does not change the Muse Code payer.

## Licensing

Original MuseBench source is covered by the [MIT license](LICENSE). Vendored libraries, fonts, icons and other third-party materials retain their own notices and licenses. See [license scope](LICENSE-SCOPE.md).
