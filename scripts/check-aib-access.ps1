# Run as the everyday Agent identity. Opens existing files without changing bytes.
param([Parameter(Mandatory)][string[]]$ProtectedFiles)
$ErrorActionPreference = "Stop"
$unsafe = @()
foreach ($file in $ProtectedFiles) {
    $item = Get-Item -LiteralPath $file
    if ($item.PSIsContainer) { throw "Expected a regular file: $file" }
    try {
        $handle = [IO.File]::Open($item.FullName, 'Open', 'Write', 'ReadWrite,Delete')
        $handle.Dispose()
        $unsafe += $item.FullName
    } catch [UnauthorizedAccessException] {
        Write-Output "Write denied: $file"
    }
}
if ($unsafe.Count) { throw "Development only. Writable by current identity: $($unsafe -join ', ')" }
Write-Output "Direct file writes denied. Check parent directory replacement and service permissions separately."
