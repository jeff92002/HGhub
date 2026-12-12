# Observe pixels from the installed release WebView without enabling developer tools.
param([Parameter(Mandatory)][string]$Executable)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing,System.Windows.Forms
Add-Type @'
using System;
using System.Runtime.InteropServices;
public class FrameDesktop {
  [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
  [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr window);
}
'@
[void][FrameDesktop]::SetProcessDPIAware()
$bounds = [Windows.Forms.Screen]::PrimaryScreen.Bounds
$image = [Drawing.Bitmap]::new($bounds.Width, $bounds.Height)
$graphics = [Drawing.Graphics]::FromImage($image)
$nextStart = 500
$clock = [Diagnostics.Stopwatch]::StartNew()
$app = Start-Process -FilePath $Executable -ArgumentList '--relaxed' -PassThru
try {
  while ($clock.Elapsed.TotalSeconds -lt 40) {
    $app.Refresh()
    if ($app.HasExited) { throw "Installed app exited before showing video" }
    if ($app.MainWindowHandle -ne [IntPtr]::Zero) {
      [void][FrameDesktop]::SetForegroundWindow($app.MainWindowHandle)
      # New desktop profiles start on the shelf. Use the visible random playback button's
      # access key once the WebView is ready. The button unmounts when playback starts.
      if ($clock.ElapsedMilliseconds -ge $nextStart) {
        [Windows.Forms.SendKeys]::SendWait('%r')
        $nextStart = $clock.ElapsedMilliseconds + 800
      }
      $graphics.CopyFromScreen($bounds.Location, [Drawing.Point]::Empty, $bounds.Size)
      $matches = 0
      # The generated clip uses a solid #19334a backdrop. Check many pixels to exclude UI accents.
      for ($y = 120; $y -lt $image.Height-80; $y += 55) {
        for ($x = 200; $x -lt $image.Width-40; $x += 55) {
          $c = $image.GetPixel($x,$y)
          if ([Math]::Abs([int]$c.R - 25) -le 5 -and [Math]::Abs([int]$c.G - 51) -le 5 -and [Math]::Abs([int]$c.B - 74) -le 5) { $matches++ }
        }
      }
      if ($matches -ge 24) { Write-Output $clock.ElapsedMilliseconds; return }
    }
    Start-Sleep -Milliseconds 50
  }
  throw "Local clip was not visible within 40 seconds"
} finally {
  if (!$app.HasExited) { taskkill.exe /PID $app.Id /T /F | Out-Null }
  $graphics.Dispose()
  $image.Dispose()
}
