# Exercise the installer using a synthetic package and signature results.
$ErrorActionPreference = 'Stop'
$root = Join-Path ([IO.Path]::GetTempPath()) ('sixseven-sdk-test-' + [Guid]::NewGuid().ToString('N'))
$install = Join-Path $root 'install'
$target = Join-Path $install 'D3D12'
$dll = Join-Path $target 'D3D12Core.dll'
$license = Join-Path $target 'LICENSE.txt'
$fixturePackage = Join-Path $root 'fixture.nupkg'
$fetcher = Join-Path $PSScriptRoot 'get-d3d12.ps1'
$fixture = @{
    Package = $fixturePackage
    Dll = $dll
    ExpectedRuntime = $null
    FailDownload = $false
    SignatureStatus = 'Valid'
    Subject = 'CN=Test, O=Microsoft Corporation'
}

function Assert-Content([string]$path, [string]$expected) {
    if ([IO.File]::ReadAllText($path) -cne $expected) {
        throw "Unexpected contents of $path"
    }
}

$download = {
    param([switch]$UseBasicParsing, [string]$Uri, [string]$OutFile)
    if ($fixture.FailDownload) { throw 'Synthetic download failure' }
    [IO.File]::Copy($fixture.Package, $OutFile)
}
Set-Item Function:Invoke-WebRequest $download.GetNewClosure()

$checkSignature = {
    param([string]$LiteralPath)
    if ([IO.File]::ReadAllText($LiteralPath) -cne 'new runtime') { throw 'Unexpected staged runtime' }
    if ($fixture.ExpectedRuntime) {
        if ([IO.File]::ReadAllText($fixture.Dll) -cne $fixture.ExpectedRuntime) {
            throw 'Existing runtime changed before signature verification'
        }
    } elseif (Test-Path -LiteralPath $fixture.Dll) {
        throw 'Runtime appeared before signature verification'
    }
    [pscustomobject]@{
        Status = $fixture.SignatureStatus
        SignerCertificate = [pscustomobject]@{ Subject = $fixture.Subject }
    }
}
Set-Item Function:Get-AuthenticodeSignature $checkSignature.GetNewClosure()

try {
    $payload = Join-Path $root 'payload'
    New-Item -ItemType Directory -Path $payload | Out-Null
    [IO.File]::WriteAllText((Join-Path $payload 'D3D12Core.dll'), 'new runtime')
    [IO.File]::WriteAllText((Join-Path $payload 'LICENSE.txt'), 'new license')
    Add-Type -AssemblyName System.IO.Compression, System.IO.Compression.FileSystem
    $zip = [IO.Compression.ZipFile]::Open($fixturePackage, [IO.Compression.ZipArchiveMode]::Create)
    try {
        [IO.Compression.ZipFileExtensions]::CreateEntryFromFile($zip, (Join-Path $payload 'D3D12Core.dll'), 'build/native/bin/x64/D3D12Core.dll') | Out-Null
        [IO.Compression.ZipFileExtensions]::CreateEntryFromFile($zip, (Join-Path $payload 'LICENSE.txt'), 'LICENSE.txt') | Out-Null
    } finally { $zip.Dispose() }

    & $fetcher -Dir $install
    Assert-Content $dll 'new runtime'
    Assert-Content $license 'new license'

    [IO.File]::WriteAllText($dll, 'old runtime')
    [IO.File]::WriteAllText($license, 'old license')
    $fixture.ExpectedRuntime = 'old runtime'
    foreach ($case in 'download', 'signature', 'publisher') {
        $fixture.FailDownload = $case -eq 'download'
        $fixture.SignatureStatus = if ($case -eq 'publisher') { 'Valid' } else { 'NotSigned' }
        $fixture.Subject = 'CN=Test, O=Microsoft Corporation Example'
        $failure = $null
        try { & $fetcher -Dir $install } catch { $failure = $_ }
        $expected = if ($fixture.FailDownload) { '*Synthetic download failure*' } else { '*validly signed by Microsoft*' }
        if ($failure -notlike $expected) { throw "Unexpected result for ${case}: $failure" }
        Assert-Content $dll 'old runtime'
        Assert-Content $license 'old license'
        if (Get-ChildItem -LiteralPath $install -Force -Filter '.d3d12-install-*') {
            throw 'Staging folder was left behind'
        }
    }

    $fixture.FailDownload = $false
    $fixture.SignatureStatus = 'Valid'
    $fixture.Subject = 'CN=Test, O=Microsoft Corporation'
    & $fetcher -Dir $install
    Assert-Content $dll 'new runtime'
    Assert-Content $license 'new license'
    if (Get-ChildItem -LiteralPath $install -Force -Filter '.d3d12-install-*') {
        throw 'Staging folder was left behind'
    }
    Write-Host 'Agility SDK installer tests passed'
} finally {
    Remove-Item -LiteralPath $root -Recurse -Force -ErrorAction SilentlyContinue
}
