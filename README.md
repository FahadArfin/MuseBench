<div align="center">

# MuseBench

**A native Windows workspace for Muse AI and Muse Code**

Keep project chats, agent activity, code review and creative tools in one window.

[Tour](#workspace-tour) · [Memory benchmarks](#memory-benchmarks) · [Development](#development) · [Privacy](https://github.com/FahadArfin/MuseBench/blob/b05c53e6cbc56cf7b24bb7d8138c8fee05ac7846/docs/native-privacy.md) · [License](#licensing)

</div>

![Creative Studio showing a gallery of image prompts, with a jellyfish image above the prompt composer](docs/readme/creative-studio.jpg)

**Creative Studio** · Pick an example, describe your idea and switch between images, video and 3D objects from the same composer.

## Workspace tour

<table>
<tr>
<td width="50%" valign="top">
<a href="docs/readme/agent-room.jpg"><img src="docs/readme/agent-room.jpg" alt="Agent Room with eight desks and the Motion agent’s activity panel"></a>
<strong>Agent Room</strong><br>
Select a desk to see an agent’s assignment and recent activity, or scan the team in list view.
</td>
<td width="50%" valign="top">
<a href="docs/readme/diff-review.jpg"><img src="docs/readme/diff-review.jpg" alt="A Rust diff with added and removed lines, review controls and a VS Code shortcut"></a>
<strong>Code review</strong><br>
Compare before and after, mark files reviewed and jump to VS Code without losing the conversation.
</td>
</tr>
<tr>
<td valign="top">
<a href="docs/readme/extensions.jpg"><img src="docs/readme/extensions.jpg" alt="Searchable extensions catalog with tabs for plugins, skills, connectors, MCP servers and hooks"></a>
<strong>Extensions</strong><br>
Search by task, then browse plugins, skills, connectors, MCP servers and hooks.
</td>
<td valign="top">
<a href="docs/readme/settings.jpg"><img src="docs/readme/settings.jpg" alt="Settings overview grouping workspace preferences, account and usage"></a>
<strong>Workspace settings</strong><br>
Set reasoning and approvals, configure voice and check subscription and API usage.
</td>
</tr>
</table>

Screenshots show the [native development preview](https://github.com/FahadArfin/MuseBench/tree/codex/muse-experience) with sample data. Select any screenshot to see it full size.

## Memory benchmarks

Windows 11 Pro · Ryzen 7 9800X3D · 32 GiB RAM · [Development build `b05c53e6`](https://github.com/FahadArfin/MuseBench/actions/runs/52228818442)

| Idle workspace | Working set | Private bytes |
|:---|---:|---:|
| New profile | **97.53 MiB** | **86.04 MiB** |
| Reopened profile | **97.55 MiB** | **86.04 MiB** |

These are medians from five launches per scenario, sampled five seconds after the main window appeared. **Working set** measures resident memory, including shared pages. **Private bytes** measure committed memory unique to the process. The two figures overlap.

The test covers `MuseBenchPilot.exe` at idle. WebView2 child processes, external tools and active workloads are outside the measurement.

<details>
<summary>Raw samples and reproduction steps</summary>

[Download the measurements](docs/readme/memory.csv) · [Inspect the benchmark script](https://github.com/FahadArfin/MuseBench/blob/b05c53e6cbc56cf7b24bb7d8138c8fee05ac7846/scripts/rust-migration/benchmark-native-startup.py)

Use Python 3 on Windows with the [matching source revision](https://github.com/FahadArfin/MuseBench/tree/b05c53e6cbc56cf7b24bb7d8138c8fee05ac7846) and an extracted standalone package. Set `$package` to the folder containing `manifest.json`.

```powershell
$package = 'C:\path\to\MuseBench'
$bench = 'scripts/rust-migration/benchmark-native-startup.py'
python $bench $package --runs 5 --idle-seconds 5
python $bench $package --runs 5 --idle-seconds 5 --returning
```

Each scenario excludes one warm-up. Each reopen test creates a new disposable profile, closes it and measures the next launch. The build used Rust 1.101.0 with optimization level 0. Results vary with hardware, build settings and workload.

Executable SHA-256 · `fd32ddbec1e9f7c31ac04e1f812555060c2515ce354d4dcbf194755b6ae98d05`

</details>

## Development

MuseBench is an independent Windows client built with Rust, GPUI and WebView2. Install Muse Code separately. Voice dictation uses a dedicated Meta API key under **Settings → Voice** and bills separately from Muse Code.

> [!IMPORTANT]
> Use a package explicitly labeled **native**. Older [Electron releases](https://github.com/FahadArfin/MuseBench-Electron) use a separate updater. The archived Electron source is at `ec5dd1a6`.

### Check the native workspace

Use Windows x64, Visual Studio C++ Build Tools with the Windows SDK, and rustup. The workspace pins its Rust toolchain in [rust-toolchain.toml](rust/rust-toolchain.toml). Run from the repository root in PowerShell.

```powershell
Set-Location rust
$env:CARGO_INCREMENTAL = "0"
cargo check --locked -p musebench-desktop --features standalone
cargo test --locked -p musebench-platform --lib muse_live
```

The standalone feature selects the native application. A bare Cargo executable is a build intermediate. Normal startup requires a validated package manifest and supporting resources. The [packaging tools](scripts/package-rust-native-only.mjs) require build and license evidence. This commit does not certify a release.

### Source map

- [Desktop](rust/crates/musebench-desktop) contains the GPUI shell, chats, composer, workspace tools and settings.
- [Platform](rust/crates/musebench-platform) handles Windows integration, profiles, media, storage and CLI processes.
- [Core](rust/crates/musebench-core), [bridge](rust/crates/musebench-bridge) and [public web](rust/crates/musebench-public-web) implement shared logic, protocol handling and web access.
- The remaining JavaScript, fixtures and assets support native builds, document rendering and compatibility checks. The Electron application and its release workflow live in the archive.

Use disposable profiles for development and keep credentials outside the repository. [Read the code signing policy](https://github.com/FahadArfin/MuseBench/blob/b05c53e6cbc56cf7b24bb7d8138c8fee05ac7846/docs/native-signing.md).

## Licensing

Original MuseBench source is covered by the [MIT license](LICENSE). Vendored libraries, fonts, icons and other third-party materials retain their own notices and licenses. See [license scope](LICENSE-SCOPE.md).
