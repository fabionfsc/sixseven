# Compatibility entry point for the main development launch script.
param(
    [Parameter(Mandatory)][string]$Exe,
    [switch]$Safe,
    [switch]$RayTracing,
    [ValidateSet('diag', 'release')][string]$Build = 'diag',
    [hashtable]$More = @{}
)
if ($RayTracing) { Write-Warning 'Choose ray-tracing settings in the F10 menu.' }
if ($Safe) { $More['LARP_FRAME_GENERATION'] = 'off' }
& (Join-Path $PSScriptRoot 'play-sixseven.ps1') -Exe $Exe -Build $Build -More $More
