# MuseBench parser macros

MuseBench supplies this private crate for the macro imports in its locked
HTML, XML and UTF-8 libraries. Cargo requires the package name `mac` to
satisfy their existing dependency declarations. The local path and version
`0.1.2+musebench.1` identify this implementation in the build.

The implementation was written from the callers in html5ever, xml5ever,
tendril and futf. It covers only the forms used by this dependency graph.
The bundled MIT license applies to this MuseBench code. The upstream
`mac 0.1.1` archive and its unresolved notice belong to earlier builds.

### Checking the consumers

The Windows graph resolves futf 0.1.5, tendril 0.4.3, html5ever 0.27.0 and
xml5ever 0.18.1 through GPUI. Wry also resolves html5ever 0.29.1 on other
targets. The independent test fixture runs the actual parsers from both
graphs on the host. Its dependency declarations do not enter the app build.
From the repository root, seed the fixture with the production lock before
running the tests. Cargo writes its reduced lock alongside the fixture.

```powershell
Copy-Item rust/Cargo.lock test/fixtures/rust-parser-compat/Cargo.lock
cargo +1.101.0 test --offline --manifest-path test/fixtures/rust-parser-compat/Cargo.toml
cargo +1.101.0 tree --offline --locked --manifest-path rust/Cargo.toml --target all -i mac
```
