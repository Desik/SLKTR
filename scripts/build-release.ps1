# Builds every release program while keeping the desktop responsive.
# The last optimization step can use every core for about a minute, so it runs at a lower
# priority (cargo and rustc inherit it) and with fewer jobs. Used on developer machines only.
param(
    [ValidateRange(1, 256)][int]$Jobs = 6
)

$self = [System.Diagnostics.Process]::GetCurrentProcess()
$previous = $self.PriorityClass
$count = [Math]::Min($Jobs, [Environment]::ProcessorCount)
$code = 1
try {
    $self.PriorityClass = 'BelowNormal'
    & cargo build --release --locked --workspace --jobs $count
    $code = $LASTEXITCODE
} finally {
    $self.PriorityClass = $previous
}
exit $code
