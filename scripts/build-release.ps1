# Builds every release program while keeping the desktop responsive.
# The last optimization step can use every core for about a minute, so it runs at a lower
# priority (cargo and rustc inherit it) and with fewer jobs. Used on developer machines only.
param(
    [ValidateRange(1, 256)][int]$Jobs = 6,
    # Also compiles the classic ASIO backend. Needs LLVM/Clang and the Steinberg ASIO SDK.
    [switch]$AsioLegacy
)

$self = [System.Diagnostics.Process]::GetCurrentProcess()
$previous = $self.PriorityClass
$count = [Math]::Min($Jobs, [Environment]::ProcessorCount)
$code = 1
$features = @()
if ($AsioLegacy) {
    $features = @('--features', 'slktr/asio')
}
try {
    $self.PriorityClass = 'BelowNormal'
    & cargo build --release --locked --workspace --jobs $count @features
    $code = $LASTEXITCODE
} finally {
    $self.PriorityClass = $previous
}
exit $code
