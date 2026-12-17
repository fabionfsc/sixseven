# Third-party notices

The Preview 36 runtime uses [LarpCity v1.3.1](https://github.com/larpcity/larp/tree/v1.3.1) source. LarpCity and its contributors publish the runtime under GPL-3.0-or-later. See [their credits](https://github.com/larpcity/larp/blob/68ab8ca4225e43c7211ad1c96bd2a43694b760ef/README.md#credits-contributors--license) for CNF, VIctory, Darner and individual authors. Source notices remain in the imported files.

The runtime includes [D3D12 Memory Allocator](crates/larp-gpu/d3d12ma/LICENSE.txt) and [NVIDIA Image Scaling](crates/larp-gpu/src/nis/LICENSE.txt). Their license texts ship with the package.

The compute shader lane classification adapts [LarpCity 45ed524c](https://github.com/larpcity/larp/commit/45ed524c).

Adapted [deferred rectangle read synchronization](https://github.com/larpcity/larp/commit/aef59fad) from LarpCity.

Adapted [heap release and mip allocation lock scope](https://github.com/larpcity/larp/commit/134918fa) from LarpCity.

Adapted [per-queue presentation waits](https://github.com/larpcity/larp/commit/c9d026b0) from LarpCity.

The AMD copy queue fallback follows [ReVive db667f86](https://github.com/VictoryX-dev/Revive/commit/db667f86) and [LarpCity #2593](https://github.com/larpcity/larp/pull/2593).

The null-view allocation retry adapts [LarpCity shadow buffer handling](https://github.com/larpcity/larp/blob/c35dbc4/crates/larp-gpu/src/shadow.rs).

The partial float texture alias guard adapts [Vodka #443](https://github.com/skuza-oss/vodka/pull/443) by rison1337 and [ReVive #100](https://github.com/VictoryX-dev/Revive/pull/100).

## Preview 39

- Stream allocator bounds adapt [LarpCity 308ebaca](https://github.com/larpcity/larp/commit/308ebaca) by ExzoTikStyle.
- Shader branch normalization follows [Vodka 7e281001](https://github.com/skuza-oss/vodka/commit/7e281001) and [tests](https://github.com/skuza-oss/vodka/commit/8e08d4f0) by VGLALALA, based on iceboerg00/larp-amd 5414ec2.
- Buffer comparison batching adapts [DarlingLucia a6ecd261](https://github.com/Praisser/DarlingLucia/commit/a6ecd261) by Krighz, originating in [LarpCity #3392](https://github.com/larpcity/larp/pull/3392).
- Cross-queue buffer range tracking adapts [jgoyvaerts d6e0aef6](https://github.com/jgoyvaerts/larp-upstream/commit/d6e0aef6), proposed in [LarpCity #6524](https://github.com/larpcity/larp/issues/6524).

## Credits from earlier previews

- [VIctory](https://github.com/Marvisak/VIctory) by Marvisak and its contributors provides the loader, runtime services, Direct3D 12 back end, and shader recompiler.
- [XCL](https://github.com/ivall/xcl) by ivall and its contributors served as a reference for title behavior. The corresponding fixes were written in VIctory's code.
- The memory-view guard work credits myokex, Spexivus, joroyt, and tightfall. The read-beside fix credits Joshua Odom.
- The underwater transmission fix credits JokerAttack.
- SixSeven adapts GPL-3.0-or-later fixes from LarpCity for [texture detiling](https://github.com/larpcity/larp/commit/bc0ba8d), [indirect dispatch](https://github.com/larpcity/larp/commit/81f6c0e), [deferred fences](https://github.com/larpcity/larp/commit/6e1c82a), [descriptor retirement](https://github.com/larpcity/larp/commit/b3d429e), [sampler heap compatibility](https://github.com/larpcity/larp/commit/c5afd02), and [cache publication](https://github.com/larpcity/larp/commit/1cfbb4d). See the linked commits for contributor attribution, including ReVIctory's sampler fix.
- Additional GPL-3.0-or-later adaptations from LarpCity preserve [wave32 lane indices](https://github.com/larpcity/larp/commit/00779b8), [reciprocal rounding](https://github.com/larpcity/larp/commit/9b3d8db), [stencil copy footprints](https://github.com/larpcity/larp/commit/77e4810), and [typed shadow tile classification](https://github.com/larpcity/larp/commit/1903165).
- See the source files for individual contributions and the [asset policy](docs/asset-policy.md) for licensing details.

- Further GPL-3.0-or-later adaptations from LarpCity cover [descriptor sweep scratch reuse](https://github.com/larpcity/larp/commit/fdb35be), [buffer shadow lock scope](https://github.com/larpcity/larp/commit/db1f46b), [DirectStorage file lifetime](https://github.com/larpcity/larp/commit/45a1509), [half-precision rectangle vertices](https://github.com/larpcity/larp/commit/d7af456), [dynamic descriptor exhaustion reporting](https://github.com/larpcity/larp/commit/d63d3e0), [default user directories](https://github.com/larpcity/larp/commit/63fe8f6), [package directory traversal](https://github.com/larpcity/larp/commit/25008a4), and [analytics output validation](https://github.com/larpcity/larp/commit/547da3b).
- The [placed-view recreation fix](https://github.com/larpcity/larp/commit/a398502) was adapted to SixSeven's deferred texture upload queue.
- SixSeven adapts [swap-chain recovery](https://github.com/Androtim/MiniXS/commit/6ba1ebe) from MiniXS, originating in [LarpCity](https://github.com/larpcity/larp/commit/95df338), and [partial root-constant updates](https://github.com/skuza-oss/vodka/commit/9ac7af7) from vodka.
- Adaptations from larp-amd protect [legacy save migration](https://github.com/iceboerg00/larp-amd/commit/126c170) and [DPP lane write masks](https://github.com/iceboerg00/larp-amd/commit/5f4426e), the latter also from LarpCity [#2096](https://github.com/larpcity/larp/pull/2096).
- Thin command-list scheduling adapts vodka's [single-lock chunk loop](https://github.com/skuza-oss/vodka/commit/2d1dc51) and [submission-priority work](https://github.com/skuza-oss/vodka/commit/9ac7af7). The larp-amd DPP adaptation also incorporates its conservative checks for lane-uniform operands.
- Aliased DirectStorage writes adapt [JustCity's texture invalidation fix](https://github.com/JustNowaa/JustCity/commit/2392b84). Rectangle vertex bounds adapt [ReVictory-RDNA3](https://github.com/VGLALALA/ReVictory-RDNA3/commit/bcbba29), whose [host-copy alignment hardening](https://github.com/VGLALALA/ReVictory-RDNA3/commit/c4efb70) also informed the pool's checked alignment.
- SixSeven adapts [non-initializing CPU fence waits and per-frame texture maintenance](https://github.com/skuza-oss/vodka/commit/88d765f7) and [startup menu input](https://github.com/skuza-oss/vodka/commit/b4193766) from Vodka under GPL-3.0.
- Cross-queue ordering for ray-tracing acceleration structures adapts [Vodka](https://github.com/skuza-oss/vodka/commit/79a6612) and [the original change](https://github.com/larpcity/larp/pull/5507).
- Selective pipeline warmup adapts [compute and prior-draw scheduling](https://github.com/skuza-oss/vodka/commit/3db3d952) from Vodka.

## Preview 40

- From [LarpCity](https://git.larpcity.xyz/larpcity/larp), GPL-3.0-or-later, by ExzoTikStyle. Adapted [depth descriptor retirement](https://git.larpcity.xyz/larpcity/larp/commit/1429039b1b01dd33500af7e40c52eb4850b285a4), [texture read recovery](https://git.larpcity.xyz/larpcity/larp/commit/c772609db3147a4a52184426619917b096f13d1e), [DLSS history reset](https://git.larpcity.xyz/larpcity/larp/commit/c833493612340169bc12d72a009b44b95bc318d8) and [frame generation fence handling](https://git.larpcity.xyz/larpcity/larp/commit/7a13e445b5c8cdd2f33cbe1d83834760a709827e).
- Idle scratch reclamation adapts [Rssln-0o0's VODKA-RDNA work](https://github.com/VGLALALA/vodka-rdna/commit/511775ce300c01466a672480f59fc35dfcc5441f). The release budget draws on [skuzadev's VODKA change](https://github.com/skuza-oss/vodka/commit/6cf4b1bfeb9f4bde573b9b4c498223694e2e7616).
- Further LarpCity adaptations by ExzoTikStyle cover [stencil subresource ranges](https://git.larpcity.xyz/larpcity/larp/commit/2ba567bc127a0f0188e37a5e0b710bfc24ddb181), [HDR10 frame generation](https://git.larpcity.xyz/larpcity/larp/commit/aa41b84cf318b7228f52b4afb987dc0d8dfa71b8), [HDR UI coverage](https://git.larpcity.xyz/larpcity/larp/commit/c54d76bb1180e4fd5403dec6cc50c77da7a3d6b4) and [bounded storage retries](https://git.larpcity.xyz/larpcity/larp/commit/40614d5eeee6903f2214bb6fb04383c01f77089e).
- [Packed DXIL signature order](https://git.larpcity.xyz/larpcity/larp/commit/faf162a6a937631e9a8619e4287e8240fb42e784) adapts Logan's work. [Direct dispatch bounds](https://git.larpcity.xyz/larpcity/larp/commit/441178b1862562c6ea526622cee1ffd906f869a7) adapt gamingwithhomie's work from larp-more-better e605cbd and larp-frontier.
- Shared copy and texture budgets build on [Rssln-0o0's VODKA-RDNA change](https://github.com/VGLALALA/vodka-rdna/commit/3ec2ef268744dc1778497284b5a51343a74c9752) and [skuzadev's earlier VODKA work](https://github.com/skuza-oss/vodka/commit/0f331e0875b1fec4acfb663a098a4d4bd7bc0fdc).
- Additional LarpCity work includes ExzoTikStyle's [readback upload snapshots](https://git.larpcity.xyz/larpcity/larp/commit/add8d78eb421869d0188720b9698d46e1b9858c1), Logan's [placed buffer states](https://git.larpcity.xyz/larpcity/larp/commit/df50b06c0fbedda01bc92c1fa6c95c86cf91c149) and [texture gather addressing](https://git.larpcity.xyz/larpcity/larp/commit/b824b0d2785870d23d189304f8a7558cfaf850b6), and Zeref's [budget reporting](https://git.larpcity.xyz/larpcity/larp/commit/bde4e376be16c2991fffa9f47237ef44917697db) and [PSV resource table validation](https://git.larpcity.xyz/larpcity/larp/commit/719b7e4e32df2fa6cca8c3fabdff4e5a7c4b6ca9).
