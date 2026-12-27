[CmdletBinding()]
param(
    [switch]$SkipBuild
)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

$repoRoot = Split-Path -Parent $PSScriptRoot
$cargoToml = Join-Path $repoRoot 'Cargo.toml'

# Read the package version from the workspace package table, not from dependency entries.
$version = $null
$inPackage = $false
foreach ($line in Get-Content -LiteralPath $cargoToml) {
    if ($line -match '^\s*\[([^\]]+)\]\s*$') {
        $inPackage = $Matches[1] -eq 'package' -or $Matches[1] -eq 'workspace.package'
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

$stageName = "SLKTR-$version-windows-x64"
$distDir = Join-Path $repoRoot 'dist'
$stageRoot = Join-Path $distDir ([Guid]::NewGuid().ToString('N'))
$stageDir = Join-Path $stageRoot $stageName
$zipPath = Join-Path $distDir "$stageName.zip"
$sumsPath = Join-Path $distDir 'SHA256SUMS.txt'
$releaseDir = Join-Path $repoRoot 'target\release'
$exePath = Join-Path $releaseDir 'slktr.exe'
$toolNames = @('slktr-cli', 'slktr-mcp')
$exeNames = @('slktr.exe') + @($toolNames | ForEach-Object { "$_.exe" })

# slktr-mcp keeps stdout for its protocol and prints the version to stderr, so read both.
function Assert-ToolVersion([string]$Path, [string]$Name) {
    $info = [System.Diagnostics.ProcessStartInfo]::new($Path, '--version')
    $info.UseShellExecute = $false
    $info.RedirectStandardOutput = $true
    $info.RedirectStandardError = $true
    $process = [System.Diagnostics.Process]::Start($info)
    $stdout = $process.StandardOutput.ReadToEndAsync()
    $stderr = $process.StandardError.ReadToEndAsync()
    if (-not $process.WaitForExit(30000)) {
        $process.Kill()
        throw "$Name --version timed out"
    }
    $text = ($stdout.Result + $stderr.Result).Trim()
    if ($process.ExitCode -ne 0 -or $text -cne "$Name $version") {
        throw "Expected '$Name $version' from --version, got '$text' (exit code $($process.ExitCode))"
    }
    Write-Host "Verified $text"
}

Push-Location $repoRoot
try {
    Write-Host "Packaging SLKTR $version for Windows x64"

    if (-not $SkipBuild) {
        & (Join-Path $PSScriptRoot 'build-release.ps1')
        if ($LASTEXITCODE -ne 0) {
            throw "build-release.ps1 failed with exit code $LASTEXITCODE"
        }
    }
    else {
        Write-Host 'Skipping build (-SkipBuild)'
    }

    foreach ($name in $exeNames) {
        $path = Join-Path $releaseDir $name
        if (-not (Test-Path -LiteralPath $path -PathType Leaf)) {
            throw "Release executable not found: $path"
        }
    }

    $versionInfo = (Get-Item -LiteralPath $exePath).VersionInfo
    if ($versionInfo.ProductName -ne 'SLKTR') {
        throw "Expected ProductName 'SLKTR', found '$($versionInfo.ProductName)'"
    }
    if ($versionInfo.ProductVersion -ne $version) {
        throw "Expected ProductVersion '$version', found '$($versionInfo.ProductVersion)'"
    }
    Write-Host "Verified executable metadata: ProductName=SLKTR ProductVersion=$version"
    foreach ($name in $toolNames) {
        Assert-ToolVersion (Join-Path $releaseDir "$name.exe") $name
    }

    New-Item -ItemType Directory -Path $distDir -Force | Out-Null
    New-Item -ItemType Directory -Path $stageDir -Force | Out-Null

    $requiredFiles = @('README.md', 'CHANGELOG.md')
    foreach ($name in $requiredFiles) {
        $source = Join-Path $repoRoot $name
        if (-not (Test-Path -LiteralPath $source -PathType Leaf)) {
            throw "Required release file missing: $source"
        }
        Copy-Item -LiteralPath $source -Destination (Join-Path $stageDir $name)
    }
    & python (Join-Path $PSScriptRoot 'build_manual.py') (Join-Path $stageDir 'Manual.html')
    if ($LASTEXITCODE -ne 0) { throw 'Could not build Manual.html (needs Python 3)' }
    # Keep the upstream notices intact in separate sections of the release license.
    $licenseSources = [ordered]@{
        'SLKTR - MIT' = 'LICENSE'
        'OpenMono font - SIL Open Font License 1.1' = 'assets/fonts/OpenMono-OFL.txt'
        'OpenMono Nerd icon glyphs - Apache License 2.0' = 'assets/icons/OpenMono-Nerd-Icons-LICENSE.txt'
    }
    $sections = foreach ($title in $licenseSources.Keys) {
        $text = [IO.File]::ReadAllText((Join-Path $repoRoot $licenseSources[$title]))
        if ([string]::IsNullOrWhiteSpace($text)) { throw "Empty license: $title" }
        "=== $title ===`r`n`r`n$text"
    }
    [IO.File]::WriteAllText((Join-Path $stageDir 'LICENSE'), ($sections -join "`r`n`r`n"))
    foreach ($name in $exeNames) {
        Copy-Item -LiteralPath (Join-Path $releaseDir $name) -Destination (Join-Path $stageDir $name)
    }

    # The app embeds its UI. Besides the three programs, only verified samples and documentation ship.
    $allowedRootFiles = $exeNames + @('LICENSE', 'Manual.html') + $requiredFiles
    $stagedFiles = $allowedRootFiles
    $presets = [ordered]@{
        reggae = 'Reggae'; roots = 'Roots'; steppers = 'Steppers'; grime = 'Grime'
        'uk-garage' = 'UK Garage'; 'wheels-fx' = 'Wheels + FX'
    }
    $hashes = @{}
    foreach ($id in $presets.Keys) {
        $name = $presets[$id]
        $manifest = Join-Path $repoRoot "assets/sample-kits/manifests/$id.json"
        $bank = Get-Content -LiteralPath $manifest -Raw -Encoding UTF8 | ConvertFrom-Json
        if ($bank.id -cne $id -or $bank.name -cne $name -or $bank.pads.Count -ne 16 -or $bank.groups.Count -ne 4) {
            throw "Invalid preset: $id"
        }
        $folder = "Library/Presets/$name"
        New-Item -ItemType Directory -Path (Join-Path $stageDir $folder) -Force | Out-Null
        for ($i = 0; $i -lt 16; $i++) {
            $pad = $bank.pads[$i]
            $expected = '{0:00} - {1}.flac' -f ($i + 1), $pad.name
            if ($pad.slot -ne $i -or $pad.file -ne $expected -or $pad.file -match '[/\\]') {
                throw "Invalid preset path or slot: $($pad.file)"
            }
            $relative = "$folder/$($pad.file)"
            $destination = Join-Path $stageDir $relative
            Copy-Item -LiteralPath (Join-Path $repoRoot "assets/presets/$name/$($pad.file)") -Destination $destination
            $digest = (Get-FileHash -LiteralPath $destination -Algorithm SHA256).Hash
            if ($digest -ne $pad.sha256 -or $hashes.ContainsKey($digest)) {
                throw "Duplicate or outdated preset audio: $relative"
            }
            $hashes[$digest] = $true
            $stagedFiles += $relative
        }
    }
    foreach ($name in @('CREDITS.txt', 'PADS.md', 'PRESETS.md')) {
        Copy-Item -LiteralPath (Join-Path $repoRoot "assets/presets/$name") -Destination (Join-Path $stageDir 'Library')
        $stagedFiles += "Library/$name"
    }
    foreach ($name in $stagedFiles) {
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
    $previousKit = $env:SLKTR_SAMPLE_KIT
    try {
        $env:APPDATA = $smokeAppData
        # Release-smoke exception: SLKTR_SAMPLE_KIT is the one staging hook kept in release
        # builds (see apply_sample_stage_env in crates/slktr-app/src/main.rs) so this proves Library/Presets load.
        $env:SLKTR_SAMPLE_KIT = '1'
        $stagedExe = Join-Path $stageDir 'slktr.exe'
        $arguments = "--snap `"$smokePng`" --size 1600x960 --scale 1"
        $process = Start-Process -FilePath $stagedExe -ArgumentList $arguments -WorkingDirectory $stageDir -WindowStyle Hidden -PassThru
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
            Where-Object { $allowedRootFiles -notcontains $_.Name }
        if ($unexpected) {
            throw "Isolation smoke test created unexpected files in the stage: $($unexpected.Name -join ', ')"
        }
    }
    finally {
        $env:APPDATA = $previousAppData
        $env:SLKTR_SAMPLE_KIT = $previousKit
        Remove-Item -LiteralPath $tempRoot -Recurse -Force -ErrorAction SilentlyContinue
    }
    Write-Host 'Isolation smoke test passed (clean APPDATA, staged working directory)'

    Add-Type -AssemblyName System.IO.Compression.FileSystem
    $tempZip = Join-Path $stageRoot "$stageName.zip"
    [System.IO.Compression.ZipFile]::CreateFromDirectory(
        $stageDir,
        $tempZip,
        [System.IO.Compression.CompressionLevel]::Optimal,
        $true)

    $archive = [System.IO.Compression.ZipFile]::OpenRead($tempZip)
    try {
        $entryNames = @($archive.Entries | ForEach-Object { $_.FullName })
    }
    finally {
        $archive.Dispose()
    }

    $expectedEntries = @($stagedFiles | ForEach-Object { "$stageName/$_" })
    $diff = Compare-Object -ReferenceObject $expectedEntries -DifferenceObject $entryNames -CaseSensitive
    if ($diff) {
        throw "Unexpected release contents: $($diff.InputObject -join ', ')"
    }
    Move-Item -LiteralPath $tempZip -Destination $zipPath -Force

    $hash = (Get-FileHash -LiteralPath $zipPath -Algorithm SHA256).Hash.ToLowerInvariant()
    $sumsLine = "$hash  $stageName.zip"
    [System.IO.File]::WriteAllText($sumsPath, "$sumsLine`n")

    Write-Host ''
    Write-Host "Package:  $zipPath"
    Write-Host "Size:     $((Get-Item -LiteralPath $zipPath).Length) bytes"
    Write-Host "SHA256:   $hash"
    Write-Host "Library:  $($presets.Count) presets, $($hashes.Count) FLACs"
    Write-Host "Checksums: $sumsPath"
}
finally {
    if (Test-Path -LiteralPath $stageRoot) {
        Remove-Item -LiteralPath $stageRoot -Recurse -Force
    }
    Pop-Location
}
