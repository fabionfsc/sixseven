# Fetches Microsoft's D3D12 Agility SDK runtime (D3D12Core.dll) for Windows 10.
#
# Windows 10's built-in Direct3D 12 stops at Shader Model 6.5 and refuses the root signatures with directly
# indexed descriptor heaps that every translated shader uses ("Unsupported bit-flag set (root signature flags
# c00)"). sixseven.exe exports D3D12SDKVersion and D3D12SDKPath (apps\sixseven\src\agility.rs), so Direct3D 12
# loads a newer runtime from a D3D12 folder beside it when there is one. Windows 11 needs none of this.
#
#   .\scripts\get-d3d12.ps1                 into agility\D3D12 (git-ignored; build-launcher.ps1 -Package copies it)
#   .\scripts\get-d3d12.ps1 -Dir <folder>   into <folder>\D3D12, e.g. the folder of the SixSeven runtime
#
# The package comes from nuget.org (Microsoft.Direct3D.D3D12, about 20 MB); the DLL is kept only when it is
# validly signed by Microsoft. The version must match D3D12SDKVersion in agility.rs (1.620.x = 620).
param(
    [string]$Dir,
    [string]$Version = '1.620.2'
)
$ErrorActionPreference = 'Stop'
$repo = Split-Path $PSScriptRoot -Parent
if (-not $Dir) { $Dir = Join-Path $repo 'agility' }
$Dir = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($Dir)
$target = Join-Path $Dir 'D3D12'

function Install-File([string]$source, [string]$destination) {
    if ([IO.File]::Exists($destination)) {
        [IO.File]::Replace($source, $destination, [NullString]::Value)
    } else {
        [IO.File]::Move($source, $destination)
    }
}

# Stage beside the target so the final file move stays on the same volume.
# The packaging script copies D3D12 itself, so it cannot include this stage.
$stage = Join-Path $Dir ('.d3d12-install-' + [Guid]::NewGuid().ToString('N'))
$url = "https://api.nuget.org/v3-flatcontainer/microsoft.direct3d.d3d12/$Version/microsoft.direct3d.d3d12.$Version.nupkg"
$package = Join-Path $stage 'runtime.nupkg'
$stagedDll = Join-Path $stage 'D3D12Core.dll'
$stagedLicense = Join-Path $stage 'LICENSE.txt'
New-Item -ItemType Directory -Path $stage | Out-Null
try {
    Write-Host "Microsoft's Direct3D 12 runtime $Version (the D3D12 Agility SDK) from nuget.org"
    Invoke-WebRequest -UseBasicParsing -Uri $url -OutFile $package
    Add-Type -AssemblyName System.IO.Compression.FileSystem
    $zip = [IO.Compression.ZipFile]::OpenRead($package)
    try {
        foreach ($name in 'D3D12Core.dll', 'LICENSE.txt') {
            $path = if ($name -like '*.dll') { "build/native/bin/x64/$name" } else { $name }
            $entry = $zip.Entries | Where-Object FullName -eq $path
            if (-not $entry) { throw "the package has no $path" }
            [IO.Compression.ZipFileExtensions]::ExtractToFile($entry, (Join-Path $stage $name), $false)
        }
    } finally { $zip.Dispose() }
    $signature = Get-AuthenticodeSignature -LiteralPath $stagedDll
    if ($signature.Status -ne 'Valid' -or $signature.SignerCertificate.Subject -notmatch '(?:^|,\s*)O=Microsoft Corporation(?:,|$)') {
        throw "D3D12Core.dll is not validly signed by Microsoft ($($signature.Status)); the existing runtime was not replaced"
    }

    New-Item -ItemType Directory -Force -Path $target | Out-Null
    $dll = Join-Path $target 'D3D12Core.dll'
    Install-File $stagedLicense (Join-Path $target 'LICENSE.txt')
    Install-File $stagedDll $dll
    $installed = Get-Item -LiteralPath $dll
    Write-Host ('  {0}  {1:N1} MB, version {2}, signed by Microsoft' -f $dll, ($installed.Length / 1MB),
        $installed.VersionInfo.FileVersion)
} finally { Remove-Item -LiteralPath $stage -Recurse -Force -ErrorAction SilentlyContinue }
