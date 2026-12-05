# Starts your own copy of the title on SixSeven with the settings tested on an RTX 4070 SUPER (Series X profile,
# 2560x1440 output, DLSS Quality when NVIDIA Streamline is set up).
#
#   .\scripts\play-sixseven.ps1 -Exe 'D:\MyDump\game_scarlett_master.exe'
#   .\scripts\play-sixseven.ps1 -Exe ... -Dlss off            the title's own upscaling, no DLSS
#   .\scripts\play-sixseven.ps1 -Exe ... -Dlss balanced -FrameGen
#   .\scripts\play-sixseven.ps1 -Exe ... -SeriesS             Series S profile (1280x720 inside, faster, softer)
#   .\scripts\play-sixseven.ps1 -Exe ... -Build diag          diagnostics build (slower; captures, timelines)
#   .\scripts\play-sixseven.ps1 -Exe ... -More @{SIXSEVEN_AMBIENT_SPECULAR='0'}   add or override switches
#   .\scripts\play-sixseven.ps1 -Exe ... -PrepareOnly         translate shaders and compile pipelines, do not start
#   .\scripts\play-sixseven.ps1 -Exe ... -NoPrepare           start at once (the run compiles what is missing: stutter)
#
# Before the title starts, the launcher translates the title's shaders (a few minutes, once per build of SixSeven
# and per set of switches) and compiles every pipeline earlier runs asked for (minutes after a new build or driver,
# seconds otherwise). Both use the very switches of the run: translations made with other switches are not found
# by the run, which then translates and compiles while you play.
#
# Build first (README). Run from a normal window, not as administrator. Each run writes a log to
# %LOCALAPPDATA%\SixSeven\logs. Every SIXSEVEN_... switch is described in a comment where the code reads it.
param(
    [Parameter(Mandatory)][string]$Exe,
    [ValidateSet('diag', 'release')][string]$Build = 'release',
    [switch]$SeriesS,
    # 1440: output and scene 2560x1440 (Series X, the image is patched); 1080to1440: scene 1920x1080 upscaled by
    # the title; 4k: the stock Series X output (3840x2160).
    [ValidateSet('1440', '1080to1440', '4k')][string]$Res = '1440',
    # DLSS Super Resolution in place of the title's upscaling; needs NVIDIA Streamline (README).
    [ValidateSet('off', 'dlaa', 'quality', 'balanced', 'performance')][string]$Dlss = 'balanced',
    # DLSS Frame Generation (RTX 40 or later, hardware-accelerated GPU scheduling on); needs DLSS.
    [switch]$FrameGen,
    # Frames begin every 1/Fps s whatever the title asks (it asks 1/30); the frame time is the layer's limit.
    [ValidateRange(1, 1000)][int]$Fps = 0,
    [switch]$PrepareOnly,
    [switch]$NoPrepare,
    [hashtable]$More = @{}
)
$repo = Split-Path $PSScriptRoot -Parent
$settings = @{
    # Submission and copy machinery
    SIXSEVEN_THIN = '1'; SIXSEVEN_JOIN_PARTS = '8'; SIXSEVEN_RELAY = '2'; SIXSEVEN_RELAY_COPY = '1'; SIXSEVEN_WIDE_BACK = '1'
    SIXSEVEN_CARD_REHASH_RUNS = '1'; SIXSEVEN_JOIN_COPIES = '1'; SIXSEVEN_CARD_STEPS = '2'; SIXSEVEN_CARD_AWAKE = '1'
    SIXSEVEN_CARD_BUFFERS_MIN_KB = '64'; SIXSEVEN_INDIRECT_WINDOW = '1'; SIXSEVEN_INDIRECT_BATCH = '2'
    SIXSEVEN_UPLOAD_AHEAD = '1'; SIXSEVEN_SHOW_AFTER = '1'; SIXSEVEN_MAP_THREADS = '1'
    # Shader writes into big write-combined copies stay on the card (-5 ms a frame)
    SIXSEVEN_WC_NO_BACK = '1'; SIXSEVEN_WC_NO_BACK_MIN_KB = '1024'
    # The title's page-mapping copies kept without Windows views (no cutscene freezes at scene cuts)
    SIXSEVEN_SOFT_VIEWS = 'copies'
    # Textures: pool with no blocks made ahead, 16 ms a pass, no catch-up, levels not on demand (sharp)
    SIXSEVEN_TEXTURE_POOL = '1'; SIXSEVEN_RIPE_BLOCKS = '0'; SIXSEVEN_TEXTURE_NO_WAIT = '1'; SIXSEVEN_TEXTURE_CATCHUP = '0'
    SIXSEVEN_TEXTURE_STAGE_MS = '16'; SIXSEVEN_LEVELS_ON_DEMAND = '0'
    SIXSEVEN_PRELUDE_UPLOADS = '1'; SIXSEVEN_SHOW_NEW_LATER = '1'; SIXSEVEN_POOL_SMALL = '0'; SIXSEVEN_TABLED_REREAD = '1'
    SIXSEVEN_QUEUE_HOST_TEXTURES = '0'
    # A frame's texture passes within 8 ms together; helpers woken at each submission's start (PR #13)
    SIXSEVEN_TEXSPK_PASS_MS = '8'; SIXSEVEN_PASSES_HOT = '1'
    SIXSEVEN_SUBMIT_SPLIT = '1'; SIXSEVEN_ASK_FIRST = '1'; SIXSEVEN_OFF_LINE = '1'
    # Write faults without the guards' lock (issue #8): title threads waited 13-17 ms a frame; 2-3 % faster
    SIXSEVEN_FAULT_UNLOCKED = '1'
    # Stores into guarded memory done beside the guard; blocks written again and again left open for 50 ms
    # (2026-11-28: waits for the guards 8.7 -> 2.5 ms a frame, changes of protection 14.3 -> 8.7 ms)
    SIXSEVEN_STORE_BESIDE = '1'; SIXSEVEN_GUARD_HOT = '50'
    # Descriptor heaps' records
    SIXSEVEN_HEAP_SYNC_FIRST = '1'; SIXSEVEN_SYNC_IN_PLACE = '1'; SIXSEVEN_SPANS_QUICK = '1'; SIXSEVEN_SYNC_FINE = '1'
    SIXSEVEN_HEAP_SYNC_AT_SUBMIT = '1'
    # The layer's own threads that a frame waits for run above normal priority (one run each: cutscene frame time
    # mean 37.2 -> 36.6 ms, worst second 74.8 -> 63.8, median unchanged)
    SIXSEVEN_HELPER_PRIORITY = '1'
    # Light without the title's ray tracing: an estimate of indirect light and of reflections
    SIXSEVEN_AMBIENT = '0.8'; SIXSEVEN_AMBIENT_AIR = '1.5'; SIXSEVEN_AMBIENT_SPECULAR = '1'
    # Pixel programs keep the console's early depth test
    SIXSEVEN_EARLY_DEPTH = '1'
    # Left out: the decal heap's defragmentation (5.6 ms of GPU a frame) and the heat-haze pass (smeared blocks)
    SIXSEVEN_LEAVE_OUT = '02384a60fda6f2d0,731a39171b568298'
    # Pipelines the title makes are written down, so `sixseven warm` can make them ahead
    SIXSEVEN_PIPELINE_BOOK = '1'
}
if (-not $SeriesS) {
    if ($Res -eq '1440') { $settings.SIXSEVEN_NATIVE_1440P = '1' }
    elseif ($Res -eq '1080to1440') { $settings.SIXSEVEN_RENDER_1080P = '1' }
}
if ($Dlss -ne 'off') {
    $sl = if ($env:SIXSEVEN_STREAMLINE_DIR) { $env:SIXSEVEN_STREAMLINE_DIR } else { 'C:\dev\sdk\streamline-sdk-v2.14.16\bin\x64' }
    if (Test-Path (Join-Path $sl 'sl.interposer.dll')) {
        $settings.SIXSEVEN_DLSS = '1'; $settings.SIXSEVEN_DLSS_MODE = $Dlss; $settings.SIXSEVEN_STREAMLINE_DIR = $sl
        if ($FrameGen) { $settings.SIXSEVEN_FRAMEGEN = '1' }
    } else {
        Write-Host "No NVIDIA Streamline in $sl (set SIXSEVEN_STREAMLINE_DIR, see README): running without DLSS."
    }
}
if ($Fps -gt 0) { $settings.SIXSEVEN_FRAME_INTERVAL_US = [string][int][math]::Round(1000000 / $Fps) }
foreach ($k in $More.Keys) { $settings[$k] = $More[$k] }
$console = if ($SeriesS) { 'series-s' } else { 'series-x' }

