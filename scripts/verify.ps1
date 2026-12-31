param(
    [switch]$Release,
    # Fast desktop-safe debug build of slktr.exe only (for UI screenshot passes before running tests).
    [switch]$UiOnly,
    # Optional crate name (e.g. slktr-core, slktr-ui, slktr) for targeted throttled test runs.
    [string]$Package,
    # Optional test filter passed to cargo test (used with -Package or workspace).
    [string]$Filter,
    # Runs only the ignored timing measurements that match -Filter, in an optimized build.
    [switch]$Measure,
    # Also compiles the classic ASIO backend. Needs LLVM/Clang and the Steinberg ASIO SDK.
    [switch]$AsioLegacy,
    # Folder with recorded control-vinyl WAV fixtures. When given, only the four ignored fixture
    # tests run against that folder and the script exits.
    [string]$DvsFixtures
)

$ErrorActionPreference = 'Stop'
$appRoot = Split-Path -Parent $PSScriptRoot
$totalWatch = [Diagnostics.Stopwatch]::StartNew()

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

# Cap rustc parallel jobs to half the logical cores (min 2) so builds stay smooth on the desktop.
$oldBuildJobs = $env:CARGO_BUILD_JOBS
if (-not $env:CARGO_BUILD_JOBS) {
    $env:CARGO_BUILD_JOBS = [Math]::Max(2, [Math]::Floor([Environment]::ProcessorCount / 2))
}

# Some tests load and save settings. Give them an empty folder, so they never touch the user's
# own SLKTR settings and those never change a result.
function Invoke-WithTestAppData {
    param([Parameter(Mandatory)][scriptblock]$Action)
    $userAppData = $env:APPDATA
    $userLocalAppData = $env:LOCALAPPDATA
    $testRoot = Join-Path ([IO.Path]::GetTempPath()) "slktr-verify-$([guid]::NewGuid().ToString('N'))"
    $testRoaming = Join-Path $testRoot 'Roaming'
    $testLocal = Join-Path $testRoot 'Local'
    New-Item -ItemType Directory -Path $testRoaming, $testLocal | Out-Null
    try {
        $env:APPDATA = $testRoaming
        $env:LOCALAPPDATA = $testLocal
        & $Action
    } finally {
        $env:APPDATA = $userAppData
        $env:LOCALAPPDATA = $userLocalAppData
        Remove-Item -LiteralPath $testRoot -Recurse -Force -ErrorAction SilentlyContinue
    }
}

$stepTimings = [System.Collections.Generic.List[string]]::new()
function Invoke-Step {
    param(
        [Parameter(Mandatory)][string]$Name,
        [Parameter(Mandatory)][scriptblock]$Action
    )
    Write-Host "==> $Name"
    $sw = [Diagnostics.Stopwatch]::StartNew()
    $script:verifyExit = 0
    & $Action
    $code = if ($script:verifyExit -ne 0) { $script:verifyExit } else { $LASTEXITCODE }
    $sw.Stop()
    $elapsed = '{0:N1}s' -f $sw.Elapsed.TotalSeconds
    if ($code -ne 0) {
        Write-Host "FAIL [$Name] after $elapsed (exit $code)" -ForegroundColor Red
        exit $code
    }
    $stepTimings.Add("${Name}: $elapsed")
    Write-Host "OK   [$Name] ($elapsed)"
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

    # Fast UI-only build path: skips tests/clippy so UI screenshots can be reviewed before full verification.
    if ($UiOnly) {
        Invoke-Step -Name 'build-ui-debug' -Action {
            & cargo build -p slktr --bin slktr --locked @features
        }
        $exe = Join-Path $appRoot 'target\debug\slktr.exe'
        if (Test-Path $exe) {
            $item = Get-Item $exe
            Write-Host "Built: $($item.FullName) ($($item.LastWriteTime.ToString('yyyy-MM-dd HH:mm:ss')))"
        }
        Write-Host "Done in $('{0:N1}s' -f $totalWatch.Elapsed.TotalSeconds) ($($stepTimings -join ', '))"
        exit 0
    }

    # Targeted throttled test path (-Package and/or -Filter) with isolated APPDATA.
    if ($Package -or $Filter) {
        $testArgs = @('test', '--locked')
        if ($Package) {
            $testArgs += @('-p', $Package)
        } else {
            $testArgs += '--workspace'
        }
        $testArgs += $features
        if ($Filter) {
            $testArgs += $Filter
        }
        if ($Measure) {
            $testArgs += @('--release', '--', '--ignored', '--nocapture')
        }
        Invoke-Step -Name 'targeted-tests' -Action {
            Invoke-WithTestAppData -Action {
                & cargo @testArgs
                $script:verifyExit = $LASTEXITCODE
            }
        }
        Write-Host "Done in $('{0:N1}s' -f $totalWatch.Elapsed.TotalSeconds) ($($stepTimings -join ', '))"
        exit 0
    }

    # Fail fast: formatting (0.2s) and clippy (--all-targets already checks examples/gallery) before tests.
    Invoke-Step -Name 'fmt' -Action {
        & cargo fmt --all -- --check
    }

    Invoke-Step -Name 'clippy' -Action {
        & cargo clippy --workspace --all-targets --locked @features -- -D warnings
    }

    Invoke-Step -Name 'tests' -Action {
        Invoke-WithTestAppData -Action {
            & cargo test --workspace --locked @features
            $script:verifyExit = $LASTEXITCODE
        }
    }

    if ($Release) {
        Invoke-Step -Name 'build-release' -Action {
            & (Join-Path $PSScriptRoot 'build-release.ps1') -AsioLegacy:$AsioLegacy
        }
        $binaries = @(
            'target\release\slktr.exe',
            'target\release\slktr-cli.exe',
            'target\release\slktr-mcp.exe'
        )
    } else {
        Invoke-Step -Name 'build-debug' -Action {
            & cargo build --locked @features
        }
        $binaries = @('target\debug\slktr.exe')
    }

    foreach ($relPath in $binaries) {
        $fullPath = Join-Path $appRoot $relPath
        if (Test-Path $fullPath) {
            $item = Get-Item $fullPath
            Write-Host "Built: $($item.FullName) ($($item.LastWriteTime.ToString('yyyy-MM-dd HH:mm:ss')))"
        }
    }

    $totalWatch.Stop()
    Write-Host "PASS in $('{0:N1}s' -f $totalWatch.Elapsed.TotalSeconds) ($($stepTimings -join ', '))"
} finally {
    Pop-Location
    if ($null -eq $oldBuildJobs) {
        Remove-Item Env:CARGO_BUILD_JOBS -ErrorAction SilentlyContinue
    } else {
        $env:CARGO_BUILD_JOBS = $oldBuildJobs
    }
    if ($null -ne $oldAffinity) { $self.ProcessorAffinity = $oldAffinity }
    if ($null -ne $oldPriority) { $self.PriorityClass = $oldPriority }
}
