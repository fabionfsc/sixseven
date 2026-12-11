# SixSeven

SixSeven is an experimental Windows x64 compatibility layer descended from VIctory.

[Latest release](https://github.com/fabionfsc/sixseven/releases/tag/v0.1.0-preview.35) · [Changelog](CHANGELOG.md) · [Launcher guide](launcher/README.txt)

## Start

Extract the release, open `sixlauncher.exe`, select your own copy of the title and press **Play**. The launcher and `sixseven.exe` go in the same folder. The first start prepares a shader and pipeline cache.

Use Windows x64 and a Direct3D 12 adapter with Shader Model 6.6 and enhanced barriers. Keep the Windows page file enabled. For systems under memory pressure, start with the launcher’s 1080p profile.

Press **F9** in game for performance and **F10** for settings and controls on the Preview 36 branch. The launcher can collect optional performance CSVs alongside its logs.

## Build

Run `scripts/build-launcher.ps1 -Package` from Windows PowerShell with the pinned Rust toolchain and the Visual Studio C++ build tools installed. To build and test the launcher alone, use `scripts/build-launcher.ps1 -Test`.

See [architecture](docs/architecture.md), [third-party notices](NOTICE.md) and [asset policy](docs/asset-policy.md).
