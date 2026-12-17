# Changelog

SixSeven uses `vMAJOR.MINOR.PATCH` for releases and `-preview.N` for pre-releases.

## v0.1.0-preview.40

- Keep depth descriptors and frame generation resources alive until GPU completion. Expand optional GPU crash diagnostics (`77f384`).
- Account for pending copies in the texture budget and recover interrupted texture reads (`4c003a`).
- Correct packed shader signatures, HDR interface blending and DLSS history after pauses. Guard oversized compute dispatches (`fb10fc`).
- Retry transient storage failures in smaller chunks (`71bc00`).
- Keep capture paths out of pipeline cache keys, check FidelityFX DLLs and preserve manual upscaling choices (`edd7fd`).
- Synchronize readback uploads and correct initial buffer states (`04b2cc`).
- Respect texture border colors and mip limits in explicit gathers. Reject incomplete shader resource tables (`19993c`).
- Save pending performance samples on failed presents and when available during fatal exits (`c84a59`).

## v0.1.0-preview.39

- Order overlapping writes and reads of shared buffers across graphics and compute queues. Independent ranges and read-only pairs can still run concurrently (`627eb1`).
- Account for pending blocks when CPU and GPU stream allocations need separate pages. Reject oversized maps and out-of-range page indices (`18e75e`).
- Group adjacent GPU checksum comparisons on the same buffer and reuse results for overlapping pieces within dispatch limits (`1706c2`).
- Simplify inverted shader branches to avoid a reported Radeon shadow compiler issue (`946ff6`).

## v0.1.0-preview.38

- Skip sorting for ordered, repeating upload destinations and omit earlier copies fully replaced by the final write (`94c99a`).
- Keep incompatible water textures apart when only some of their memory overlaps (`5d44cd`).
- Submit overlapping copies on separate command lists by default on AMD adapters (`d0228b`).
- Retry null-view buffer allocation after transient memory pressure clears (`be4973`).
- Keep fence and memory waits on other queues intact when presenting a frame (`48f768`).
- Check streamed vertex ownership at submission and skip stale rectangle data after release or reuse (`90b53f`).
- Release retired heaps and initialize mip storage outside shared locks (`801910`).
- Skip frame generation size warnings until both output dimensions are available (`f9758a`).
- Add optional GPU crash diagnostics for Direct3D 12 command progress and page faults (`2e1932`).
- Preserve lane order in compute shaders that use permlane instructions without other wave operations (`fdaaef`).
- Add an optional Selective pipeline warmup mode that prepares compute pipelines and previous draws, then compiles unseen graphics effects on demand (`209590`).
- Log pipeline throughput, worker activity, shader cache hits and misses, and queued cache writes every 15 seconds during warmup (`209590`).
- Allow menu input during pipeline warmup once the cached list is queued and the render setup wait is installed. Gameplay still waits for queued pipelines (`f4f3ec`).
- Report pipeline warmup and render setup separately, including when render setup finishes first (`f4f3ec`).
- Order ray-tracing structure writes against reads and writes on the other GPU queue (`80fed6`).
- Skip repeated texture maintenance on split submissions in the same frame and keep per-texture memory limits in effect (`80fed6`).
- Avoid creating a graphics device when the CPU waits on a fence before GPU initialization (`80fed6`).
- Skip files without shader jobs in the shader translation worker pool and cap workers at the number of shader jobs (`f4f3ec`).

## v0.1.0-preview.37

- Keep automatic recommendations in SixLauncher and show shader and pipeline compilation progress in-game (`3a6892`).
- Restore keyboard and mouse editing in SixLauncher and save changes to `controls.ini` (`72c106`).
- Use `%LOCALAPPDATA%\SixSeven\cache` by default and migrate existing cache data on first launch (`3a6892`).
- Fix startup with older Visual C++ runtime DLLs and allow startup when the optional shader override folder is absent (`b2060d`).
- Recognize current and previous build headers in startup reports and name diagnostic archives `sixseven-logs-*.zip` (`48c5ea`, `4f165d`).
- Package both executables, `README.txt`, and a single `LICENSE` file containing all bundled notices (`3a6892`).

## v0.1.0-preview.36

- Update texture streaming, pipeline caching, and frame pacing (`3711db`, `f5ca21`).
- Check for the FidelityFX upscaler DLL when Frame Generation runs without DLSS and show a specific warning if it is missing (`3159ac`).
- Let `bench-report` read captures with empty presentation results or missing memory pressure columns (`3711db`).
- Embed a dark, cropped 67 graffiti background in SixLauncher (`293122`).

