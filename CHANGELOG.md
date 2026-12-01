# Changelog

SixSeven uses `vMAJOR.MINOR.PATCH` for releases and `-preview.N` for pre-releases.

## v0.1.0-preview.1

- First public SixSeven preview for Windows x64.
- Reclaim idle GPU resources under RAM and VRAM pressure.
- Budget speculative texture allocations against available RAM, Windows commit, and DXGI limits.
- Preserve available DXGI memory readings when one segment query fails.
- Retry recoverable allocation failures after releasing idle resources or waiting for memory to become available.
- Bound ray-tracing upload scans to their owning allocations.
- Capture frame timing and memory in paired CSVs and compare runs with `bench-report`.
