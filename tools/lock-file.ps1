# Holds a file open the way a sync client or Obsidian does, so a test can see
# what Tickpane does with a locked note. Only files inside this checkout's
# .tickpane-test\ folder are accepted.
#
#   pwsh -NoProfile -File tools\lock-file.ps1 -Path <file> -Seconds <n> [-Share None|Read]
#
# -Share None  (default) nobody else may open the file, not even to read it
#              (a write or a read from another process fails with a sharing violation).
# -Share Read  others may read it but not write or delete/rename it.
# Opens the file for reading with that share mode, prints when it holds it
# ("LOCKED ...") and when it lets go ("RELEASED ..."), and holds it for -Seconds
# (1 to 3600). Run it in the background (or a second terminal) while the test
# edits the note. It never writes to the file. The file's path is resolved first
# (a link out of .tickpane-test\ is refused). Exit code 1 on any refusal.
param(
    [Parameter(Mandatory = $true)][string]$Path,
    [Parameter(Mandatory = $true)][ValidateRange(1, 3600)][int]$Seconds,
    [ValidateSet('None', 'Read')][string]$Share = 'None'
)
$ErrorActionPreference = 'Stop'
function Fail([string]$msg) { [Console]::Error.WriteLine($msg); exit 1 }

$checkout = (Split-Path $PSScriptRoot -Parent)
$allowed = [System.IO.Path]::GetFullPath((Join-Path $checkout '.tickpane-test')).TrimEnd('\') + '\'
if (-not (Test-Path -LiteralPath $Path -PathType Leaf)) { Fail "no such file: $Path" }
$full = [System.IO.Path]::GetFullPath((Resolve-Path -LiteralPath $Path).ProviderPath)
if (-not $full.StartsWith($allowed, [StringComparison]::OrdinalIgnoreCase)) { Fail "refused: $full is not inside $allowed" }
# A junction or symlink on the way could lead out of the folder: compare the real path too.
$item = Get-Item -LiteralPath $full -Force
$target = $item.ResolveLinkTarget($true)
if ($target -and -not $target.FullName.StartsWith($allowed, [StringComparison]::OrdinalIgnoreCase)) { Fail "refused: $full is a link to $($target.FullName)" }
$dir = $item.Directory
while ($dir -and $dir.FullName.TrimEnd('\') + '\' -ne $allowed) {
    if ($dir.Attributes -band [System.IO.FileAttributes]::ReparsePoint) {
        $t = $dir.ResolveLinkTarget($true)
        if (-not $t -or -not ($t.FullName.TrimEnd('\') + '\').StartsWith($allowed, [StringComparison]::OrdinalIgnoreCase)) { Fail "refused: a folder on the way ($($dir.FullName)) is a link out of $allowed" }
    }
    $dir = $dir.Parent
}

$mode = if ($Share -eq 'Read') { [System.IO.FileShare]::Read } else { [System.IO.FileShare]::None }
$fs = [System.IO.File]::Open($full, [System.IO.FileMode]::Open, [System.IO.FileAccess]::Read, $mode)
try {
    "LOCKED   $(Get-Date -Format 'HH:mm:ss.fff')  $full  (share: $Share, for $Seconds s)"
    Start-Sleep -Seconds $Seconds
} finally {
    $fs.Dispose()
    "RELEASED $(Get-Date -Format 'HH:mm:ss.fff')  $full"
}
