# SixSeven

SixSeven is an experimental Windows x64 compatibility layer for an Xbox Series title. It is a fork of VIctory focused on memory management and stability.

[Latest release](https://github.com/fabionfsc/sixseven/releases/tag/v0.1.0-preview.29) · [All releases](https://github.com/fabionfsc/sixseven/releases) · [Changelog](CHANGELOG.md) · [Launcher guide](launcher/README.txt)

## Requirements

- Windows 11 x64 and a Direct3D 12 GPU with Shader Model 6.6 support. On Windows 10, the launcher can offer to install the Direct3D 12 Agility SDK.
- An x86-64-v3 CPU.
- Your own copy of the title, with its full game folder.
- An SSD for the title and shader cache, with the Windows page file enabled.

## Quick start

1. Download `sixseven-windows-x64.zip` from **Latest release** and extract it.
2. Keep `sixlauncher.exe` and `sixseven.exe` together. Open `sixlauncher.exe` and select the folder containing your copy of the title.
3. Choose a profile and press **Play**. Start with **1080p class** on systems with less RAM or VRAM.

`sixlauncher.exe` applies your settings and starts `sixseven.exe`, the compatibility layer. The first launch and some updates compile shaders and can take several minutes. Press **F1** in game for settings and controls.

The launcher chooses defaults from your CPU, graphics adapter, RAM, VRAM, and display. Saved choices take precedence. Use **Automatic profile** to restore the defaults. Frame Generation starts off in automatic mode.

## Build from source

Open PowerShell at the repository root on Windows x64 with the pinned Rust toolchain and MSVC build tools installed.

```powershell
powershell -ExecutionPolicy Bypass -File scripts/build-launcher.ps1 -Package
```

The script writes `target\sixseven-windows-x64.zip` and an unpacked folder of the same name under `target`.

## Diagnostics

Use **Logs** in the launcher to open `%LOCALAPPDATA%\SixSeven\logs`. Enable **Performance CSV** to record frame intervals, draw counts and urgent memory sweeps. The first frame row records the CPU, the actual D3D12 adapter and its dedicated VRAM, total physical RAM and the Windows build when available. The companion `-memory.csv` samples process CPU use, RAM, commit, DXGI memory and buffer caches about once a second. Both CSVs share the run identifier with the log. Performance capture is off by default.

`process_cpu_pct` is the share of the system's logical CPU capacity used by the SixSeven process during the sample interval. The first sample has no preceding interval, so its CPU field is empty. When `process_cpu_interval_ms` is available, `bench-report` shows the time-weighted mean, peak sample and covered time for CPU intervals fully within the comparison window.

`allocation_reclaim_us` measures time spent reclaiming resources after D3D12 allocation failures. It is separate from periodic sweeps and fence waits. Work on concurrent callers can overlap, so the sum is not a direct measure of frame delay.

The full log records the requested buffer width and D3D12 heap type when available. The requested width excludes driver overhead, and reclaim totals can include multiple pools.

The memory CSV records CPU snapshot capacity attached to live buffer copies separately from idle snapshot capacity. Attached capacity includes snapshots retained between submissions. Both values are sampled.

The memory CSV also samples local texture heap backing, quarantined bytes, total free space and the largest contiguous free range. The report pairs the largest range with the same sample as peak free space. A busy pool can leave these fields blank.

The memory CSV samples the number of texture slots due and the age of the oldest pending upload. DXGI admission denials and attempts to reuse space within allocated texture heaps are cumulative for the session.

The frame CSV counts new local texture pool heaps, including spare refill, and committed sampled textures across both memory segments.

The frame CSV counts deferred texture refreshes and initial fills that read fewer bytes than expected while title memory was being remapped.

For budgeted texture sweeps, the frame CSV counts local candidates, local and shared queue visits, target bytes and bytes selected for retirement. Shared counts include promotion out of shared memory. Retirement can precede actual reclamation, so compare these totals with the DXGI usage samples.

Staging telemetry includes lookup hits, misses and successful pooled or dedicated requests. The report sums mutex wait and hold time across callers, so these totals can exceed the duration of a frame.

The memory report shows process commit headroom and system-wide commit charge, limit and headroom.

The frame CSV records elapsed time for completed memory sweeps and completed waits on checked D3D12 fence events. It also records how long the submission thread takes to settle in-flight work specifically for a sweep. This time can overlap with checked fence waits, which are summed across threads.

With Performance CSV enabled, the session log names the operation behind long D3D12 fence waits. It logs the first timeout or 250 ms of accumulated waiting, then the final duration when the wait returns.

The same capture reports shader preparation, pipeline waits and D3D12 pipeline operations that take at least 250 ms. Pipeline library loads and stores report lock wait and call time separately.

The host pipeline library is stored under the translator fingerprint. The first run with a new fingerprint builds a fresh driver library while retaining the title pipeline history.

`SIXSEVEN_ALIAS_DIRECT=1` enables experimental direct copies for matching 2D textures reinterpreted between R32 integer and R9G9B9E5 formats.

The session log also records descriptor sync waits and worker passes that finish after at least 250 ms. Round numbers show which work the submitter was waiting for and whether the worker was running ahead of submissions.

The frame CSV also tracks initial D3D12 out-of-memory errors handled by the allocation-reclaim helper and records whether the operation skipped, recovered on, or failed its retry.
Retries that proceeded because another thread completed reclaim are listed separately within the recovered and failed totals.

Reclaimed pool bytes are reported separately for sweeps and immediate out-of-memory recovery. The report lists CPU snapshots and recycled buffer views separately from idle scratch, list upload and preallocated buffers, plus texture and staging pool blocks. Compare these totals with the DXGI usage samples to see how reported memory usage changed.

Compare captures of the same route and settings.

```powershell
.\sixseven.exe bench-report baseline.csv candidate.csv --from 30 --to 180
```

If the same scene starts 12 seconds later in the candidate capture, add `--candidate-offset 12`. The baseline window stays at 30–180 seconds and the candidate uses 42–192 seconds, subject to capture coverage. Use a negative offset when the scene starts earlier in the candidate.

The report uses complete frame intervals and reads any matching memory CSVs. Average FPS uses the total duration of those intervals. The 1% and 0.1% lows use the mean duration of the slowest frames, with the sample count shown in parentheses. The report also shows frame-time percentiles through P99.9, sampled working-set and DXGI usage peaks, and the lowest sampled DXGI and effective local budgets. See the [architecture notes](docs/architecture.md) for the compatibility layer's layout.

Recorded draws and skipped work help identify differences in rendering workload between captures. The report shows dropped commands, dropped indirect executions, and requests to intentionally omitted pipelines. These counters can overlap. Check the scene output as well.

Frame timing describes the runtime loop. New captures also record held, occluded and failed presents, the final DXGI result, and retries without tearing. The report gives the rate of successful DXGI presents and the longest interval between them. Measure display cadence separately.

## Report a problem

Include the SixSeven version, Windows version, RAM, GPU and driver, selected profile, and the steps or scene where the problem occurs. Attach the log from that run. For stutter or memory pressure, enable **Performance CSV** before reproducing the issue and attach both CSVs from the same run. [Open an issue](https://github.com/fabionfsc/sixseven/issues/new).

## License

[GPL-3.0-or-later](LICENSE). See the [asset policy](docs/asset-policy.md).
