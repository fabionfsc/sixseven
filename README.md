<p align="center">
  <img src="launcher/sixseven-graffiti.png" width="196" alt="67">
</p>

<h1 align="center">SixSeven</h1>

<p align="center">
  An experimental Windows x64 compatibility layer for GTA VI.<br>
  A VIctory fork focused on memory use, frame pacing and rendering stability.
</p>

<p align="center">
  <a href="https://github.com/fabionfsc/sixseven/releases/tag/v0.1.0-preview.38"><img alt="Download Preview 38" src="https://img.shields.io/badge/Download-Preview%2038-d65369?style=flat-square"></a>
  <a href="https://github.com/fabionfsc/sixseven/actions/workflows/ci.yml"><img alt="Windows CI" src="https://github.com/fabionfsc/sixseven/actions/workflows/ci.yml/badge.svg?branch=main"></a>
  <a href="LICENSE"><img alt="GPL v3" src="https://img.shields.io/badge/License-GPLv3-863968?style=flat-square"></a>
</p>

<p align="center">
  <a href="launcher/README.txt">Launcher guide</a> ·
  <a href="docs/benchmarks.md">Measurements</a> ·
  <a href="CHANGELOG.md">Changelog</a> ·
  <a href="docs/architecture.md">Architecture</a>
</p>

## First launch

Use **Windows x64** and a Direct3D 12 GPU with Shader Model 6.6 and enhanced barriers. Keep the Windows page file enabled. SixSeven includes no game files.

1. [Download the Windows ZIP](https://github.com/fabionfsc/sixseven/releases/download/v0.1.0-preview.38/sixseven-windows-x64.zip) and extract it into its own folder.
2. Open **`sixlauncher.exe`**, select your own copy of the game and start with the **Automatic** profile. Keep `sixseven.exe` beside the launcher.
3. Press **Play**. The first launch builds a cache. Entering the world can start a second, longer pipeline compilation step.

Press **F9** for performance or **F10** for settings and controls.

## Tuning Preview 38

| Goal | Setting |
| --- | --- |
| Reduce interruptions while playing | Keep **Full** pipeline warmup. It does more work before gameplay. |
| Get through startup sooner | Try **Selective** warmup. New effects may pause briefly on first use. |
| Reduce memory pressure | Start at **1080p** and check the local GPU budget in the memory CSV. |
| Compare two runs | Turn on **Performance CSV** and leave frame generation off. |

Keep the cache between runs. By default it lives in `%LOCALAPPDATA%\SixSeven\cache`.

## Report a problem

[Open an issue](https://github.com/fabionfsc/sixseven/issues/new) with the preview number, GPU driver, profile and steps to reproduce. Include the local time of a stutter or graphics glitch so it can be matched to the log.

- **Frame drops** — Attach the matching frame and memory CSVs from `%LOCALAPPDATA%\SixSeven\logs`.
- **GPU crashes** — Enable **GPU crash diagnostics** before reproducing the crash. Disable it for timing runs because it can affect performance.

Review logs for personal paths before sharing. Keep game files, saves and shader caches out of reports. See the [asset policy](docs/asset-policy.md).

<details>
<summary><strong>Build from source</strong></summary>

Install the pinned Rust toolchain and the Visual Studio C++ build tools. From Windows PowerShell, run the launcher tests and build the package.

```powershell
.\scripts\build-launcher.ps1 -Test
.\scripts\build-launcher.ps1 -Package
```

The package is written to `target\sixseven-windows-x64.zip`.

</details>

[License](LICENSE) · [Third-party notices](NOTICE.md)