## v0.1.0-preview.35

- Use the original FidelityFX prepare descriptor and camera extension when the installed provider rejects the newer descriptor (`01ad7c`).
- Add UTC timestamps and runtime frame IDs to both performance CSVs. Record texture upload decisions, FidelityFX prepare failures, and generation callback outcomes (`b2d11f`).

## v0.1.0-preview.34

- Apply the Series S profile before AMD FSR 3 Frame Generation starts, show FidelityFX file status separately, and keep the two Windows SDK DLLs out of the title shader inventory (`c44b24`).
- Try fitting streamed textures into existing local heaps when Windows commit is low, using only existing staging backing (`0224ce`).
- Refresh streamed textures whose descriptors are recreated with the same normalized view (`296810`).
- Link to the signed AMD FidelityFX SDK from the Frame Generation controls (`54360e`).

## v0.1.0-preview.33

- Give command-list translation priority to the recording that blocks submission, reuse state preludes sooner, and send only changed root constants (`8c01c1`).
- Refresh textures after streamed writes through aliased memory and continue refreshing resident textures when Windows commit prevents new staging allocations (`8c01c1`).
- Correct wave32 descriptor analysis and lane masks, and validate rectangle vertex ranges (`8c01c1`).
- Record queue idle time, prelude pool hits, and commit-related texture deferrals in Performance CSV (`8c01c1`).
- Keep launcher controls reachable on small screens, show the SixSeven icon in the header, and clarify Frame Generation and FidelityFX setup (`cc9d57`).

## v0.1.0-preview.32

- Preserve the unsigned tile flags used by a shadow classification shader (`344142`).
- Keep guest wave32 lane indices correct on wave64 hosts and fix reciprocal precision where a shader rounds to a whole number (`031512`).
- Reuse copy footprints for stencil planes instead of querying the driver again during copies (`f01251`).
- Compare host command-list and prelude creation counts across selected benchmark windows (`e2b31d`).

## v0.1.0-preview.31

- Move command-list replacement off the submit worker, reuse a bounded number of completed lists under pressure, and record command-list creation counts in the Memory CSV (`382ff3`).
- Match deferred texture uploads to the descriptor record they read, including when a slot is rewritten while its upload runs (`a9b276`).
- Detile large textures in macro-tile order and fast-path indirect work that fits its dispatch budget (`734390`, `dc6334`).
- Keep deferred fences alive and release dynamic descriptor references before returning their slots. Use legal fallback descriptors for records found in the wrong heap (`900246`, `f39069`).
- Accept a conversion cache entry published by another process while Windows prevents replacing the destination (`37d47d`).

## v0.1.0-preview.30

- Reduce CPU work under the submission lock and recycle completed command lists once they pass the existing retirement delay (`2a3840`).
- Let eligible texture uploads reuse local heap space under budget pressure and reduce temporary allocations during texture sweeps (`2a3840`).
- Preserve the D3D12 error code when state-prelude allocation fails (`2a3840`).
- Reuse compatible shader preparation across launcher updates and warm previously used pipelines on Play (`dd6647`).
- Report command-list retention, scratch use, and shared texture memory in Performance CSV and `bench-report` (`2a3840`, `dd6647`).

## v0.1.0-preview.29

- Show the same file and product versions in Windows Properties for both executables (`639f19`).
- Prioritize one-shot lighting and hair lookup table pipelines and bound the texture-copy diagnostic map (`6c1075`).
- Record the texture backlog, DXGI admission denials, and pool reuse hits and misses in the memory CSV (`90dfba`).

## v0.1.0-preview.28

- Select launcher defaults from CPU, GPU, memory and display, and gate DLSS Frame Generation by GeForce RTX family (`b19896`).
- Share the wait window across opening-scene pipelines and trace the first facial dispatch with Performance CSV enabled (`c37026`, `707a97`).
- Check fence completion in background GPU workers (`17ce2d`).
- Keep shader preparation state with the resolved cache and record the runtime hash in session logs (`3abf93`).
- Report time spent on occluded frames and align benchmark windows across captures (`496f7f`, `bb3c9e`).

## v0.1.0-preview.27

- Prioritize the facial compute pipeline during scene setup and correlate pipeline queue, build, and D3D12 timings in Performance CSV sessions (`e1af04`).
- Record D3D12 fence wait time by operation and report the share of occluded presents (`76f6e9`).
- Embed the SixSeven icon in both Windows executables and standardize the default AppData path as `%LOCALAPPDATA%\SixSeven` (`bddd87`).

