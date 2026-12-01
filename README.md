# SixSeven

SixSeven is an experimental Windows x64 compatibility layer for an Xbox Series title. This VIctory fork focuses on RAM and VRAM fixes. Game files are supplied separately.

[Changelog](CHANGELOG.md)

## Run

1. Extract the Windows x64 ZIP and keep `sixlauncher.exe` and `sixseven.exe` in the same folder.
2. Open `sixlauncher.exe` and select the folder containing your own copy of the title.
3. Choose a profile and press **Play**. On systems with less memory, start with the **1080p class** profile.

`sixlauncher.exe` is the graphical launcher. It passes your settings to `sixseven.exe`, which runs the title. The first launch and some updates compile shaders and can take several minutes. The [launcher guide](launcher/README.txt) covers requirements, controls and optional upscaling.

## Build from source

Open PowerShell at the repository root on Windows x64 with the pinned Rust toolchain and MSVC build tools installed.

```powershell
powershell -ExecutionPolicy Bypass -File scripts/build-launcher.ps1 -Package
```

The script writes `target\sixseven-windows-x64.zip` and an unpacked folder of the same name under `target`.

## Diagnostics

Use **Logs** in the launcher to open `%LOCALAPPDATA%\sixseven\logs`. Enable **Frame timing CSV** to capture rendered frame intervals and draw counts. The companion `-memory.csv` samples RAM, commit, DXGI usage and idle buffers about once a second.

Compare captures of the same route and settings.

```powershell
.\sixseven.exe bench-report baseline.csv candidate.csv --from 30 --to 180
```

The report compares the time covered by both captures and reads any matching memory CSVs. See the [architecture notes](docs/architecture.md) for the compatibility layer's layout.

## Report a problem

Include the SixSeven version, Windows version, GPU and driver, selected profile, and the steps or scene where the problem occurs. Attach the log from that run. For stutter or memory pressure, enable **Frame timing CSV** before reproducing the issue and attach both CSVs from the same run.

## License

[GPL-3.0-or-later](LICENSE). See the [asset policy](docs/asset-policy.md).
