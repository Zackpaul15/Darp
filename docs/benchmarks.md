# Darp Verified Benchmarks

All numbers below are measured live on real hardware using PresentMon (`MsBetweenPresents`, `MsBetweenDisplayChange`, `MsRenderPresentLatency`), 2-second Windows memory/VRAM sampling, and `larp.log` telemetry.

## Reference Test System
- **CPU:** AMD Ryzen 7 7800X3D (8c / 16t)
- **GPU:** AMD Radeon RX 9070 XT 16 GB (RDNA 4, Resizable BAR ON, HAGS OFF)
- **RAM:** 48 GB DDR5-5200
- **Display:** 2560×1440 @ 144 Hz
- **Storage:** PCIe Gen 5 NVMe
- **OS:** Windows 11 x64
- **Console Preset:** `series-x` (Hardware Ray Tracing ON, `LARP_NO_MODS=1`)

---

## 1. Frame Generation On-Screen Pacing (Dedicated Present Queue + Async Compute ACEs)

Measured with AMD FidelityFX SDK `2.4.0` (**FSR `4.1.2` Quality** `1712×960 → 2560×1440` + **FSR `4.0.2` 2x FG**, `frame_rate = 30` → `60 FPS` output, `HUDLessColor` ON). Note: these are separate played sessions of different durations (`9.58 min`, `5.68 min`, `4.54 min`) rather than identical scripted camera paths; both whole-run and steady-state (`after frame 3,000`) figures are shown below:

| Metric | Darp Pre-Queue Base (`25ac998`, `9.58 min`, `N_steady = 29,257`) | Dedicated `present_queue` (`14ce8dc`, `5.68 min`, `N_steady = 15,204`) | `present_queue` + Async Compute ACEs (`eff9a83`, `4.54 min`, `N_steady = 11,339`) |
|---|---:|---:|---:|
| **Steady-state on-screen `>10 ms` judder (`MBDC_swing10`)** | `94.8%` | `3.3%` | **`1.4%`** (`67.7×` reduction) |
| **Odd vs Even `MsBetweenDisplayChange` (p50)** | `22.46 / 10.90 ms` (`11.56 ms` split) | `18.11 / 15.74 ms` (`2.37 ms` split) | **`18.32 / 15.44 ms`** (`2.88 ms` split) |
| **Steady-state `MsBetweenDisplayChange` `p10`–`p90`** | `8.50 – 24.98 ms` | `13.33 – 19.96 ms` | **`13.62 – 19.78 ms`** |
| **Whole-run `>50 ms` (`MsBetweenPresents`, incl. menu/load)** | `0.06%` | `0.32%` | **`0.10%`** |
| **Steady-state `>50 ms` (`MBP` / `MBDC`)** | `0.007%` / `0.021%` | `0.092%` / `0.099%` | **`0.000%` / `0.000%`** |
| **Peak Dedicated VRAM** | `10.17 GiB` | `10.12 GiB` | **`10.16 GiB`** |
| **D3D12 Errors / Dropped Pipelines** | `0 / 0` | `0 / 0` | **`0 / 0`** (`flags=0x9` async) |

*Why it happened:* Submitting `Presenting::show()` onto `queues[GRAPHICS]` caused `Kept` frames to queue behind `4–10 ms` of the title's next-frame draw calls (`7,000–10,000` draws/frame). Moving presentation to a dedicated `D3D12_COMMAND_QUEUE_PRIORITY_HIGH` queue with bidirectional GPU fence sync removed the FIFO stall.

---

## 2. Mode & Stability Matrix (RX 9070 XT, 2560×1440, RT ON)

| Configuration | Duration | Avg FPS | `>50 ms` | Peak VRAM | Peak WS | GPU Busy | Errors / Dropped |
|---|---:|---:|---:|---:|---:|---:|---:|
| **30 FPS Baseline (TAA2, warm)** | 17.68 min | `29.89` | `0.063%` | `9.54 GiB` | `10.33 GiB` | ~75% | `0 / 0` |
| **30 FPS + FSR `4.1.2` Quality (FG off)** | 3.74 min | `29.9` (in-world) | — | `9.63 GiB` | `11.24 GiB` | `85–90%` | `0 / 0` |
| **30 → 60 FPS + FSR `4.1.2` Quality + FSR `4.0.2` 2x FG (Darp Async ACEs + `present_queue`)** | 4.54 min | `60.0` (in-world) | **`0.000%`** (steady) | **`10.16 GiB`** | `11.61 GiB` | `~80%` | `0 / 0` (`1.4%` `MBDC_swing10`) |
| **60-Cap Uncapped Test + FSR `4.1.2` Quality + FSR `4.0.2` 2x FG** | 11.28 min | `80.23` (`~40` base) | `0.06%` | `10.88 GiB` | `11.89 GiB` | `98–100%` | `0 / 0` |
| **70.15-min Soak (AVX2 Stereo DSP Reverb)** | 70.15 min | `29.87` | `0.14%` | `10.1+ GiB` | `12.34 GiB` | ~75% | `0 / 0` |
| **74.6-min Stability & Memory Soak** | 74.60 min | `29.9` | — | `11.93 GiB` | `11.73 GiB` | ~75% | `0 / 0` (`+20.2 MiB/min` tail slope) |

*(Note: Keeping `frame_rate = 30` base with `2x` FG (`60 FPS` output) is recommended — pushing base FPS toward `50–60` speeds up player physics in this console build.)*

---

## 3. Subsystem Benchmarks

- **AVX2+FMA Stereo & 512-Frame DSP Convolution Reverb (`cargo test --release`):**
  - 6-second stereo IR, 1024-frame block (282 partitions) on Ryzen 7 7800X3D: **`0.119 ms/block`** (`8.4×` faster than the `1.0 ms/block` real-time budget).
- **Opt-In Sibling DXIL Pipeline Blob Fallback (`fallback-parent.txt`):**
  - Cold isolated candidate cache opted into a warm parent cache: **`97 s` (`1.62 min`)** startup vs **15–25 min** cold compile.
  - **`60,627 / 60,627` (`100%`)** fallback hits, `created_without_blob = 0`, `4,727` blobs copied into candidate primary store for self-containment, **`0` writes** to parent cache.

---

## Run Your Own Benchmark

Capture and generate a sanitized `BENCHMARK.md` scorecard on your own PC:

```powershell
.\tools\darp-benchmark.ps1 -DarpDir C:\Darp -Label my-gpu-test
```

If `PresentMon*.exe` is placed in `C:\Darp\tools\` (or on `PATH`), the script automatically captures full PresentMon `MsBetweenPresents` and `MsBetweenDisplayChange` metrics alongside RAM/VRAM and `larp.log` stats.
