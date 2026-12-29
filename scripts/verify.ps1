param(
    [switch]$Release,
    # Also compiles the classic ASIO backend. Needs LLVM/Clang and the Steinberg ASIO SDK.
    [switch]$AsioLegacy,
    # Folder with recorded control-vinyl WAV fixtures. When given, only the four ignored fixture
    # tests run against that folder and the script exits.
    [string]$DvsFixtures
)

$ErrorActionPreference = 'Stop'
$appRoot = Split-Path -Parent $PSScriptRoot

$cargoBin = Join-Path $env:USERPROFILE '.cargo\bin'
if (-not (Get-Command cargo -ErrorAction SilentlyContinue) -and (Test-Path $cargoBin)) {
    $env:PATH = "$cargoBin;$env:PATH"
}

$features = @()
if ($AsioLegacy) {
    $features = @('--features', 'slktr/asio')
}

# Many app tests run a full audio engine. One per core can starve the desktop, so run fewer at
# once. A plain `cargo test` has no limit, so always test through this script on a desktop.
if (-not $env:RUST_TEST_THREADS) {
    $env:RUST_TEST_THREADS = [Math]::Min(4, [Environment]::ProcessorCount)
}

# Some tests load and save settings. Give them an empty folder, so they never touch the user's
# own SLKTR settings and those never change a result.
function Invoke-WithTestAppData {
    param([Parameter(Mandatory)][scriptblock]$Action)
    $userAppData = $env:APPDATA
    $testAppData = Join-Path ([IO.Path]::GetTempPath()) "slktr-verify-$([guid]::NewGuid().ToString('N'))"
    New-Item -ItemType Directory -Path $testAppData | Out-Null
    try {
        $env:APPDATA = $testAppData
        & $Action
    } finally {
        $env:APPDATA = $userAppData
        Remove-Item -LiteralPath $testAppData -Recurse -Force -ErrorAction SilentlyContinue
    }
}

$fixtureDir = $null
if ($PSBoundParameters.ContainsKey('DvsFixtures')) {
    if ([string]::IsNullOrWhiteSpace($DvsFixtures)) {
        [Console]::Error.WriteLine('Give the fixture folder: -DvsFixtures <folder>')
        exit 1
    }
    if (-not (Test-Path -LiteralPath $DvsFixtures -PathType Container)) {
        [Console]::Error.WriteLine("DVS fixture folder not found: $DvsFixtures")
        exit 1
    }
    $fixtureDir = (Resolve-Path -LiteralPath $DvsFixtures).Path
}

# Keep the desktop, games and audio smooth during the heavy steps: run below normal priority and
# only on the upper half of the processor. Priority alone is not enough, because the work still
# spreads over every core. On Windows, every program started from here gets both limits.
$self = Get-Process -Id $PID
$oldPriority = $null
$oldAffinity = $null
if ($env:OS -eq 'Windows_NT') {
    if ($self.PriorityClass -eq 'Normal') {
        $oldPriority = $self.PriorityClass
        $self.PriorityClass = 'BelowNormal'
    }
    $threads = [Environment]::ProcessorCount
    if ($threads -ge 8 -and $threads -le 32) {
        $oldAffinity = $self.ProcessorAffinity
        $half = [Math]::Floor($threads / 2)
        $mask = ([long]1 -shl $threads) - ([long]1 -shl $half)
        $self.ProcessorAffinity = [IntPtr]$mask
    }
}

Push-Location $appRoot
try {
    if ($null -ne $fixtureDir) {
        $fixtureNames = @(
            'clean_playback.wav',
            'scratch.wav',
            'needle_drop.wav',
            'worn_noisy.wav'
        )
        $found = @()
        $missing = @()
        Write-Host "DVS fixture folder: $fixtureDir"
        foreach ($name in $fixtureNames) {
            if (Test-Path -LiteralPath (Join-Path $fixtureDir $name) -PathType Leaf) {
                Write-Host "FOUND   $name"
                $found += $name
            } else {
                Write-Host "MISSING $name"
                $missing += $name
            }
        }
        if ($found.Count -eq 0) {
            Write-Host 'Nothing was tested.'
            Write-Host "0 of 4 recordings tested. Not tested: $($missing -join ', ')"
            exit 1
        }

        $oldFixtureDir = $env:SLKTR_DVS_FIXTURE_DIR
        $env:SLKTR_DVS_FIXTURE_DIR = $fixtureDir
        $script:verifyExit = 0
        try {
            Invoke-WithTestAppData -Action {
                & cargo test -p slktr-core --test dvs_wav_fixtures --locked -- --ignored --nocapture
                $script:verifyExit = $LASTEXITCODE
            }
        } finally {
            if ($null -eq $oldFixtureDir) {
                Remove-Item Env:SLKTR_DVS_FIXTURE_DIR -ErrorAction SilentlyContinue
            } else {
                $env:SLKTR_DVS_FIXTURE_DIR = $oldFixtureDir
            }
        }
        $testExit = $script:verifyExit
        $notTested = if ($missing.Count -gt 0) { $missing -join ', ' } else { 'none' }
        Write-Host "$($found.Count) of 4 recordings tested. Not tested: $notTested"
        exit $testExit
    }

    $running = Get-Process -Name 'slktr' -ErrorAction SilentlyContinue
    if ($running) {
        Write-Error "slktr.exe is currently running (PID: $(($running.Id) -join ', ')). Close it before rebuilding."
        exit 1
    }

    $script:verifyExit = 0
    Invoke-WithTestAppData -Action {
        & cargo test --workspace --locked @features
        $script:verifyExit = $LASTEXITCODE
    }
    $testExit = $script:verifyExit
    if ($testExit -ne 0) { exit $testExit }

    & cargo check -p slktr-ui --example gallery --locked
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

    & cargo fmt --all -- --check
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

    & cargo clippy --workspace --all-targets --locked @features -- -D warnings
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

    if ($Release) {
        & (Join-Path $PSScriptRoot 'build-release.ps1') -AsioLegacy:$AsioLegacy
        $exe = Join-Path $appRoot 'target\release\slktr.exe'
    } else {
        & cargo build --locked @features
        $exe = Join-Path $appRoot 'target\debug\slktr.exe'
    }
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

    if (Test-Path $exe) {
        $item = Get-Item $exe
        Write-Host "Built: $($item.FullName) ($($item.LastWriteTime.ToString('yyyy-MM-dd HH:mm:ss')))"
    }
} finally {
    Pop-Location
    if ($null -ne $oldAffinity) { $self.ProcessorAffinity = $oldAffinity }
    if ($null -ne $oldPriority) { $self.PriorityClass = $oldPriority }
}
