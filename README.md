<p align="center">
  <img src="launcher/sixseven-graffiti.png" width="196" alt="67">
</p>

<h1 align="center">SixSeven</h1>

<p align="center">
  An experimental compatibility layer for GTA VI on Windows x64.<br>
  Built on <a href="https://git.larpcity.xyz/larpcity/larp">LarpCity</a> with a focus on memory efficiency, frame pacing and rendering stability.
</p>

<p align="center">
  <a href="https://github.com/fabionfsc/sixseven/releases"><img alt="Download for Windows x64" src="https://img.shields.io/badge/Download-Windows%20x64-d65369?style=flat-square"></a>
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

1. Open [Releases](https://github.com/fabionfsc/sixseven/releases) and download `sixseven-windows-x64.zip` from the newest release. Extract it into its own folder.
2. Open **`sixlauncher.exe`**, select your own copy of the game and start with the **Automatic** profile. Keep `sixseven.exe` beside the launcher.
3. Press **Play**. The first launch compiles shaders. You may see a second loading screen when you enter the game. Keep the cache in `%LOCALAPPDATA%\SixSeven\cache` to speed up future launches.

Press **F9** for performance or **F10** for settings and controls.

## AMD FSR Frame Generation (optional)

Download [FidelityFX SDK 2.0.0](https://github.com/GPUOpen-LibrariesAndSDKs/FidelityFX-SDK/releases/tag/v2.0.0) and extract the ZIP. Select **AMD FSR 3 — 2×** under **Frame Generation**, then use **Locate FidelityFX files…** to select the folder containing the DirectX 12 DLLs (`Kits/FidelityFX/signedbin`).

- Always required — `amd_fidelityfx_loader_dx12.dll` and `amd_fidelityfx_framegeneration_dx12.dll`.
- Without active DLSS upscaling — also include `amd_fidelityfx_upscaler_dx12.dll`.

**FidelityFX files found** confirms the files are present. Performance CSV counts rendered frames only.

## Report a problem

[Open an issue](https://github.com/fabionfsc/sixseven/issues/new) with the preview number, GPU driver, profile and steps to reproduce. Include the local time of a stutter or graphics glitch so it can be matched to the log.

- **Frame drops** — Enable **Performance CSV** before playing. Attach the matching frame and memory CSVs from `%LOCALAPPDATA%\SixSeven\logs`.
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
