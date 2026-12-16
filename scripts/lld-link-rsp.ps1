param(
    [Parameter(Mandatory = $true)][string]$Lld,
    [Parameter(Mandatory = $true)][string]$ResponseFile
)

$ErrorActionPreference = "Stop"
$raw = $ResponseFile
if ($raw.StartsWith("@")) { $raw = $raw.Substring(1) }
$lines = [System.IO.File]::ReadAllLines($raw)

# Dioxus CLI 0.7.10 caches a fat "libdeps-*.a" archive in the target profile directory.
# With rune-cli's external mirror workspace, that archive can be zero bytes; on the next dx
# launch the stale file makes dx think the archive has contents and passes it to lld-link.
# Remove it before dx's post-build fat-link step recreates it for this invocation.
$outExe = $null
foreach ($line in $lines) {
    if ($line -match "^/OUT:(.+)$") { $outExe = $Matches[1]; break }
}
if ($outExe) {
    $outDir = Split-Path -Parent $outExe
    if ((Split-Path -Leaf $outDir) -ieq "deps") { $outDir = Split-Path -Parent $outDir }
    if (Test-Path -LiteralPath $outDir) {
        Get-ChildItem -LiteralPath $outDir -Filter "libdeps-*.a" -File -ErrorAction SilentlyContinue |
            Remove-Item -Force -ErrorAction SilentlyContinue
    }
}

$fixed = New-Object System.Collections.Generic.List[string]
foreach ($line in $lines) {
    if ($line.Length -eq 0) { continue }
    if ($line -match "\s" -and -not $line.StartsWith('"')) {
        $quoted = $line.Replace('"', '\"')
        if ($quoted.EndsWith('\')) {
            $quoted = $quoted.Substring(0, $quoted.Length - 1) + '\\'
        }
        $fixed.Add('"' + $quoted + '"')
    } else {
        $fixed.Add($line)
    }
}
$tmp = [System.IO.Path]::Combine(
    [System.IO.Path]::GetTempPath(),
    "slktr-lld-" + [System.Guid]::NewGuid().ToString("N") + ".rsp"
)
[System.IO.File]::WriteAllLines($tmp, $fixed)
try {
    & $Lld -flavor link "@$tmp"
    exit $LASTEXITCODE
} finally {
    Remove-Item -LiteralPath $tmp -ErrorAction SilentlyContinue
}
