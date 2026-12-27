param(
    [switch]$Release
)

$ErrorActionPreference = 'Stop'
$appRoot = Split-Path -Parent $PSScriptRoot

$cargoBin = Join-Path $env:USERPROFILE '.cargo\bin'
if (-not (Get-Command cargo -ErrorAction SilentlyContinue) -and (Test-Path $cargoBin)) {
    $env:PATH = "$cargoBin;$env:PATH"
}

Push-Location $appRoot
try {
    $running = Get-Process -Name 'slktr' -ErrorAction SilentlyContinue
    if ($running) {
        Write-Error "slktr.exe is currently running (PID: $(($running.Id) -join ', ')). Close it before rebuilding."
        exit 1
    }

    # Many app tests run a real audio engine on high-priority threads. One per core starves the
    # desktop for about 20 seconds and makes other sound crackle, so run fewer at once.
    if (-not $env:RUST_TEST_THREADS) {
        $env:RUST_TEST_THREADS = [Math]::Min(6, [Environment]::ProcessorCount)
    }
    & cargo test --workspace --locked
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

    & cargo check -p slktr-ui --example gallery --locked
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

    & cargo fmt --all -- --check
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

    & cargo clippy --workspace --all-targets --locked -- -D warnings
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

    if ($Release) {
        & (Join-Path $PSScriptRoot 'build-release.ps1')
        $exe = Join-Path $appRoot 'target\release\slktr.exe'
    } else {
        & cargo build --locked
        $exe = Join-Path $appRoot 'target\debug\slktr.exe'
    }
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

    if (Test-Path $exe) {
        $item = Get-Item $exe
        Write-Host "Built: $($item.FullName) ($($item.LastWriteTime.ToString('yyyy-MM-dd HH:mm:ss')))"
    }
} finally {
    Pop-Location
}