## v0.1.0-preview.26

- Scope the host pipeline library to the shader translator fingerprint while retaining pipeline history for warm-up (`97fb4a`).
- Add opt-in direct D3D12 alias copies for matching 2D textures with compatible reinterpretation formats (`a978d4`).

## v0.1.0-preview.25

- Log long shader preparation, pipeline waits, and D3D12 pipeline operations separately when Performance CSV is enabled (`5a7428`).
- Keep failed pipeline warm-up attempts eligible for retry by recording only successful builds (`e7c365`).

## v0.1.0-preview.24

- Use SixSeven names for the runtime, launcher settings, switches, scripts and configuration files. Save data defaults to `%LOCALAPPDATA%\sixseven\data` (`6b1b3b`).
- Continue reclaiming idle textures when the candidate sort cannot allocate memory, and skip local selection when the reclaim target is zero (`dcb6ce`).

## v0.1.0-preview.23

- Reclaim idle staging and exact-view buffers without adding temporary heap allocations to the normal reclaim batch (`0b4b65`, `bd083a`).
- Name long D3D12 fence waits and descriptor sync rounds in Performance CSV session logs (`4a242f`, `b50b79`).
- Skip periodic GPU texture-pool diagnostics when the allocation lock is busy (`0d0cc4`).
- Pause speculative staging growth and reclaim eligible idle backing when a DXGI segment has no budget and still carries usage (`d02368`, `25d13b`).
- Retire replaced texture copies in order without rebuilding temporary vectors under the queue lock (`756115`).

## v0.1.0-preview.22

- Release idle texture and tile heaps outside their pool locks under memory pressure (`bf52d8`, `306c30`).
- Log the requested buffer width and heap type for D3D12 allocation recovery (`41adb9`).
- Write recovered allocations and new presentation errors promptly to Performance CSV (`10b398`).
- Compare process CPU mean, peak and coverage across complete sampling intervals (`649a6c`).
- Isolate D3D12 pool tests that read process-wide counters (`847e26`).

## v0.1.0-preview.21

- Fix launcher startup and Play compatibility with .NET Framework and log failed startups (`2001f0`, `6031a1`).
- Store new default shader and pipeline caches under `%LOCALAPPDATA%\sixseven\cache` (`637cbe`).
- Record system details, process CPU use and allocation reclaim time in opt-in Performance CSV captures (`11a269`).
- Report net process commit and DXGI memory changes in benchmark windows (`8b0f8b`).

## v0.1.0-preview.20

- Report sampled alias buffer cache usage in Memory CSV and benchmark reports (`dd2189`).
- Keep alias cache lookups available during allocation and retry copy-buffer OOM after reclaim (`13e6cd`, `1997c2`, `9f1a90`).
- Verify texture bytes after replacing an alias source with a different format in Windows CI (`4d2427`).

## v0.1.0-preview.19

- Preserve deferred texture descriptor updates while a bake checks their readiness (`7e6bcb`, `91c1c5`).
- Keep alias copy sources alive during command recording and rebuild cached copy layouts when either host allocation changes (`b7c281`, `6a2a05`).
- Reclaim idle alias copy buffers under VRAM pressure (`8bc853`).
- Prepare tiles on the same destination allocation used by copies and resolves (`7ed4f1`).

## v0.1.0-preview.18

- Retry bindless texture uploads and descriptor creation after temporary memory pressure (`efe9da`, `f536fb`).
- Check aliased bake texture preparation before publishing descriptors (`fe3dca`).
- Skip repeated uploads for unsupported texture layouts until the slot changes (`57e85c`).

## v0.1.0-preview.17

- Keep texture uploads, barriers and tile preparation tied to the backing selected for each operation, and track upload coverage by host copy and mip (`cedc26`, `abf831`, `cf1505`).
- Preserve newer cached staging during late recordings and keep transient bake and bindless uploads in the lists or jobs that use them (`8a73f1`, `1f9187`, `d6be73`).
- Use the recorded bindless upload range for byte accounting, mapping checks and texture rechecks (`d6be73`).
- Record wait and hold times for texture staging in frame CSVs and benchmark reports (`515f82`).

## v0.1.0-preview.16

