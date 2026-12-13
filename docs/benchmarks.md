# Preview 37 measurements

One play session on December 12, 2026, using [Preview 37](https://github.com/fabionfsc/sixseven/releases/tag/v0.1.0-preview.37) (`4f165d`). These short samples cover different scenes. They cannot establish sustained performance or a speedup over earlier versions.

Core i7-9700K, GeForce RTX 3070 Ti (8 GB), 32 GB RAM, Windows build 26300. Series S profile, 1920×1080 output, 30 FPS target, Full textures, TAA 2, motion blur on, DLSS and frame generation off. Internal resolution was not measured.

| Scene | Seconds | Frames | FPS | 1% low | P50 ms | P99 ms | Max ms |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Early gameplay | 60 | 1,477 | 24.59 | 11.47 | 38.559 | 73.467 | 109.381 |
| Lake pickup | 10 | 300 | 30.00 | 28.88 | 33.303 | 34.161 | 35.171 |

Performance CSV windows end at Unix milliseconds 1797122519790 and 1797123210000 respectively. Include all rows in (start, end]. Divide 1,000 by mean frame time in milliseconds for FPS. For 1% low, use only the slowest 1% of frames, rounding the count up. Percentiles use nearest rank. Four early frames exceeded 100 ms.

## Startup

Time to menu was 337 seconds with 8,575 shader cache misses and 17 seconds on reopening with 8,575 hits and zero misses. Initial cache contents were uncontrolled. After Start, the first world load recorded an additional 980.7 seconds of pipeline preparation. Menu time alone misses this cost.

## Known issues

The player reported a softer image and dark blocks around a pickup at the lake. Later, while browsing the menu, the session ended with DXGI_ERROR_DEVICE_REMOVED (`0x887A0005`). The cause remains unresolved.

## Preview 38 upload planning

An isolated CPU test compared the copy planner at `fe8a295` with the release candidate on the same PC. The test used 256 uploads of 64 bytes each, Rust 1.98.1 with optimizations, and three A/B/A runs with seven measured rounds per run after warmup. Each round averaged 585 batches. Times below are medians in microseconds per batch, excluding GPU execution.

| Pattern | Before | After | Commands before and after |
| --- | ---: | ---: | ---: |
| Four alternating destinations, contiguous within each | 5.84 | 1.25 | 4 |
| Repeated overwrite of one range | 1.50 | 0.41 | 1 |
| Four alternating destinations with gaps | 5.80 | 1.21 | 256 |

Partial overlaps still use the general planner. A smaller mixed batch of 32 uploads across twelve destinations took about 0.95 µs instead of 0.93 µs. Separate D3D12 copy queue tests compared readback bytes after fence completion in 63 synthetic cases with no mismatches. These tests do not measure gameplay FPS or visual quality.
