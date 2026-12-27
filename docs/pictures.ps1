# Redraws the pictures of the README from the program itself.
# Run after any change in the looks: powershell -File docs/pictures.ps1
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing
$exe = Join-Path $PSScriptRoot '..\target\release\kuramych.exe'
$out = Join-Path $PSScriptRoot 'img'
$temp = Join-Path ([IO.Path]::GetTempPath()) "kuramych-$PID"
New-Item -ItemType Directory -Force $temp, $out | Out-Null

function Invoke-Render([string[]]$arguments) {
    $p = Start-Process $exe $arguments -Wait -PassThru
    if ($p.ExitCode -ne 0) { throw "$arguments failed" }
}

function Save-Part([string]$from, [string]$name, [int]$x, [int]$y, [int]$w, [int]$h) {
    $b = New-Object System.Drawing.Bitmap $from
    if ($w -eq 0) { $w = $b.Width; $h = $b.Height }
    $part = $b.Clone((New-Object System.Drawing.Rectangle $x, $y, $w, $h), [System.Drawing.Imaging.PixelFormat]::Format24bppRgb)
    $part.Save("$out\$name.png", [System.Drawing.Imaging.ImageFormat]::Png)
    $part.Dispose(); $b.Dispose()
}

Invoke-Render '--render-setup', $temp
Save-Part "$temp\mail.bmp" 'mail' 0 0 0 0
Save-Part "$temp\help-1.bmp" 'help' 0 0 0 0
Invoke-Render '--render', "$temp\moods.bmp"
Save-Part "$temp\moods.bmp" 'moods' 0 0 0 0
Invoke-Render '--render-fury', "$temp\run.bmp"
$row = [int]((New-Object System.Drawing.Bitmap "$temp\run.bmp").Height / 6)
Save-Part "$temp\run.bmp" 'run' 0 $row 1224 (2 * $row)
Invoke-Render '--render-motion', "$temp\motion.bmp"
Save-Part "$temp\motion.bmp" 'held' 132 756 1188 120
[GC]::Collect(); [GC]::WaitForPendingFinalizers()
Remove-Item -Recurse -Force $temp
Get-ChildItem $out | Select-Object Name, Length