- Keep existing memory mappings intact when a contiguous or scattered request contains an invalid physical page (`e5501b`, `9e8f10`).
- Reduce work under texture pool and staging locks, and reuse buffer update storage while preserving GPU-written bytes (`3204a7`, `60158e`, `28c81f`, `8dbb63`).
- Preserve complete PSO cache snapshots during concurrent saves and defer buffered saves under RAM or commit pressure (`1397c6`, `fcbbf4`).
- Record texture sweep work and final DXGI presentation outcomes in frame captures and benchmark reports (`bf7b8e`, `8b8911`).

## v0.1.0-preview.15

- Preserve GPU-written mips when a view requests a larger texture and protect the same backing during shared-memory reclaim (`dd8c97`, `208a84`).
- Release empty pool backing outside the pool locks and remove idle buffer windows in one pass (`b6b386`, `f2e54a`, `0a7082`).
- Keep page guards intact after failed or delayed unlocked write faults (`7bd861`).
- Preserve lazy views for retry when Windows refuses a mapping or commit, and return the original error to the caller (`fe1b2f`).

## v0.1.0-preview.14

- Use separate source and destination subresource states for copies between mips of the same texture (`611f23`).
- Resolve multisample textures using the selected host mip index and dimensions (`e02cae`).
- Use the local texture budget on unified-memory GPUs (`786743`).
- Pause speculative local texture growth during OOM cooldown while allowing reuse of existing pool space (`d34dad`).
- Verify mip copy and resolve output with D3D12 WARP readbacks in Windows CI (`7acd64`, `611f23`, `e02cae`).

## v0.1.0-preview.13

- Select the DXGI budget for uploads and texture reclaim using the device's memory architecture (`6d4430`, `8a6142`, `5d5ddb`).
- Respect allocation cooldown when growing staging pools and retire replaced texture copies with idle eviction disabled (`ad8971`, `807259`).
- Include candidate selection in texture sweep timing and reduce clock queries during the scan (`b34f91`).
- Correct mip indices for texture copies and readback, and copy compatible mip ranges when host chains differ (`f9d1d2`, `d9fc75`).
- Report incomplete pipeline warm-up batches and keep unreported pipelines eligible for retry (`a1955b`).

## v0.1.0-preview.12

- Separate the cooldowns for required and speculative texture pool growth (`fcc7f2`).
- Check local and shared DXGI budgets independently during texture streaming (`7ba870`).
- Prevent manual texture cap overflow and honor the cap before retiring shared copies for local promotion (`34d2ad`, `8f5f90`).
- Stop shared texture sweeps at their reclaim target and keep surviving entries in place (`d195b5`).
- Count local texture heap creation and committed sampled textures in frame captures and benchmark reports (`6fe9dc`).

## v0.1.0-preview.11

- Reuse texture and upload blocks as they leave quarantine before trimming idle capacity (`e40a60`).
- Remove temporary sorting and redundant free-range searches from texture placement (`b4e6bf`, `32f4bf`).
- Report local texture pool backing, quarantined bytes, and contiguous free space in memory captures (`706f29`).

## v0.1.0-preview.10

- Keep the DXGI budget interface when the selected adapter matches the device and a later enumeration fails (`1f44e6`).
- Honor the full retirement delay for resources retired before the first submission (`5e51f7`).
- Include hardware details and requested runtime settings in the game log (`789fcb`).
- Keep the current commit limit as a floor for the managed page-file advisory (`6ae2b1`).

## v0.1.0-preview.9

- Classify the adapter that actually created the D3D12 device and identify integrated GPUs with no dedicated VRAM in the launcher (`3b0efd`, `5f6f9c`).
- Prevent overflow when converting a manual VRAM budget to bytes (`fa348d`).
- Show recorded draws, dropped commands and omitted pipeline requests over the selected benchmark interval (`5b2bb8`, `50397a`).

## v0.1.0-preview.8

- Deliver short-read retries, missing mip requests and completed view updates to each matching descriptor heap (`128ff8`, `3bf802`, `848c2d`).
- Pause speculative texture heap refill during out-of-memory cooldown while preserving required allocations (`7db9d2`).
- Use DXGI vendor IDs and keep the launcher's adapter selection in sync with runtime settings (`775406`).
- Record deferred texture refreshes, short reads and CPU snapshot capacity in CSV captures and benchmark reports (`eaed1b`, `274fae`).

## v0.1.0-preview.7

- Release idle dedicated texture staging buffers before retrying a failed D3D12 allocation (`23d1fa`).
- Validate the local Agility SDK version from its DLL export and offer repair on Windows 10 if the SDK is missing or invalid (`eae0e4`).
- Honor Cancel and Skip while preparation starts, preserve Windows drive roots in path arguments, and correct the page-file estimate when the commit limit is below physical RAM (`b4deba`, `00cf3a`, `69a1a9`).

