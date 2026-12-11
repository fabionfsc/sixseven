SixSeven (pre-release)
======================

SixSeven is an experimental Windows x64 compatibility layer for an Xbox
Series title. This VIctory fork focuses on RAM and VRAM fixes. Game files
are supplied separately.

What you need
-------------
- Your own copy of the title, including its full game folder.
- Windows 11 x64 and a Direct3D 12 graphics card with drivers that support
  Shader Model 6.6. On Windows 10, the launcher can offer to install the
  Direct3D 12 Agility SDK when needed.
- An SSD for the title and shader cache, with the Windows page file enabled.
  For systems with less RAM or VRAM, start with the 1080p class profile.
- An NVIDIA RTX card and the optional NVIDIA Streamline SDK for DLSS.

Start
-----
1. Extract the ZIP and keep sixlauncher.exe and sixseven.exe together.
2. Open sixlauncher.exe. The launcher applies your settings and starts
   sixseven.exe, the compatibility layer.
3. First start: choose the folder that holds your copy of the title. This is
   asked once. A shortcut "SixSeven" is put on the desktop.
   "Cache folder" (optional): where the translated shaders and compiled
   pipelines are kept (several GB). The default is on drive C:; choose a
   folder on another drive if C: is short of room. They are made again
   there on the next start.
4. Choose your settings and press Play.
   "Performance CSV" records frame intervals and draw counts under Logs.
   The first row includes the CPU, GPU, dedicated VRAM, RAM and Windows build.
   The companion -memory.csv samples process CPU use, RAM,
   commit and DXGI memory on the same timeline. The log and both CSVs share
   a run identifier. Both CSVs contain Unix time in UTC milliseconds and
   the runtime frame number. The frame CSV also records texture deferrals,
   stale texture notices and FidelityFX prepare and callback outcomes.
   Performance capture is off by default.
   Use the command below to compare captures of the same route and settings.
     sixseven.exe bench-report baseline.csv candidate.csv --from 30 --to 180
   The report compares the elapsed time covered by both files. Memory data is
   read from the companion CSVs when available.
   "Automatic profile" (top right) shows the defaults selected from this
   PC's GPU, dedicated VRAM, RAM, CPU and display. Saved choices take
   precedence. Use this button to restore automatic settings.
   Automatic mode leaves Frame Generation off. DLSS Frame Generation
   options appear on supported GeForce RTX 40 and 50 series cards.
   For AMD FSR 3, get the signed DirectX 12 loader and frame generation
   DLLs from AMD FidelityFX SDK 2.0.0 (Kits\FidelityFX\signedbin).
   Keep both DLLs together and select their folder with "Locate FidelityFX
   files...". The runtime verifies the signatures on launch.
   - On the first launch and after some updates, shader translation can
     take several minutes.
   - The launcher warms pipelines that previous runs recorded. A new build
     or graphics driver can increase the preparation time.
   - The first time you reach a scene, its pipelines are compiled while you
     play (short hitches). They are remembered; the next start compiles them
     ahead.
5. While playing, F1 opens the settings. Each one says whether it takes
   effect "at once" or "after restart". "Controls", "Restart the game" and
   "Quit the game" are there too.

Controls
--------
A gamepad works. For keyboard and mouse, "Controls" in the launcher or the F1
menu gives every pad function two keys or mouse buttons and sets mouse look
(on/off, sensitivity, invert). Changes apply at once. Defaults: WASD move,
mouse or IJKL look, Enter or Space = A, Backspace = B, X = X, Y = Y,
Esc = Menu, Tab = View, Q/E = bumpers, right/left mouse button or Z/C =
left/right trigger, F or Shift = left stick press, H or middle button = right
stick press, arrow keys = d-pad.

Settings
--------
Resolution       1080p class = Series S profile (lower memory use);
                 1440p or 4K = Series X profile.
DLSS             Off / DLAA / Quality / Balanced / Performance. NVIDIA only,
                 needs the Streamline folder.
Frame Generation NVIDIA DLSS on supported RTX cards, or AMD FSR 3 with
                 the FidelityFX SDK. Series X also requires DLSS upscaling
                 for AMD FSR 3. Experimental.
Display          Fullscreen (borderless) / borderless window / window.
VRAM limit       The most video memory the layer plans with. Auto = what
                 Windows reports for your card.
Texture loading  All detail loaded (12 GB or more) / detail on demand.
Frame rate       The title's own 30 fps / 40 or 60 fps targets (experimental).
Process priority Normal / above normal / high.
Further switches One NAME=value a line; see the repository's README.

Where things are
----------------
Settings   %LOCALAPPDATA%\SixSeven\launcher.ini
Logs       %LOCALAPPDATA%\SixSeven\logs   (attach the newest to a bug report)
Caches     %LOCALAPPDATA%\SixSeven\cache  (shaders and pipelines; safe to delete)
Saves      %LOCALAPPDATA%\SixSeven\data
Controls   %LOCALAPPDATA%\SixSeven\controls.txt

Report a problem
----------------
Include the SixSeven version, Windows version, GPU and driver, the profile
you used, and the scene or steps where the problem occurs. Attach the log
from that run. For stutter or memory pressure, turn on "Performance CSV"
before reproducing it and attach both CSV files from the same run.
