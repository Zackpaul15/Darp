# Releases — which one do I download?

**Darp** releases are on [GitHub](https://github.com/Zackpaul15/Darp/releases). Tags look like `v1.3.1-darp.1`: the upstream version Darp is based on, then Darp's own release number.

Darp is a fork of [larpcity/larp](https://github.com/larpcity/larp). Upstream's releases (separate NVIDIA, AMD and Linux/Proton packages, `larp-vX.Y.Z-*.zip`) are a different package with a different layout; this guide covers Darp's only.

## Files in each release

| File | What it is |
|---|---|
| `Darp-<tag>-windows-x64.zip` | The whole ready-to-run package. Extract it to a clean folder (e.g. `C:\Darp`) |
| `SHA256SUMS.txt` | SHA-256 of the zip, of `Darp.exe` and of `bin/darp-core.exe` |

There is one Windows x64 package for every card. Darp is developed and tested on an AMD Radeon card; other cards are untested here.

The zip holds `Darp.exe` (the launcher), `Darp-Play.bat`, `darp-housekeeping.ps1`, `1-Select-Game-Folder.bat`, `controls.example.ini`, `README.md`, `LICENSE`, `bin\darp-core.exe` (the runtime), `bin\shader-replace\`, empty `bin\fsr\`, `bin\dlss\` and `bin\xess\` folders (each with a note on what to put there), empty `cache\`, `data\`, `logs\` and `mods\` folders, and `tools\` (the NVIDIA shader-heap and Defender helpers, `install-fsr.ps1`, `darp-benchmark.ps1`).

It holds **no game files** (you supply your own game folder), **no FSR, DLSS or XeSS libraries** (`Darp.exe` can install FSR; DLSS and XeSS you add yourself), and **no `bin\D3D12\`**, so it runs on Windows' own D3D12 runtime rather than a bundled Agility SDK.

## Updating without recompiling shaders

Extract the new zip to a *new* folder, then copy `cache\`, `data\` and `game-dir.txt` from the old folder into it. `data\` holds your saves and settings; `cache\` holds the compiled shaders and pipelines. Starting from an empty `cache\` forces a full shader recompile.

Since **v1.1.7 (PR #376)**, native Windows pipeline blobs are stored per adapter, driver version, and PIX mode (`cache\pipelines\blobs-windows-v1-<adapter>-<driver>-plain`), so driver updates automatically start a clean cache folder without colliding with older driver blobs. You can also relocate `cache\pipelines` to another drive with `LARP_PIPELINE_CACHE_DIR` or `pipeline_cache_dir` in `settings.ini` (**#512**).

Darp's release notes are GitHub's generated list of changes. Unlike upstream's, they do not yet say whether an update recompiles shaders; expect that the first launch after an update may compile again.

## Shader/pipeline cache label (for pull requests)

Each pull request states, in its template, what it does to the shader and pipeline cache. The labels are upstream's; Darp's release notes do not collect them yet:

| Label | Meaning |
|---|---|
| **NONE** | No shader/pipeline recompile. Drop-in `bin\darp-core.exe` update; cached CPU translations (`cache\shaders\`) and driver PSO blobs (`cache\pipelines\blobs-*`) stay valid, and any warm-manifest rebuild reuses those caches without re-translating DXIL or recompiling driver PSOs. |
| **PARTIAL** | Only affected shaders and/or pipelines invalidate and rebuild (for example, per-hash rule changes, scoped subsystem edits, replacement-shader updates, or localized pipeline/descriptor changes). Unaffected shaders in `cache\shaders\` and unaffected driver PSO blobs in `cache\pipelines\blobs-*` are reused. |
| **FULL** | Core shader-translator/optimizer code, global shader-cache settings (such as descriptor view-heap limits or `shader_cache::build()`), or global pipeline state/root-signature hashing changed, causing cached CPU translations (`cache\shaders\`) and/or all driver PSO blobs (`cache\pipelines\blobs-*`) to miss on first launch. Where translated DXIL bytes do not change, existing driver PSO blobs keyed by DXIL bytes are still reused. Keep your `cache\` folder — it is invalidated automatically, deleting it changes nothing. |

To choose the label:
- Check `git diff <prev-tag>..<tag> -- crates/larp-shader crates/larp-gpu/src/shader_cache.rs crates/larp-gpu/src/shader_replace.rs crates/larp-gpu/src/pipeline crates/larp-gpu/src/descriptor shaders`:
  - **NONE**: no runtime shader/pipeline code or cache-key inputs changed — including non-translator edits, runtime-only GPU/HLE/input changes, tests, a package version bump (not in the translator key since #3099), or edits strictly inside `larp_shader::aux_sources()` (`buffer_tests.rs`, `host.rs`, `validator.rs`, and `emit/rect.rs` when `rect_list_gs`'s emitted DXIL is unchanged).
  - **PARTIAL**: changes are confined to scoped subsystems (`larp_shader::scoped_sources()`), per-hash data tables (`emit/by_hash/*.rs`, `emit/sites/table.rs`), `emit/rect.rs` when `rect_list_gs`'s emitted DXIL changes (invalidating only rectangle-list PSO blobs while `cache\shaders\` stays valid), `shaders/replace/`, `shader_replace.rs`, or localized `pipeline/` / `descriptor/` changes that do not alter `shader_cache::build()` or every pipeline's blob key.
  - **FULL**: core translator/optimizer sources in `larp_shader::sources()`, `crates/larp-gpu/src/shader_cache.rs`, descriptor view-heap limits (`view_heap_limit()` / `view_title_limit()` in `crates/larp-gpu/src/descriptor/host.rs`), or global pipeline root-signature/state hashing affecting all `blobs-*` keys changed.

Re-translating is not the same as rebuilding pipelines: a pipeline is only rebuilt when its translated DXIL or its blob name changes (root signature, static sampler places, a blob-name generation). Compare the release's DXIL with the previous tag's (from a source build, `larp translate --jobs 1` with `LARP_EMIT_DUMP=<dir>`) and say how many pipelines rebuild; "0" when the DXIL is byte-identical and blob names are unchanged.

## Verifying a download

In PowerShell, compare `Get-FileHash .\Darp-<tag>-windows-x64.zip -Algorithm SHA256` with the zip's line in `SHA256SUMS.txt`. After extracting, `bin\darp-core.exe` and `Darp.exe` can be checked the same way. The first lines of `logs\play.log` also give the running program's SHA-256 (see [Troubleshooting](troubleshooting-and-crashes.md)).