## v0.1.0-preview.6

- Apply local DXGI budget pressure to speculative staging and idle upload caches on unified-memory GPUs (`924d43`, `77e6ba`).
- Recover fully idle texture and tile heaps, reuse larger free regions at zero spare capacity, and return cancelled placements immediately (`630494`, `98c2df`, `33bad6`, `a089d7`).
- Retry allocations after concurrent reclaim, refresh pressure when a retry also runs out of memory, and reclaim completed exact-view buffers before retrying (`b981d1`, `3f28d4`, `d6717d`).
- Track shared texture reclaim by the current host copy and fix stale descriptor metadata and concurrent prefetch timestamps (`e9a105`, `5b564e`, `120b34`).
- Validate pipeline stream records, verify the Agility SDK before replacing installed files, and move Sony controller rumble off the input thread (`515a16`, `707f9b`, `814999`).
- Expand benchmark reporting with frame-time tails, system commit, DXGI budgets, pre-sweep waits, retry results, and tile heap usage (`f01fcc`, `3e4469`, `6957a2`, `e3cda1`, `e2db5a`, `6e3e2b`).

## v0.1.0-preview.5

- Trim idle texture uploads against the DXGI shared memory budget and reserve space for uploads required by the current frame (`ee95e2`, `9741f3`).
- Retry deferred texture uploads without blocking other items in the prefetch queue (`8948d3`).
- Discard buffer preallocations that overlap memory reclaim and report idle preallocated bytes in memory captures (`ccc47f`, `5d680d`).
- Retry live command list upload and read-back allocations after releasing idle resources (`796b71`).

## v0.1.0-preview.4

- Run periodic memory sweeps during sustained GPU submissions (`77a8c3`).
- Reclaim idle textures and buffer copies in response to the DXGI shared memory budget (`8ce963`, `ea480d`).
- Record shared texture retirement in frame captures and compare it with `bench-report` (`0b23b3`).
- Bound deferred GPU resource release under memory pressure and release completed resources even when retirements arrive out of order (`1ae094`, `7c0b0d`).
- Select the executable named in the game manifest and report missing executables (`1c4783`).

## v0.1.0-preview.3

- Release idle copy buffers and texture heaps before retrying failed D3D12 allocations. Retry shared buffer allocations after reclaiming idle resources (`06fc4f`, `04c644`, `59ace8`).
- Keep urgent memory sweeps pending when allocation failures repeat during cooldown (`c7c5f6`).
- Count indirect GPU buffers against the idle command list cache budget (`686292`).
- Retry indirect budget buffers on the next command list recording and recreate indirect pipelines after temporary memory failures (`fd1cb9`, `6e3acb`).
- Show DXGI shared memory budget pressure in `bench-report` comparisons (`1a166e`).

## v0.1.0-preview.2

- Apply the relevant DXGI budget to texture growth, tile heaps, preallocated buffers and idle pools (`dc2013`, `d7e419`, `9f2935`, `4a2abd`, `e7c01b`).
- Account for staging alignment and serialize texture uploads across command queues (`d3014f`, `611c70`, `87dfec`).
- Verify GPU completion before reusing resources and preserve the driver error in crash reports (`e1526c`, `cdc324`, `7f9510`).
- Release idle buffers sooner after an allocation failure, including during queued submissions (`bfb45f`, `a778ea`, `daa943`).
- Retry temporary pipeline and texture memory failures. Defer speculative pipeline work during memory pressure (`26e3b1`, `e0e70e`, `ce8664`, `5c840f`, `1f6e1f`).
- Keep texture pool lookups from delaying heap growth and detect support for placeholder memory queries (`0864e7`, `3dad35`).
- Record urgent memory sweeps in frame CSVs and show related frame times in `bench-report` (`ce35be`).

## v0.1.0-preview.1

- First public SixSeven preview for Windows x64.
- Reclaim idle GPU resources under RAM and VRAM pressure.
- Budget speculative texture allocations against available RAM, Windows commit, and DXGI limits.
- Preserve available DXGI memory readings when one segment query fails.
- Retry recoverable allocation failures after releasing idle resources or waiting for memory to become available.
- Bound ray-tracing upload scans to their owning allocations.
- Capture frame timing and memory in paired CSVs and compare runs with `bench-report`.
