# MuseBench snapshot paste patch

The local source comes from the crates.io gpui-base 0.9.0 tarball with SHA-256 cff6377e30f0c857681662e7edc7286bf30f5606033390401b0706d7bd930833. The upstream Apache 2.0 license is included. Cargo.lock and Cargo.toml.orig from the dependency archive were omitted.

MuseBench adds Selections cloning in src/input/base/cursor.rs and paste_snapshot_bounded in src/input/base/state.rs. The method projects the UTF-16 length of a multiline paste, then applies a previously captured string through the component's original paste machinery. Other input controls keep the upstream clipboard path. The read-only has_multiple_selections method lets the composer defer menu shortcuts when multiple carets are active.

MuseBench also adds bounded selection_ranges_bounded and restore_selection_ranges_bounded in src/input/base/state.rs for interrupted multiline composer recovery. The snapshot keeps the active selection first, all secondary UTF-8 byte ranges and their directions. Restore rejects invalid, overlapping or out-of-range selections, token/character/CRLF boundary violations, oversized sets and marked IME text before changing selection state. The application checks its exact input, saved chat, scope and unchanged text before calling the restore API. This path changes selection state without editing text or committing an undoable text operation.
