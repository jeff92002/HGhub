param([int]$AppPid, [string]$OutputFile, [ValidateSet('capture','play','back','search','submit')] [string]$Action='capture')
$ErrorActionPreference='Stop'
Add-Type -AssemblyName System.Windows.Forms, System.Drawing, UIAutomationClient, UIAutomationTypes
Add-Type @'
using System;
using System.Runtime.InteropServices;
public class PlayerPreview {
 [StructLayout(LayoutKind.Sequential)] public struct Rect { public int Left,Top,Right,Bottom; }
 [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
 [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out Rect r);
 [DllImport("user32.dll")] public static extern bool MoveWindow(IntPtr h,int x,int y,int w,int height,bool redraw);
 [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
 [DllImport("user32.dll")] public static extern bool SetCursorPos(int x,int y);
 [DllImport("user32.dll")] public static extern void mouse_event(uint flags,int x,int y,uint data,UIntPtr extra);
}
'@
[void][PlayerPreview]::SetProcessDPIAware()
$p=Get-Process -Id $AppPid
$h=$p.MainWindowHandle
if($h -eq [IntPtr]::Zero){throw "HGhub does not have a window yet"}
if($Action -eq 'search'){
 $screen=[Windows.Forms.Screen]::PrimaryScreen.WorkingArea
 [void][PlayerPreview]::MoveWindow($h,$screen.X,$screen.Y,[Math]::Min(1200,$screen.Width),[Math]::Min(780,$screen.Height),$true)
}
$shell=New-Object -ComObject WScript.Shell
[void]$shell.AppActivate($AppPid)
[void][PlayerPreview]::SetForegroundWindow($h)
Start-Sleep -Milliseconds 450
if($Action -eq 'search'){
 $shell.SendKeys('/')
 Start-Sleep -Milliseconds 650
 $shell.SendKeys('https://youtu.be/M7lc1UVf-VE')
 Start-Sleep -Milliseconds 400
}
if($Action -eq 'submit'){ $shell.SendKeys('{ENTER}'); Start-Sleep -Milliseconds 500 }
$root=[Windows.Automation.AutomationElement]::FromHandle($h)
$tree=$root.FindAll([Windows.Automation.TreeScope]::Descendants,[Windows.Automation.Condition]::TrueCondition)
$items=@($tree|ForEach-Object{$_.Current.Name}|Where-Object{$_})
$r=New-Object PlayerPreview+Rect
[void][PlayerPreview]::GetWindowRect($h,[ref]$r)
function Click-DesktopPoint([int]$x,[int]$y){
 [void][PlayerPreview]::SetCursorPos($x,$y)
 [PlayerPreview]::mouse_event(2,0,0,0,[UIntPtr]::Zero)
 [PlayerPreview]::mouse_event(4,0,0,0,[UIntPtr]::Zero)
}
if($Action -eq 'play' -or $Action -eq 'back'){
 $pattern=if($Action -eq 'back'){'^返回$'}else{'^(Play|播放)( \(k\))?$'}
 $el=$tree|Where-Object{$_.Current.Name -match $pattern -and $_.Current.ControlType.ProgrammaticName -eq 'ControlType.Button'}|Select-Object -First 1
 if($el){
  $rect=$el.Current.BoundingRectangle
  if(!$rect.IsEmpty){
   Click-DesktopPoint ($rect.X+$rect.Width/2) ($rect.Y+$rect.Height/2)
  }
 }else{
  # Hosted Windows may expose no HTML elements via UI Automation.
  $dpi=[Drawing.Graphics]::FromHwnd($h)
  try { $scale=$dpi.DpiX/96.0 } finally { $dpi.Dispose() }
  if($Action -eq 'back'){
   # Focus the HGhub header before using its normal Escape shortcut.
   Click-DesktopPoint ($r.Left+330*$scale) ($r.Top+69*$scale)
   $shell.SendKeys('{ESC}')
  }else{
   Click-DesktopPoint (($r.Left+$r.Right+208*$scale)/2) (($r.Top+$r.Bottom+90*$scale)/2)
  }
 }
 Start-Sleep -Milliseconds 400
}
$screen=[Windows.Forms.Screen]::FromHandle($h).Bounds
$left=[Math]::Max($r.Left,$screen.Left);$top=[Math]::Max($r.Top,$screen.Top)
$w=[Math]::Min($r.Right,$screen.Right)-$left;$height=[Math]::Min($r.Bottom,$screen.Bottom)-$top
$bmp=New-Object Drawing.Bitmap $w,$height
$graphics=[Drawing.Graphics]::FromImage($bmp)
try {
 $graphics.CopyFromScreen($left,$top,0,0,$bmp.Size)
 $bmp.Save($OutputFile,[Drawing.Imaging.ImageFormat]::Png)
} finally {$graphics.Dispose();$bmp.Dispose()}
[Console]::OutputEncoding=[Text.UTF8Encoding]::new($false)
ConvertTo-Json -Compress -InputObject @($items)
