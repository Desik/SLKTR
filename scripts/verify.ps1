param(
    [switch]$Release,
    # Also compiles the classic ASIO backend. Needs LLVM/Clang and the Steinberg ASIO SDK.
    [switch]$AsioLegacy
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

Push-Location $appRoot
try {
    $running = Get-Process -Name 'slktr' -ErrorAction SilentlyContinue
    if ($running) {
        Write-Error "slktr.exe is currently running (PID: $(($running.Id) -join ', ')). Close it before rebuilding."
        exit 1
    }

    # Many app tests run a full audio engine. One per core can starve the desktop, so run fewer at
    # once. A plain `cargo test` has no limit, so always test through this script on a desktop.
    if (-not $env:RUST_TEST_THREADS) {
        $env:RUST_TEST_THREADS = [Math]::Min(8, [Environment]::ProcessorCount)
    }
    & cargo test --workspace --locked @features
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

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
}
