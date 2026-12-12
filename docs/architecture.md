# Architecture

The launcher starts `sixseven.exe` with the settings for the selected hardware and save profile. The runtime maps the user's executable, supplies console services and translates D3D12.X commands onto host D3D12. The shader translator reads shaders from the user's installation when the title creates pipelines.

| Component | Source | Responsibility |
| --- | --- | --- |
| Launcher | `launcher/Launcher.cs` | Hardware profile, optional SDKs and session logs |
| Runtime entry point | `apps/sixseven` | Title startup and `bench-report` |
| Platform | `crates/larp-loader`, `crates/larp-hle` | PE loading, console services and input |
| Graphics | `crates/larp-gpu`, `crates/larp-shader` | Command submission, GPU resources, shader translation and PSOs |
| Cache and formats | `crates/larp-pipeline`, `crates/larp-formats` | Derived data and format conversion |

The launcher and runtime share the `cache` root. On the first launch, the runtime moves cache data from the previous layout into this root and keeps conflicting older directories in `legacy-cache`. Save profiles use their own data directories.

The optional frame CSV follows the title's presents. The memory CSV samples the same clock at approximately one-second intervals while the title presents. A blank DXGI outcome means that the frame-generation presenter schedules the presents separately.

See [NOTICE.md](../NOTICE.md) for runtime provenance and licenses.
