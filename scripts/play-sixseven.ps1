# Starts your own copy of the title with the Preview 36 runtime.
# Run with -PrepareOnly to check paths without starting the title.
param(
    [Parameter(Mandatory)][string]$Exe,
    [ValidateSet('diag', 'release')][string]$Build = 'release',
    [switch]$SeriesS,
    [ValidateSet('1440', '1080to1440', '4k')][string]$Res = '1440',
    [ValidateSet('off', 'dlaa', 'quality', 'balanced', 'performance')][string]$Dlss = 'balanced',
    [switch]$FrameGen,
    [ValidateRange(1, 1000)][int]$Fps,
    [switch]$PrepareOnly,
    [switch]$NoPrepare,
    [hashtable]$More = @{}
)
$ErrorActionPreference = 'Stop'
$repo = Split-Path $PSScriptRoot -Parent
$runtime = Join-Path $repo "target/$Build/sixseven.exe"
if (-not (Test-Path -LiteralPath $runtime -PathType Leaf)) { throw "Build $runtime first." }

$title = Get-Item -LiteralPath $Exe
if ($title.PSIsContainer) {
    $found = @(Get-ChildItem -LiteralPath $title.FullName -Filter *.exe -File)
    if ($found.Count -gt 1) { $found = @($found | Where-Object Name -like 'game*') }
    if ($found.Count -ne 1) { throw 'Choose the title executable directly.' }
    $title = $found[0]
}
$console = if ($SeriesS) { 'series-s' } else { 'series-x' }
$settings = @{
    LARP_GAME_DIR = $title.DirectoryName
    LARP_RESOLUTION = if ($SeriesS) { '1920x1080' } elseif ($Res -eq '4k') { '3840x2160' } else { '2560x1440' }
    LARP_UPSCALER = 'off'
    LARP_FRAME_GENERATION = 'off'
}
$streamline = if ($env:LARP_STREAMLINE_DIR) { $env:LARP_STREAMLINE_DIR } else { $env:SIXSEVEN_STREAMLINE_DIR }
$models = if ($env:LARP_DLSS_PATH) { $env:LARP_DLSS_PATH } else { $streamline }
if ($Dlss -ne 'off' -and $models -and (Test-Path -LiteralPath $models -PathType Container)) {
    $settings.LARP_UPSCALER = 'dlss'
    $settings.LARP_DLSS_PATH = $models
    $settings.LARP_UPSCALER_SCALE = if ($Dlss -eq 'dlaa') { 'native' } else { $Dlss }
}
if ($Res -eq '1080to1440' -and -not $SeriesS) {
    if ($settings.LARP_UPSCALER -eq 'off') { throw '1080to1440 requires a configured upscaler.' }
    $settings.LARP_UPSCALER_SCALE = '0.75'
}
if ($FrameGen) {
    if ($settings.LARP_UPSCALER -ne 'dlss') { throw 'DLSS Frame Generation requires DLSS upscaling.' }
    $settings.LARP_FRAME_GENERATOR = 'dlss'
    $settings.LARP_FRAME_GENERATION = '2x'
}
if ($Fps -gt 0) { $settings.LARP_FRAME_RATE = [string]$Fps }
foreach ($key in $More.Keys) {
    if ($key -notmatch '^LARP_[A-Z0-9_]+$') { throw "Unknown switch namespace: $key. Use LARP_* settings." }
    $settings[$key] = [string]$More[$key]
}
$previous = @{}
try {
    foreach ($key in $settings.Keys) {
        $previous[$key] = [Environment]::GetEnvironmentVariable($key)
        [Environment]::SetEnvironmentVariable($key, $settings[$key])
    }
    if ($PrepareOnly) {
        & $runtime config
    } else {
        $logs = Join-Path $env:LOCALAPPDATA 'SixSeven/logs'
        New-Item -ItemType Directory -Force $logs | Out-Null
        $log = Join-Path $logs ('sixseven-{0:yyyyMMdd-HHmmss}-{1}.log' -f (Get-Date), [Guid]::NewGuid().ToString('N'))
        Write-Host "Log: $log"
        # Windows PowerShell wraps native stderr in an ErrorRecord.
        $ErrorActionPreference = 'Continue'
        & $runtime run $title.FullName --console $console --execute 2>&1 |
            ForEach-Object { [string]$_ } | Tee-Object -FilePath $log
        $ErrorActionPreference = 'Stop'
    }
    if ($LASTEXITCODE -ne 0) { throw "SixSeven exited with code $LASTEXITCODE." }
} finally {
    foreach ($key in $previous.Keys) { [Environment]::SetEnvironmentVariable($key, $previous[$key]) }
}