$sixseven = Join-Path $repo "target\$Build\sixseven.exe"
if (-not (Test-Path $sixseven)) { Write-Host "No $sixseven. Build it first (README)."; return }
if (-not (Test-Path -LiteralPath $Exe)) { Write-Host "No $Exe."; return }
# A folder in place of the executable: the one .exe in it (of several, the one whose name begins with 'game').
if (Test-Path -LiteralPath $Exe -PathType Container) {
    $found = @(Get-ChildItem -LiteralPath $Exe -Filter *.exe -File)
    if ($found.Count -gt 1) { $found = @($found | Where-Object Name -like 'game*') }
    if ($found.Count -ne 1) { Write-Host "$Exe is a folder without one clear executable: give the title's .exe."; return }
    $Exe = $found[0].FullName
}
# Switches left over in this window are cleared; path settings stay (sixseven.toml gives them otherwise).
$paths = 'SIXSEVEN_CONFIG', 'SIXSEVEN_GAME_DIR', 'SIXSEVEN_CACHE_DIR', 'SIXSEVEN_DATA_DIR', 'SIXSEVEN_STREAMLINE_DIR'
Get-ChildItem Env:SIXSEVEN_* -ErrorAction SilentlyContinue | Where-Object { $_.Name -notin $paths } | ForEach-Object { Remove-Item "Env:$($_.Name)" }
foreach ($k in $settings.Keys) { Set-Item "Env:$k" $settings[$k] }

