SixSeven
========

SixSeven is an experimental Windows x64 compatibility layer. See LICENSE for license terms.

Extract the ZIP, keep sixlauncher.exe and sixseven.exe together, and open
sixlauncher.exe. Select your own copy of the title and press Play.
The first launch builds a new shader and pipeline cache.

Settings
--------
- Automatic profile chooses defaults from the graphics adapter, CPU,
  memory and display. Frame Generation is off by default.
- Pipeline warmup defaults to Full. Selective prepares compute pipelines
  and previously drawn graphics pipelines. New effects can pause on first
  use. Unsupported builds and explicit preload runs use Full.
- Enable GPU crash diagnostics before reproducing a device removal.
  Check the log for DRED breadcrumbs and page faults. Leave this off
  for performance measurements.
- F9 opens the in-game performance panel. F10 opens settings and controls.
  Saved keyboard bindings are imported into controls.ini on first launch.
- Optional DLSS needs the NVIDIA Streamline libraries. Optional AMD FSR
  Frame Generation needs the signed FidelityFX loader and frame-generation
  DLLs. When DLSS upscaling is off, include the FidelityFX upscaler DLL
  as well. Select their folder with Locate FidelityFX files in the launcher.
- Cache files are in %LOCALAPPDATA%\SixSeven\cache or the custom cache
  location. Existing compatible cached data is moved on first launch.
- Saves stay in the selected profile's data directory.

Performance captures
--------------------
Enable Performance CSV before launching to write paired frame and memory
CSVs under %LOCALAPPDATA%\SixSeven\logs. The launcher log shares the
session identifier.

Frame timing tracks the title's render cadence. It does not count
interpolated frames as game frames. The memory CSV samples process CPU use,
working set, private commit, system commit and both DXGI memory segments.

Compare captures from the same route and settings:
  sixseven.exe bench-report baseline.csv candidate.csv --from 30 --to 180
