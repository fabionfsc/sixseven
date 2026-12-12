# Builds the launcher (launcher\Launcher.cs) into target\launcher\sixlauncher.exe with the C# compiler of the
# .NET Framework that Windows 10 and 11 have; nothing to install.
#   .\scripts\build-launcher.ps1
#   .\scripts\build-launcher.ps1 -Test       runs the launcher tests
#   .\scripts\build-launcher.ps1 -Package     also builds sixseven.exe (profile dist: one optimized unit, x86-64-v3; without this PC's paths in it)
#                                             and puts both, a README.txt and the licence into
#                                             target\sixseven-windows-x64 and its .zip
param([switch]$Package, [switch]$Test)
$ErrorActionPreference = 'Stop'
$repo = Split-Path $PSScriptRoot -Parent
$csc = Join-Path $env:WINDIR 'Microsoft.NET\Framework64\v4.0.30319\csc.exe'
if (-not (Test-Path $csc)) { throw "No $csc (the .NET Framework 4 compiler)." }
$out = Join-Path $repo 'target\launcher'
New-Item -ItemType Directory -Force $out | Out-Null
$exe = Join-Path $out 'sixlauncher.exe'
$icon = Join-Path $repo 'launcher\sixseven.ico'
$controls = Join-Path $repo 'docs\controls.example.ini'
$graffiti = Join-Path $repo 'launcher\sixseven-graffiti.png'
& $csc -nologo "-win32icon:$icon" "-resource:$graffiti,SixSeven.Graffiti.png" "-resource:$controls,SixSeven.Controls.ini" -target:winexe -platform:x64 -optimize+ "-out:$exe" -r:System.dll -r:System.Drawing.dll -r:System.Windows.Forms.dll -r:System.Xml.dll (Join-Path $repo 'launcher\Launcher.cs')
if ($LASTEXITCODE -ne 0) { throw 'the launcher did not compile' }
"built $exe"
if ($Test) {
    $startup = Start-Process -FilePath $exe -ArgumentList '--check-startup' -PassThru
    if (-not $startup.WaitForExit(30000)) {
        $startup.Kill()
        throw 'the launcher did not open and close its window within 30 seconds'
    }
    if ($startup.ExitCode -ne 0) {
        $startupLog = Join-Path $env:LOCALAPPDATA 'SixSeven\logs\launcher-startup.log'
        if (Test-Path $startupLog) { Get-Content $startupLog -Tail 30 }
        throw "the launcher startup check failed ($($startup.ExitCode))"
    }
    'Launcher startup check passed.'
    $testExe = Join-Path $out 'launcher-tests.exe'
    & $csc -nologo "-resource:$controls,SixSeven.Controls.ini" -target:exe -platform:x64 -optimize+ "-out:$testExe" -main:SixSeven.LauncherTests -r:System.dll -r:System.Drawing.dll -r:System.Windows.Forms.dll -r:System.Xml.dll (Join-Path $repo 'launcher\Launcher.cs') (Join-Path $repo 'launcher\LauncherTests.cs')
    if ($LASTEXITCODE -ne 0) { throw 'the launcher tests did not compile' }
    & $testExe
    if ($LASTEXITCODE -ne 0) { throw 'the launcher tests failed' }
}
if ($Package) {
    # The layer, built here so that no path of this PC is left in the program (the compiler writes source paths
    # into it for its error messages): into a target folder of its own, so the usual one keeps its build.
    $previousBuild = $env:LARP_BUILD
    $manifest = Get-Content (Join-Path $repo 'apps\sixseven\Cargo.toml') -Raw
    $env:LARP_BUILD = [regex]::Match($manifest, '(?m)^version = "([^"]+)"').Groups[1].Value
    if (-not $env:LARP_BUILD) { throw 'Runtime package version is missing.' }
    $env:RUSTFLAGS = "--remap-path-prefix=$($env:USERPROFILE)=~ --remap-path-prefix=$repo=. -C target-cpu=x86-64-v3"
    Push-Location $repo
    # (cargo writes its progress to the error stream: that must not end this script)
    $ErrorActionPreference = 'Continue'
    try { & cargo build --profile dist --locked -p sixseven --target-dir (Join-Path $repo 'target\dist'); $built = $LASTEXITCODE }
    finally { Pop-Location; Remove-Item Env:RUSTFLAGS; $env:LARP_BUILD = $previousBuild; $ErrorActionPreference = 'Stop' }
    if ($built -ne 0) { throw 'the layer did not build' }
    $sixseven = Join-Path $repo 'target\dist\dist\sixseven.exe'
    $launcherVersion = [Diagnostics.FileVersionInfo]::GetVersionInfo($exe)
    $runtimeVersion = [Diagnostics.FileVersionInfo]::GetVersionInfo($sixseven)
    if ($launcherVersion.ProductVersion -ne $runtimeVersion.ProductVersion -or $launcherVersion.FileVersion -ne $runtimeVersion.FileVersion) {
        throw "Executable version mismatch (launcher $($launcherVersion.ProductVersion) / $($launcherVersion.FileVersion), runtime $($runtimeVersion.ProductVersion) / $($runtimeVersion.FileVersion))."
    }
    $dir = Join-Path $repo 'target\sixseven-windows-x64'
    Remove-Item -Recurse -Force $dir -ErrorAction SilentlyContinue
    New-Item -ItemType Directory -Force $dir | Out-Null
    Copy-Item $exe $dir
    Copy-Item $sixseven (Join-Path $dir 'sixseven.exe')
    Copy-Item (Join-Path $repo 'launcher\README.txt') $dir
    # One file carries the project license, source notices, and dependency licenses.
    $licenseParts = @(
        'LICENSE', 'NOTICE.md', 'crates\larp-gpu\d3d12ma\LICENSE.txt',
        'crates\larp-gpu\d3d12ma\NOTICES.txt', 'crates\larp-gpu\src\nis\LICENSE.txt'
    )
    $license = ($licenseParts | ForEach-Object { Get-Content -LiteralPath (Join-Path $repo $_) -Raw -Encoding UTF8 }) -join "`r`n`r`n"
    [IO.File]::WriteAllText((Join-Path $dir 'LICENSE'), $license, [Text.UTF8Encoding]::new($false))
    $zip = "$dir.zip"
    Remove-Item $zip -ErrorAction SilentlyContinue
    Compress-Archive -Path (Join-Path $dir '*') -DestinationPath $zip
    Get-ChildItem $dir, $zip -File | ForEach-Object { '{0,12:N0}  {1}  {2}' -f $_.Length, (Get-FileHash $_.FullName -Algorithm SHA256).Hash, $_.Name }
}
