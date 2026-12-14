# Darp

[![License: GPL-3.0-or-later](https://img.shields.io/badge/license-GPL--3.0--or--later-blue.svg)](LICENSE)

**Darp** is a Windows D3D12 Xbox Series compatibility layer forked from **[LarpCity (`larpcity/larp`)](https://github.com/larpcity/larp)** (currently based on `v1.3.1-amd-rc.4`), focused on smooth AMD FSR 4.0 / DLSS frame-generation pacing, AVX2 stereo audio DSP, crash/hang diagnostics, and fast shader-cache iteration — with **zero new permanent environment switches**.

> **This repository contains no game files, code, or assets.** You must supply your own copy of the title. Darp is not affiliated with or endorsed by the title's developer or publisher.

---

## What's Added in Darp

1. **Dedicated High-Priority Present Queue + Async Compute FSR FG on AMD ACEs (`crates/larp-gpu/src/{host.rs,fsrfg.rs,dlssfg.rs}`):**
   - Moves non-Streamline swap-chain presentation onto a dedicated `D3D12_COMMAND_QUEUE_PRIORITY_HIGH` `DIRECT` queue and dispatches AMD FSR Frame Generation (`FFX_FRAMEGENERATION_ENABLE_ASYNC_WORKLOAD_SUPPORT`, `flags=0x9`) on a dedicated high-priority `COMPUTE` queue (AMD ACEs) overlapping with Frame `N+1` on graphics, synchronized across all 3 queues via GPU fences.
   - Measured on RX 9070 XT (`2560×1440`, FSR `4.1.2` Quality + FSR `4.0.2` 2x FG): cut steady-state on-screen `>10 ms` display judder (`MBDC_swing10`) from **`94.8% → 1.4%`** (**`67.7×` reduction**) with **`0.000%` steady-state `>50 ms` hitches**.
2. **AVX2+FMA Stereo & 512-Frame DSP Convolution Reverb (`crates/larp-hle/src/modules/dsp/`):**
   - Ported from **ReVIctory** (`GPL-3.0-or-later`) with single-pass capped IR decode (`≤ 6 s`), `STEREO_RESPONSE` planar contract enforcement, and NaN/Inf input sanitization. Benchmarks at **`0.119 ms/block`** (6 s stereo, 1024-frame on Ryzen 7 7800X3D).
3. **Crash, Panic & Hang `.dmp` Minidumps (`crates/larp-loader/src/{minidump.rs,crash.rs}`, `apps/larp/src/run.rs`):**
   - Ported from **ReVIctory** (`GPL-3.0-or-later`) via dynamically loaded System32 `dbghelp.dll` (`LOAD_LIBRARY_SEARCH_SYSTEM32`), writing `crashes.log` before dumping, skipping in-process dumps on `EXCEPTION_STACK_OVERFLOW`, non-blocking `try_lock`, panic dump cap (`2`/run), collision-free `tid+seq` `create_new` filenames, and automatic `logs\` resolution.
   - *Safety note:* `.dmp` files contain process memory and must **never** be committed to Git or uploaded to public issues.
4. **Opt-In Read-Only Sibling DXIL Pipeline Blob Fallback (`crates/larp-gpu/src/pipeline/blobs.rs`):**
   - Strictly opt-in via `<pipelines>/fallback-parent.txt` (off by default; live caches stay isolated and parent caches are never written to). Accepted hits copy into the candidate's own store for self-containment, cutting isolated candidate cold starts from ~15–25 min to **`~1.6 min`**.
5. **Zero-Config AMD Auto-Tuner (`crates/larp-hle/src/settings/autotune.rs`, `crates/larp-gpu/src/host.rs`):**
   - On first launch (only when `settings.ini` doesn't exist yet — never overwrites user edits), probes DXGI VRAM + primary display resolution + `bin\fsr\` DLLs and writes tuned AMD defaults: `2560×1440` + `frame_rate = 30` + FSR Quality + `2x` FG on 16 GB+ Radeon cards, `2560×1440` + FSR Balanced + `2x` FG on 12 GB cards, or `1920×1080` + `texture_detail = 1 level down` + FSR Balanced + `2x` FG on 8–10 GB cards *(unit-tested; 8–12 GB hardware telemetry welcome)*.
6. **Smart Memory & VRAM Guardrails (`crates/larp-gpu/src/{pipeline/make.rs,cardmem.rs}`):**
   - Caps concurrent DXIL pipeline compiler workers by live Windows available commit headroom (`ullAvailPageFile`) to help prevent compile-time OOMs on 16–32 GB PCs, and enables alias-pool VRAM sharing automatically on 8–12 GB GPUs (`SHARE_UNDER = 13 GiB`, `LARP_ALIAS_SHARE=0` to opt out; awaiting 12 GB hardware telemetry).
7. **Native Royal Purple GUI Launcher (`Darp.exe`), Unified F9 HUD & Community Benchmarking:**
   - Pure-Rust Royal Purple dark-glass launcher (`apps/darp-launcher/`) with DXGI GPU/VRAM detection, 1-click **Install FSR 4**, live **Cache Status**, **Zip Logs (Bug Report)**, **Check Updates**, automatic log/dump retention, and clean-exit rotating save backups — paired with a matching Royal Purple dark-glass **F9** performance HUD (`Mini` / `Medium` / `Full` with live frame-time graph, VRAM pool breakdown, CPU/GPU/RAM/Session telemetry) and `tools\darp-benchmark.ps1` for sanitized scorecards.
8. **Upstream AMD Fixes Backported:**
   - `v_rcp_f32` nearest-reciprocal rounding before rounding ops (`larpcity/larp#3251` by `aptenstudio`, fixes 4×4 SSR reflection blocks) and graphics-queue copy-fence wait before sparse tile unmaps (`larpcity/larp#3535` / `#2378`).
9. **Streaming, Barrier & Draw-Path Optimizations (Zero New Env Switches):**
   - **Lock-Free Parallel DirectStorage I/O (`crates/larp-hle/src/modules/dstorage.rs`):** Companion `FILE_FLAG_OVERLAPPED | FILE_FLAG_RANDOM_ACCESS` handles with per-worker manual-reset Win32 events so streaming threads bypass the kernel `FILE_OBJECT` lock (transparent `seek_read` fallback).
   - **AVX2 8-Lane BCPack Texture Decompression (`crates/larp-formats/src/bcpack/avx2.rs`):** Runtime-detected AVX2 rANS payload decoding with automatic scalar fallback.
   - **Order-Preserving Barrier & Draw-Path Fast Paths (`barriers.rs`, `draw.rs`, `amdgen.rs`):** Adjacent-identical `D3D12_GLOBAL_BARRIER` deduplication per `Barrier()` call, single `staged_record` seqlock read per descriptor table slot, and discrete AMD RDNA 1–4 PCI ID render-device logging.

---

## Quick Start (2 Steps)

Darp works **immediately out of the box** with zero extra downloads — and AMD users get **1-click FSR 4.0 / 3.1 installation** built right into the launcher.

1. **Download & Extract:**
   - Grab the latest `Darp-<version>-windows-x64.zip` from **[GitHub Releases](https://github.com/Zackpaul15/Darp/releases)** and extract it to a clean folder (e.g. `C:\Darp`).
   - *Folder layout:*
     ```text
     C:\Darp\
       Darp.exe             <- Double-click this to launch
       bin\darp-core.exe    <- Runtime + shader-replace\
       bin\fsr\             <- Filled automatically by the "Install FSR 4" button
       bin\dlss\            <- Optional (NVIDIA): drop nvngx_dlss.dll here
       cache\  data\  logs\ <- Created & managed automatically
       tools\               <- 1-click FSR installer, benchmark script & optional helpers
     ```

2. **Double-Click `C:\Darp\Darp.exe` & Play:**
   - *(Never run as Administrator.)*
   - Click **Browse** to select your unpacked game folder (`game_scarlett_master.exe` + `.rpf` files).
   - **AMD GPUs (1-Click FSR 4):** Click **`Install FSR 4`** once inside `Darp.exe` — it downloads and SHA-256-verifies AMD's official FidelityFX SDK `2.4.0` signed DLLs (**FSR 4.1.2 ML Upscaling + FSR 4.0.2 2x FG**, with automatic FSR `3.1.6` fallback on RX 6000/7000) directly into `bin\fsr\`. On first launch, Darp's Auto-Tuner automatically configures FSR + `2x` FG for your VRAM tier!
   - **NVIDIA GPUs (Optional):** Drop `nvngx_dlss.dll` / `nvngx_dlssg.dll` into `C:\Darp\bin\dlss\` and run `tools\2-Fix-NVIDIA-ShaderHeap-RunAsAdmin.bat` once as Administrator.
   - Click **`PLAY DARP`**. Wait for the one-time pipeline compile bar at the top of the window to reach 100% (~10–15 min once; every launch after is fast). Press **F10** in-game anytime to tweak settings (keeping `30` base + `2x` FG = `60 FPS` preserves authentic console physics while Darp's Async ACEs + `present_queue` keeps display pacing flat).
   - *(Prefer batch scripts? `Darp-Play.bat` is included right next to `Darp.exe`.)*

### Optional: Benchmark & Share Your Results
Run `.\tools\darp-benchmark.ps1 -DarpDir C:\Darp -Label my-run` to capture RAM/VRAM, `larp.log`, and PresentMon display-pacing metrics into a username-sanitized `BENCHMARK.md` scorecard. See our verified RX 9070 XT results in **[docs/benchmarks.md](docs/benchmarks.md)**.

### Building from Source (1 Command)
Requires Windows 10/11 x64, [Rust (`stable`)](https://rustup.rs), **Visual Studio 2022 C++ Build Tools** (*Desktop development with C++*), and the **Windows 10/11 SDK** (`dxc.exe`):
```powershell
git clone https://github.com/Zackpaul15/Darp.git
cd Darp
.\tools\build-darp.ps1 -OutDir C:\Darp
```
*(Pass `-RunTests` to run unit tests first. This produces the exact same ready-to-run `C:\Darp` folder as the GitHub Release ZIP.)*

---

## Built-In Features & Docs

- **Live In-Game Menu (`F10`):** Resolution, upscaler & scale, frame generation, HDR10 / exposure, controls editor, and 11-language UI localisation.
- **Inputs & Camera:** Direct 1:1 mouse camera, Raw Input, world-map mouse, first-person toggle (`F7`), keyboard driving, and native DualSense / DualShock 4 HID (USB & Bluetooth) with keycap/button prompts.
- **Diagnostics:** Royal Purple dark-glass perf overlay (`F9`: `Mini` / `Medium` / `Full`), moment marker (`F11`: log line + screenshot in `logs\marks\`), sanitized log packager (`Darp.exe` → **Zip Logs** or `bin\darp-core.exe zip-logs`), and crash/hang `.dmp` minidumps in `logs\`.

| Guide | What It Covers |
|---|---|
| **[Verified Benchmarks](docs/benchmarks.md)** | Measured RX 9070 XT PresentMon display pacing (`94.8% → 1.4%` judder), VRAM/RAM soaks, DSP & cache numbers |
| **[Setup & Quick Start](docs/setup-and-quickstart.md)** | Folder layout, `nv-profile`, VRAM presets, laptop iGPU fix, save migration, Streamline FG |
| **[Controls & Input](docs/controls-and-input.md)** | Mouse & keyboard, custom [`controls.example.ini`](docs/controls.example.ini), DualSense HID, `mods\` |
| **[CLI & Environment Variables](docs/environment-variables.md)** | Every `darp-core.exe` CLI command and `LARP_*` switch |
| **[Troubleshooting & Crashes](docs/troubleshooting-and-crashes.md)** | Common exit codes, AMD/NVIDIA driver fixes, VRAM tuning |
| **[FAQ](docs/faq.md)** | Architecture notes, RT/resolution defaults, common Q&A |

---

## Build History

Darp evolved through measured, telemetry-gated iterations on AMD Ryzen 7 7800X3D + Radeon RX 9070 XT (RDNA 4) hardware:

1. **The ReVIctory Era (Early Bring-Up & Telemetry):** Started by building and profiling **ReVIctory** (a fork of VIctory) with PresentMon + 2-second RAM/VRAM sampling — fighting `28–46 MB/frame` copy-up, `7–12 MB/frame` copy-back, `25.8 GiB` peak Working Set, and `46–52% >50 ms` hitches in heavy >8,000-draw city scenes, while proving out clean subsystems like `dbghelp` minidumps and AVX2 stereo DSP reverb.
2. **Head-to-Head Draw-Binned Pivot to Larp:** Ran a 59-minute matched Hardware RT comparison against `larpcity/larp` (`f2097561` + a 1,000,000-view AMD descriptor heap fix). Larp's event-driven architecture cut copy-up `100×` (`0.26 MB/frame`), copy-back to `0.00 MB/frame`, Working Set by `10+ GiB`, and >8k-draw `>50 ms` hitches **50–100×** (`46–52% → 0.55–0.91%`) — prompting a clean pivot to Larp as the primary base with ReVIctory kept as a frozen reference oracle.
3. **`v1.2.4-amd` Rebase (`15c6efc`):** Adopted upstream's RDNA 4 wave32 fixes, memory improvements, and water shader fixes — reaching **`0` dropped pipelines**, `0.063% >50 ms`, and cutting peak VRAM from `13.82 GiB` down to **`9.54 GiB`**.
4. **Harvesting ReVIctory's Best Subsystems + Fast Caching:** Ported and adversarially QC-hardened ReVIctory's crash/panic/hang `.dmp` minidumps and AVX2+FMA stereo/512-frame DSP convolution reverb (`0.119 ms/block`), then built an opt-in read-only sibling DXIL blob cache (`~1.6 min` cold starts vs 15–25 min).
5. **FSR 4.0, Dedicated Present Queue & Async Compute ACEs:** Brought up native FSR `4.1.2` ML upscaling + FSR `4.0.2` 2x Frame Generation on RDNA 4, isolated an on-screen `22.5 / 10.9 ms` display pacing split (`94.8%` `MBDC_swing10`) caused by `Kept` frames stalling behind Frame `N+1` on `queues[GRAPHICS]`, and solved it at the root with a dedicated high-priority D3D12 `present_queue` (`94.8% → 3.3%`) followed by Async Compute FSR FG on AMD ACEs (**`94.8% → 1.4%`**, a **`67.7×`** reduction in display judder with `0.000%` steady-state `>50 ms`).
6. **Standalone `Darp` Releases & Native GUI Launcher:** Packaged everything into **Darp** with a Zero-Config AMD Auto-Tuner, native Windows 11 dark-mode **`Darp.exe`** GUI launcher (auto VRAM preset + rotating save backups + log retention), upstream AMD fixes (PR #3251 SSR rounding & PR #3535 sparse-tile unmap wait), sanitized community benchmarking (`darp-benchmark.ps1`), and automated Windows x64 GitHub Releases.
7. **`v1.3.1-amd-rc.4` Rebase (`v1.3.1-darp.1`):** Moved to upstream's v1.3.1 AMD release candidate (379 upstream commits, reviewed by area), which brings `F10` rows for HDR, field of view, film grain, lens flares and vignette, a "Recommend settings" action, and an optional weather fix. On top of it Darp adds an `F11` marker (a log line plus a full-size screenshot of the moment), paints the `F10` menu off the present path (no more stalls while using the menu), offers Intel XeSS as an upscaler choice (bring your own `bin\xess\libxess.dll`), fixes the mip layout of thick 3D textures (clouds), and no longer loads an MFG Unlocker DLL found in its folder unless you ask for it.

8. **`v1.3.1-darp.2` (2026-12-14):** 37 review fixes in the GPU layer (STAB-005), the recording threads raised by default (PERF-008, about 1.5 ms a frame faster at the motel), the v3 launcher with a new background picture, and tools for measuring: the recorder self-test, the drive bench (off unless switched on) and stall stack snapshots (`LARP_HITCH_STACKS_MS`, off unless set).

---

## Credits & License

Darp stands on the shoulders of the upstream compatibility-layer community:

- **[LarpCity (`larpcity/larp`)](https://github.com/larpcity/larp)** (`GPL-3.0-or-later`) — upstream base (`v1.3.1-amd-rc.4`, `2554c23`) and community contributors for the core runtime, AMD RDNA fixes, hot-PSO residency, UI/HUDLess FG, and input stack.
- **ReVIctory** (`GPL-3.0-or-later`) — upstream source for the ported crash/hang minidump writer (`minidump.rs`) and AVX2+FMA stereo/512-frame DSP convolution reverb (`dsp/convolve.rs`).
- **CNF (`larp` commit `1c2a608`, `GPL-3.0-or-later`)** — original `larp` base.
- **[VIctory](https://github.com/Marvisak/VIctory)** by Marvisak and contributors (`GPL-3.0-or-later`).
- **[Darner](https://github.com/tyr0nsur/Darner)** and contributors (`GPL-3.0-or-later`) for DualSense HID, prompts, `nv-profile`, HDR10, exposure, AMD `amdxc64` workarounds, phone audio, and direct mouse camera.
- **[XCL](https://github.com/ivall/xcl)** by ivall and contributors (`GPL-2.0-only`) as behavioral reference.
- **Community Forks & AMD RDNA Contributors:** `@iceboerg00`, `@Bov3rs` (`larp-amd`), `@Zelbrad` (`VIda-LARP`), `@StormicK` / `@MrStuffnStuff` (`larp-amd-linux`), **[LovelyCrybaby/thanos-larp](https://github.com/LovelyCrybaby/thanos-larp)** / Gimzzy / Texbirds (overlapped DirectStorage I/O, AVX2 BCPack rANS, RDNA PCI ID table, `GPL-3.0-or-later`), **[AGVibecoder/Kestrel](https://github.com/AGVibecoder/Kestrel)** (global barrier dedup & single-seqlock draw-path inspiration, `GPL-3.0-or-later`), and all upstream LarpCity contributors.

Licensed under **GPL-3.0-or-later**. See [LICENSE](LICENSE).
