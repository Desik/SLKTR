[CmdletBinding()]
param(
    [string]$Snap = "",
    [string]$Tree = "",
    [string]$Size = "1360x720",
    [double]$Scale = 1,
    [double]$Fps = 12,
    [double]$At = 0.50,
    [switch]$Once
)

# Fast watch-and-restart loop for crates/slktr-ui only. It never builds or runs slktr-core,
# slktr-app, or any audio/SQLite/MIDI crate: cargo builds just `slktr-ui --example gallery`.
# Pass -Snap and/or -Tree for headless capture; add -Once for a single verification run.

$ErrorActionPreference = "Stop"
$appRoot = Split-Path -Parent $PSScriptRoot
$uiDir = Join-Path $appRoot "crates\slktr-ui"
$srcDir = Join-Path $uiDir "src"
$galleryPath = Join-Path $uiDir "examples\gallery.rs"
$galleryDir = Join-Path $uiDir "examples\gallery"
$invariant = [System.Globalization.CultureInfo]::InvariantCulture

if (-not (Test-Path -LiteralPath $galleryPath -PathType Leaf)) {
    Write-Error "Gallery example not found: $galleryPath"
    exit 1
}
if ($Size -notmatch '^\d+(\.\d+)?x\d+(\.\d+)?$') {
    Write-Error "-Size must look like WxH, for example 1360x720."
    exit 1
}
if ([double]::IsNaN($Scale) -or [double]::IsInfinity($Scale) -or $Scale -le 0) {
    Write-Error "-Scale must be a finite number above 0."
    exit 1
}
if ([double]::IsNaN($Fps) -or [double]::IsInfinity($Fps) -or $Fps -le 0) {
    Write-Error "-Fps must be a finite number above 0."
    exit 1
}
if ([double]::IsNaN($At) -or [double]::IsInfinity($At) -or $At -lt 0) {
    Write-Error "-At must be a finite time of 0 seconds or more."
    exit 1
}

$cargoBin = Join-Path $env:USERPROFILE ".cargo\bin"
if ((Test-Path -LiteralPath $cargoBin) -and (($env:Path -split ';') -notcontains $cargoBin)) {
    $env:Path = "$cargoBin;$env:Path"
}
$cargo = Get-Command cargo.exe -ErrorAction SilentlyContinue
if (-not $cargo) { $cargo = Get-Command cargo -ErrorAction SilentlyContinue }
if (-not $cargo) {
    Write-Error "cargo not found. Install the Rust 1.99.1 toolchain and put cargo on PATH."
    exit 1
}

# Match dev-hot.ps1: point the lld wrapper at rustup's rust-lld for fast incremental links.
$rustc = Get-Command rustc.exe -ErrorAction SilentlyContinue
if (-not $rustc) { $rustc = Get-Command rustc -ErrorAction SilentlyContinue }
if ($rustc) {
    $sysroot = (& $rustc.Source --print sysroot 2>$null | Select-Object -First 1)
    if ($sysroot) {
        $lld = Join-Path $sysroot.Trim() "lib\rustlib\x86_64-pc-windows-msvc\bin\rust-lld.exe"
        if (Test-Path -LiteralPath $lld) { $env:SLKTR_RUST_LLD = $lld }
    }
}

$invocationDir = (Get-Location).Path
function Resolve-OutputPath([string]$value) {
    if ([string]::IsNullOrWhiteSpace($value)) { return "" }
    if ([System.IO.Path]::IsPathRooted($value)) {
        return [System.IO.Path]::GetFullPath($value)
    }
    return [System.IO.Path]::GetFullPath((Join-Path $invocationDir $value))
}

function Ensure-ParentDirectory([string]$path) {
    if ([string]::IsNullOrWhiteSpace($path)) { return }
    $parent = [System.IO.Path]::GetDirectoryName($path)
    if ($parent -and -not (Test-Path -LiteralPath $parent)) {
        New-Item -ItemType Directory -Force -Path $parent | Out-Null
    }
}

$Snap = Resolve-OutputPath $Snap
$Tree = Resolve-OutputPath $Tree
if ($Snap) { Ensure-ParentDirectory $Snap }
if ($Tree) { Ensure-ParentDirectory $Tree }