$logs = Join-Path $env:LOCALAPPDATA 'SixSeven\logs'; New-Item -ItemType Directory -Force $logs | Out-Null
if (-not $NoPrepare) {
    # The tools cannot ask the card as a run does: NVIDIA and Intel cards run waves of 32 lanes, AMD cards the
    # console's 64 (no setting). With several cards the run uses the fast one, which an NVIDIA card is taken to be.
    $cards = @(Get-CimInstance Win32_VideoController -ErrorAction SilentlyContinue | ForEach-Object Name)
    if ($cards -match 'NVIDIA' -or -not ($cards -match 'AMD|Radeon')) { $env:SIXSEVEN_HOST_WAVE = '32' }
    Push-Location $repo
    try {
        # Shaders: once per build and per set of switches (some change a translation; what is translated
        # already is found again, so a needless pass costs half a minute).
        $runtimeHash = (Get-FileHash -LiteralPath $sixseven -Algorithm SHA256).Hash
        $gameDir = Split-Path -Parent $Exe
        $stamp = "$runtimeHash $gameDir $env:SIXSEVEN_HOST_WAVE " + (($settings.GetEnumerator() | Sort-Object Name | ForEach-Object { "$($_.Name)=$($_.Value)" }) -join ' ')
        $cachePrefix = 'cache_dir   : '
        $configLines = & $sixseven config
        $cacheLine = $configLines | Where-Object { $_.StartsWith($cachePrefix, [StringComparison]::Ordinal) } | Select-Object -First 1
        $stampFile = if ($LASTEXITCODE -eq 0 -and $cacheLine -and $cacheLine.Length -gt $cachePrefix.Length) {
            $cacheDir = [IO.Path]::GetFullPath([IO.Path]::Combine($repo, $cacheLine.Substring($cachePrefix.Length)))
            Join-Path $cacheDir 'shaders\script-prepared.txt'
        }
        if (-not $stampFile -or (Get-Content -LiteralPath $stampFile -Raw -ErrorAction SilentlyContinue) -ne $stamp) {
            Write-Host 'Translating the title''s shaders (once per build: a few minutes, up to 15 on a first install; it uses the processor, not the card)...'
            & $sixseven shaders $gameDir 2>&1 | ForEach-Object { $l = "$_"; if ($l -match '^\d+ shaders in the cache') { Write-Host "  $l" } elseif ($l -notmatch '^\d{4}-\d\d-\d\dT') { $l } } | Select-Object -Last 3
            if ($LASTEXITCODE -eq 0 -and $stampFile) { [IO.File]::WriteAllText($stampFile, $stamp) }
        }
        Write-Host 'Compiling the pipelines earlier runs asked for (seconds, or minutes after a new build or driver)...'
        & $sixseven warm 2>&1 | ForEach-Object { $l = "$_"; if ($l -match '^\d+ of \d+') { Write-Host "  $l" } elseif ($l -notmatch '^\d{4}-\d\d-\d\dT') { $l } } | Select-Object -Last 2
    } finally { Pop-Location; Remove-Item Env:SIXSEVEN_HOST_WAVE -ErrorAction SilentlyContinue }
}
if ($PrepareOnly) { return }
$log = Join-Path $logs ('sixseven-{0:yyyyMMdd-HHmmss}.log' -f (Get-Date))
$writer = [IO.StreamWriter]::new($log, $false, [Text.UTF8Encoding]::new($false)); $writer.AutoFlush = $true
$writer.WriteLine("# console=$console build=$Build switches: " + (($settings.GetEnumerator() | Sort-Object Name | ForEach-Object { "$($_.Name)=$($_.Value)" }) -join ' '))
Write-Host "Log: $log"
Push-Location $repo   # sixseven.toml is read from here
try { & $sixseven run $Exe --console $console --execute 2>&1 | ForEach-Object { $line = "$_"; $writer.WriteLine($line); $line } }
finally { Pop-Location; $writer.Dispose() }
