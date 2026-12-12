[CmdletBinding()]
param(
    [switch]$SkipBuild
)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

$repoRoot = Split-Path -Parent $PSScriptRoot
$cargoToml = Join-Path $repoRoot 'Cargo.toml'

# Read the package version from the [package] table, not from dependency entries.
$version = $null
$inPackage = $false
foreach ($line in Get-Content -LiteralPath $cargoToml) {
    if ($line -match '^\s*\[([^\]]+)\]\s*$') {
        $inPackage = $Matches[1] -eq 'package'
        continue
    }
    if ($inPackage -and $line -match '^\s*version\s*=\s*"([^"]+)"\s*$') {
        $version = $Matches[1]
        break
    }
}
if ([string]::IsNullOrWhiteSpace($version)) {
    throw "Could not read the package version from $cargoToml"
}

$stageName = "SLKTR-$version-win-x64"
$distDir = Join-Path $repoRoot 'dist'
$stageDir = Join-Path $distDir $stageName
$zipPath = Join-Path $distDir "$stageName.zip"
$sumsPath = Join-Path $distDir 'SHA256SUMS.txt'
$exePath = Join-Path $repoRoot 'target\release\slktr.exe'

Push-Location $repoRoot
try {
    Write-Host "Packaging SLKTR $version for Windows x64"

    if (-not $SkipBuild) {
        & cargo build --release --locked
        if ($LASTEXITCODE -ne 0) {
            throw "cargo build --release --locked failed with exit code $LASTEXITCODE"
        }
    }
    else {
        Write-Host 'Skipping build (-SkipBuild)'
    }

    if (-not (Test-Path -LiteralPath $exePath -PathType Leaf)) {
        throw "Release executable not found: $exePath"
    }

    $versionInfo = (Get-Item -LiteralPath $exePath).VersionInfo
    if ($versionInfo.ProductName -ne 'SLKTR') {
        throw "Expected ProductName 'SLKTR', found '$($versionInfo.ProductName)'"
    }
    if ($versionInfo.ProductVersion -ne $version) {
        throw "Expected ProductVersion '$version', found '$($versionInfo.ProductVersion)'"
    }
    Write-Host "Verified executable metadata: ProductName=SLKTR ProductVersion=$version"

    New-Item -ItemType Directory -Path $distDir -Force | Out-Null
    foreach ($path in @($stageDir, $zipPath, $sumsPath)) {
        if (Test-Path -LiteralPath $path) {
            Remove-Item -LiteralPath $path -Recurse -Force
        }
    }
    New-Item -ItemType Directory -Path $stageDir | Out-Null

    $requiredFiles = @('README.md', 'CHANGELOG.md', 'LICENSE')
    foreach ($name in $requiredFiles) {
        $source = Join-Path $repoRoot $name
        if (-not (Test-Path -LiteralPath $source -PathType Leaf)) {
            throw "Required release file missing: $source"
        }
        Copy-Item -LiteralPath $source -Destination (Join-Path $stageDir $name)
    }
    Copy-Item -LiteralPath (Join-Path $repoRoot 'assets/fonts/OpenMono-OFL.txt') -Destination $stageDir
    Copy-Item -LiteralPath (Join-Path $repoRoot 'assets/icons/OpenMono-Nerd-Icons-LICENSE.txt') -Destination $stageDir
    Copy-Item -LiteralPath $exePath -Destination (Join-Path $stageDir 'slktr.exe')

    $stagedNames = @('slktr.exe', 'OpenMono-OFL.txt', 'OpenMono-Nerd-Icons-LICENSE.txt') + $requiredFiles
    foreach ($name in $stagedNames) {
        if (-not (Test-Path -LiteralPath (Join-Path $stageDir $name) -PathType Leaf)) {
            throw "Staging failed; missing $name in $stageDir"
        }
    }

    # Isolation smoke test: run from the staged directory with an empty APPDATA and an
    # absolute snapshot path outside the stage.
    $tempRoot = Join-Path ([System.IO.Path]::GetTempPath()) ("slktr-smoke-" + [Guid]::NewGuid().ToString('N'))
    $smokeAppData = Join-Path $tempRoot 'appdata'
    $smokePng = Join-Path $tempRoot 'smoke.png'
    New-Item -ItemType Directory -Path $smokeAppData -Force | Out-Null

    $previousAppData = $env:APPDATA
    try {
        $env:APPDATA = $smokeAppData
        $stagedExe = Join-Path $stageDir 'slktr.exe'
        $arguments = "--snap `"$smokePng`" --size 1600x960 --scale 1"
        $process = Start-Process -FilePath $stagedExe -ArgumentList $arguments -WorkingDirectory $stageDir -PassThru
        if (-not $process.WaitForExit(120000)) {
            $process.Kill()
            throw 'Isolation smoke test timed out after 120 seconds'
        }
        if ($process.ExitCode -ne 0) {
            throw "Isolation smoke test exited with code $($process.ExitCode)"
        }
        if (-not (Test-Path -LiteralPath $smokePng -PathType Leaf)) {
            throw "Isolation smoke test did not write $smokePng"
        }
        if ((Get-Item -LiteralPath $smokePng).Length -le 0) {
            throw "Isolation smoke test wrote an empty snapshot: $smokePng"
        }

        $unexpected = Get-ChildItem -LiteralPath $stageDir -File |
            Where-Object { $stagedNames -notcontains $_.Name }
        if ($unexpected) {
            throw "Isolation smoke test created unexpected files in the stage: $($unexpected.Name -join ', ')"
        }
    }
    finally {
        $env:APPDATA = $previousAppData
        Remove-Item -LiteralPath $tempRoot -Recurse -Force -ErrorAction SilentlyContinue
    }
    Write-Host 'Isolation smoke test passed (clean APPDATA, staged working directory)'

    Add-Type -AssemblyName System.IO.Compression.FileSystem
    [System.IO.Compression.ZipFile]::CreateFromDirectory(
        $stageDir,
        $zipPath,
        [System.IO.Compression.CompressionLevel]::Optimal,
        $true)

    $archive = [System.IO.Compression.ZipFile]::OpenRead($zipPath)
    try {
        $entryNames = @($archive.Entries | ForEach-Object { $_.FullName })
    }
    finally {
        $archive.Dispose()
    }

    $expectedEntries = @(
        "$stageName/slktr.exe",
        "$stageName/README.md",
        "$stageName/CHANGELOG.md",
        "$stageName/LICENSE",
        "$stageName/OpenMono-OFL.txt",
        "$stageName/OpenMono-Nerd-Icons-LICENSE.txt"
    )
    foreach ($entry in $expectedEntries) {
        if ($entryNames -notcontains $entry) {
            throw "Zip is missing expected entry: $entry"
        }
    }

    $hash = (Get-FileHash -LiteralPath $zipPath -Algorithm SHA256).Hash.ToLowerInvariant()
    $sumsLine = "$hash  $stageName.zip"
    [System.IO.File]::WriteAllText($sumsPath, "$sumsLine`n")

    Write-Host ''
    Write-Host "Package:  $zipPath"
    Write-Host "Size:     $((Get-Item -LiteralPath $zipPath).Length) bytes"
    Write-Host "SHA256:   $hash"
    Write-Host 'Contents:'
    foreach ($entry in $entryNames) {
        Write-Host "  $entry"
    }
    Write-Host "Checksums: $sumsPath"
}
finally {
    Pop-Location
}