$headless = (-not [string]::IsNullOrWhiteSpace($Snap)) -or (-not [string]::IsNullOrWhiteSpace($Tree))
$cargoArgs = @("run", "-p", "slktr-ui", "--example", "gallery")
if ($headless) {
    $galleryArgs = @(
        "--size", $Size,
        "--scale", $Scale.ToString($invariant),
        "--fps", $Fps.ToString($invariant),
        "--at", $At.ToString($invariant)
    )
    if ($Snap) { $galleryArgs += @("--snap", $Snap) }
    if ($Tree) { $galleryArgs += @("--tree", $Tree) }
    $cargoArgs += @("--") + $galleryArgs
}

function Get-SourceStamp {
    $items = @()
    if (Test-Path -LiteralPath $srcDir) {
        $items += Get-ChildItem -LiteralPath $srcDir -Recurse -File -ErrorAction SilentlyContinue
    }
    $items += Get-Item -LiteralPath $galleryPath
    if (Test-Path -LiteralPath $galleryDir) {
        $items += Get-ChildItem -LiteralPath $galleryDir -Recurse -File -ErrorAction SilentlyContinue
    }
    $cargoToml = Join-Path $uiDir "Cargo.toml"
    if (Test-Path -LiteralPath $cargoToml) { $items += Get-Item -LiteralPath $cargoToml }
    return ($items | Sort-Object FullName | ForEach-Object {
        "$($_.FullName)|$($_.LastWriteTimeUtc.Ticks)|$($_.Length)"
    }) -join "`n"
}

function Invoke-GalleryHeadless {
    Write-Host "cargo $($cargoArgs -join ' ')"
    & $cargo.Source @cargoArgs
    $script:galleryExit = $LASTEXITCODE
    if ($script:galleryExit -ne 0) {
        Write-Host "Gallery failed with exit code $script:galleryExit."
    } else {
        if ($Snap) { Write-Host "Snap: $Snap" }
        if ($Tree) { Write-Host "Tree: $Tree" }
    }
}

function Start-GalleryWindow {
    return Start-Process -FilePath $cargo.Source `
        -ArgumentList @("run", "-p", "slktr-ui", "--example", "gallery") `
        -PassThru -NoNewWindow
}

function Stop-ProcessTree([System.Diagnostics.Process]$proc) {
    if ($null -eq $proc) { return }
    try {
        if (-not $proc.HasExited) {
            & taskkill.exe /PID $proc.Id /T /F 2>$null | Out-Null
            $proc.WaitForExit(3000) | Out-Null
        }
    } catch {
        # The process already exited between the check and the kill.
    }
}

# Shell commands below run from App/ so Cargo uses App/rust-toolchain.toml (1.99.1) and
# App/.cargo/config.toml (the fast lld linker wrapper).
Set-Location -LiteralPath $appRoot

if ($Once) {
    if ($headless) {
        Invoke-GalleryHeadless
        exit $script:galleryExit
    }
    & $cargo.Source @cargoArgs
    exit $LASTEXITCODE
}

Write-Host "SLKTR UI gallery watch: $srcDir, $galleryPath and $galleryDir\*.rs"
Write-Host "Cargo: $($cargo.Source) | workspace: $appRoot"
Write-Host "Press Ctrl+C to stop."

if ($headless) {
    Write-Host "Mode: headless snapshot on each change (-Size $Size -Scale $Scale -Fps $Fps -At $At)"
    $stamp = Get-SourceStamp
    while ($true) {
        Invoke-GalleryHeadless
        do {
            Start-Sleep -Milliseconds 300
            $next = Get-SourceStamp
        } while ($next -eq $stamp)
        $stamp = $next
        Write-Host "Change detected; rebuilding gallery..."
    }
} else {
    Write-Host "Mode: interactive window; edits restart the gallery."
    $app = $null
    try {
        $stamp = Get-SourceStamp
        $app = Start-GalleryWindow
        while ($true) {
            Start-Sleep -Milliseconds 300
            $next = Get-SourceStamp
            if ($next -ne $stamp) {
                $stamp = $next
                Write-Host "Change detected; restarting gallery..."
                Stop-ProcessTree $app
                $app = Start-GalleryWindow
            }
        }
    } finally {
        Stop-ProcessTree $app
    }
}
