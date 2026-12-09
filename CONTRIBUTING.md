# Contributing to Darp

Thank you for helping improve **Darp**! Whether you're submitting a Rust PR, testing on 8–12 GB AMD GPUs, or sharing a PresentMon benchmark scorecard, these guidelines keep `main` fast, clean, and safe to review.

---

## Pull Request Rules

1. **Keep PRs small and focused.** One PR = one bug fix, optimization, or feature.
2. **Zero new permanent environment switches.** User-facing options belong in `settings.ini` / the **F10** menu; internal diagnostics belong behind `#[cfg(feature = "diagnostics")]`.
3. **Keep vendor fixes cleanly scoped.** AMD-specific workarounds must be gated (`is_amd()`) so NVIDIA and other GPUs are never regressed.
4. **State shader-cache impact honestly.** Any change under `crates/larp-shader/` or `shaders/` invalidates users' compiled pipeline caches (forcing a one-time full recompile) — call this out clearly in your PR description.
5. **Test locally and report real hardware honestly.** Before opening a PR, run:
   ```powershell
   cargo test -p larp -p darp-launcher -p larp-loader -p larp-hle -p larp-gpu -p larp-shader
   cargo build --release -p larp -p darp-launcher
   ```
   Or build & stage an isolated test folder outside the repo in one command:
   ```powershell
   .\tools\build-darp.ps1 -OutDir C:\Darp-Test -RunTests
   ```
   State clearly whether your change was **tested live in-game** (GPU, driver version, resolution, PresentMon pacing if applicable) or **unit-tested only**.
6. **Respect `blobs.rs` scoping and isolation.** Native Windows PSO blobs must stay scoped by adapter, driver version, and PIX mode, and sibling blob fallback must remain strictly opt-in (`fallback-parent.txt`).
7. **Zero copyrighted files, binaries, minidumps, or personal paths.**
   - Never commit `.exe`, `.dll`, `.pdb`, `.dmp`, game files, keys, or piracy/repack links.
   - Never hardcode personal machine paths (e.g. `C:\Users\<name>\...`) in code, tests, or scripts.
   - All contributions are licensed under **GPL-3.0-or-later**.

---

## Helping Without Writing Code

- **Hardware Benchmarks (especially 8–12 GB Radeon GPUs):**
  Run `.\tools\darp-benchmark.ps1 -DarpDir C:\Darp -Label my-gpu` and open an issue with the generated sanitized `BENCHMARK.md` scorecard. Real telemetry on RX 6000 / 7000 / 9000 cards directly helps tune Darp's Auto-Tuner and 12 GB VRAM guardrails.
- **Bug & Crash Reports:**
  Include your GPU, driver version, Darp release tag, and the sanitized archive from **`Darp.exe` → Zip Logs** (or `bin\darp-core.exe zip-logs`).
  > **Important:** Never upload `.dmp` minidump files to GitHub issues — they contain process memory.

---

## Upstream Credit

Darp is a standalone fork of **[LarpCity (`larpcity/larp`)](https://github.com/larpcity/larp)** (`GPL-3.0-or-later`). Whenever porting a fix from upstream or another GPL-3.0 fork, credit the original author and PR/commit in both the commit message and `README.md`.
