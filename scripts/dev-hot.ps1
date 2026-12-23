[CmdletBinding()]
param(
    [switch]$Hot,
    [int]$Port = 0,
    [Parameter(ValueFromRemainingArguments = $true)]
    [string[]]$AppArgs
)

$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
$cargoBin = Join-Path $env:USERPROFILE ".cargo\bin"
if ((Test-Path $cargoBin) -and (($env:Path -split ';') -notcontains $cargoBin)) {
    $env:Path = "$cargoBin;$env:Path"
}

$rune = Get-Command rune.exe -ErrorAction SilentlyContinue
if (-not $rune) { $rune = Get-Command rune -ErrorAction SilentlyContinue }
if (-not $rune) {
    Write-Error "rune CLI not found. Install rune-cli from the pinned Rune revision (cargo install --path <rune-checkout>/crates/rune-cli)."
    exit 1
}

$rustc = Get-Command rustc.exe -ErrorAction SilentlyContinue
if (-not $rustc) { $rustc = Get-Command rustc -ErrorAction SilentlyContinue }
if ($rustc) {
    $sysroot = (& $rustc.Source --print sysroot 2>$null | Select-Object -First 1)
    if ($sysroot) {
        $lld = Join-Path $sysroot.Trim() "lib\rustlib\x86_64-pc-windows-msvc\bin\rust-lld.exe"
        if (Test-Path $lld) { $env:SLKTR_RUST_LLD = $lld }
    }
}

Set-Location (Join-Path $root "crates\slktr-app")
$mode = if ($Hot) { "hot" } else { "restart" }
$runeArgs = @("dev", "--mode", $mode)
if ($Hot -and $Port -gt 0) { $runeArgs += @("--port", "$Port") }
if ($AppArgs -and $AppArgs.Count -gt 0) { $runeArgs += @("--") + $AppArgs }

Write-Host "SLKTR dev ($mode): $($rune.Source) $($runeArgs -join ' ')"
if ($Hot) {
    Write-Host "In-place patching is opt-in: stock dx 0.7.10 corrupts __chkstk on Windows. Point RUNE_DX/RUNE_DX_UNPINNED=1 at a patched/newer dx."
} else {
    Write-Host "Fast watch-and-restart: edits under App/crates/slktr-app/src rebuild incrementally with lld-link; Rune dev_state saves/restores UI and preset state across restarts."
}
& $rune.Source @runeArgs
exit $LASTEXITCODE
