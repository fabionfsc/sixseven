# Starts the title with the settings this fork is played with (README.md, "How to run it").
#   scripts\play.ps1 -Exe <path of your own copy's executable>
# -Safe         without the newer, faster ways (the first thing to try when something is wrong)
# -RayTracing   the title's own ray-traced indirect light: lit interiors, about a third slower
# -Build        target\diag (the default, the build all measurements are of) or target\release
# -More         other settings: -More @{SIXSEVEN_PANEL='1'}
# Run it from a normal window, not as administrator: the driver then keeps its shader cache elsewhere.
param(
    [Parameter(Mandatory)][string]$Exe,
    [switch]$Safe,
    [switch]$RayTracing,
    [ValidateSet('diag', 'release')][string]$Build = 'diag',
    [hashtable]$More = @{}
)
$settings = @{
    SIXSEVEN_TEXTURE_NO_WAIT = '1'; SIXSEVEN_RELAY = '2'; SIXSEVEN_WIDE_BACK = '1'; SIXSEVEN_CARD_REHASH_RUNS = '1'
    SIXSEVEN_JOIN_COPIES = '1'; SIXSEVEN_INDIRECT_WINDOW = '1'; SIXSEVEN_RELAY_COPY = '1'; SIXSEVEN_CARD_STEPS = '2'
    SIXSEVEN_INDIRECT_BATCH = '2'; SIXSEVEN_MAP_THREADS = '1'; SIXSEVEN_TITLE_PRIORITIES = '0'; SIXSEVEN_CARD_AWAKE = '1'
    SIXSEVEN_SHOW_AFTER = '1'; SIXSEVEN_AMBIENT = '0.8'; SIXSEVEN_D3D12_DRED = 'light'; SIXSEVEN_SKIP_PIPELINES = 'none'
}
if ($Safe) {
    $settings.SIXSEVEN_UNDER_WIDE = '0'; $settings.SIXSEVEN_LAND_ECHO = '0'
} else {
    $settings.SIXSEVEN_THIN = '1'; $settings.SIXSEVEN_JOIN_PARTS = '8'; $settings.SIXSEVEN_UPLOAD_AHEAD = '1'
}
if ($RayTracing) { $settings.SIXSEVEN_BVH_BUILDER = '1' }
foreach ($k in $More.Keys) { $settings[$k] = $More[$k] }

$sixseven = Join-Path $PSScriptRoot "..\target\$Build\sixseven.exe"
if (-not (Test-Path $sixseven)) { Write-Host "No $sixseven. Build it first (README.md)."; return }
if (-not (Test-Path $Exe)) { Write-Host "No $Exe."; return }
# (Other settings left over in this window go; where your files are stays.)
$paths = 'SIXSEVEN_CONFIG', 'SIXSEVEN_GAME_DIR', 'SIXSEVEN_CACHE_DIR', 'SIXSEVEN_DATA_DIR'
Get-ChildItem Env:SIXSEVEN_* | Where-Object { $_.Name -notin $paths } | ForEach-Object { Remove-Item "Env:$($_.Name)" }
foreach ($k in $settings.Keys) { Set-Item "Env:$k" $settings[$k] }
$Exe = (Resolve-Path $Exe).Path
Push-Location (Join-Path $PSScriptRoot '..')   # sixseven.toml is looked for here
try { & $sixseven run $Exe --execute } finally { Pop-Location }
