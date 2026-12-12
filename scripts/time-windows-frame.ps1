# Observe pixels from the installed release WebView without enabling developer tools.
param([Parameter(Mandatory)][string]$Executable)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing,System.Windows.Forms,UIAutomationClient,UIAutomationTypes
Add-Type @'
using System;
using System.Runtime.InteropServices;
public class FrameDesktop {
  [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
  [DllImport("user32.dll")] public static extern bool SetCursorPos(int x,int y);
  [DllImport("user32.dll")] public static extern void mouse_event(uint flags,int x,int y,uint data,UIntPtr extra);
  [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr window);
}
'@
[void][FrameDesktop]::SetProcessDPIAware()
$bounds = [Windows.Forms.Screen]::PrimaryScreen.Bounds
$image = [Drawing.Bitmap]::new($bounds.Width, $bounds.Height)
$graphics = [Drawing.Graphics]::FromImage($image)
$env:WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS = '--force-renderer-accessibility'
$nextStart = 500
$clicked = 0
$lastScreen = ""
[Console]::OutputEncoding = [Text.UTF8Encoding]::new($false)
$clock = [Diagnostics.Stopwatch]::StartNew()
$app = Start-Process -FilePath $Executable -ArgumentList '--relaxed' -PassThru
try {
  while ($clock.Elapsed.TotalSeconds -lt 40) {
    $app.Refresh()
    if ($app.HasExited) { throw "Installed app exited before showing video" }
    if ($app.MainWindowHandle -ne [IntPtr]::Zero) {
      [void][FrameDesktop]::SetForegroundWindow($app.MainWindowHandle)
      # Inspect the installed app's accessible controls without assuming window size or DPI.
      if ($clock.ElapsedMilliseconds -ge $nextStart) {
        try {
          $root = [Windows.Automation.AutomationElement]::FromHandle($app.MainWindowHandle)
          $tree = $root.FindAll([Windows.Automation.TreeScope]::Descendants,[Windows.Automation.Condition]::TrueCondition)
          $screen = (@($tree | ForEach-Object { $_.Current.Name } | Where-Object { $_ } | Select-Object -First 45) -join " / ")
          if ($screen -ne $lastScreen) {
            [Console]::Error.WriteLine("Installed app: " + $screen)
            $lastScreen = $screen
          }
          $start = $tree | Where-Object {
            $_.Current.Name -match '^(開始首頁播放|隨機播放)$' -and $_.Current.ControlType.ProgrammaticName -eq 'ControlType.Button'
          } | Select-Object -First 1
          if ($start -and $start.Current.IsEnabled) {
            $rect = $start.Current.BoundingRectangle
            $invoke = $null
            if (($clicked -gt 0 -or $start.Current.IsOffscreen) -and $start.TryGetCurrentPattern([Windows.Automation.InvokePattern]::Pattern, [ref]$invoke)) {
              $invoke.Invoke()
              $clicked++
            } elseif (!$rect.IsEmpty -and !$start.Current.IsOffscreen) {
              [void][FrameDesktop]::SetCursorPos([int]($rect.X+$rect.Width/2),[int]($rect.Y+$rect.Height/2))
              [FrameDesktop]::mouse_event(2,0,0,0,[UIntPtr]::Zero)
              [FrameDesktop]::mouse_event(4,0,0,0,[UIntPtr]::Zero)
              $clicked++
            }
          }
        } catch [Windows.Automation.ElementNotAvailableException] {
          # The shelf is replaced by the player while the UIA tree is being read.
        }
        $nextStart = $clock.ElapsedMilliseconds + 600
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
  $image.Save((Join-Path $PWD "test-results/youtube-windows/installed-frame-timeout.png"),[Drawing.Imaging.ImageFormat]::Png)
  throw "Local clip was not visible within 40 seconds. Playback clicks: $clicked. Last screen: $lastScreen"
} finally {
  if (!$app.HasExited) { taskkill.exe /PID $app.Id /T /F | Out-Null }
  $graphics.Dispose()
  $image.Dispose()
}
