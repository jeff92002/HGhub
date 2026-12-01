param([string]$Folder)
$ErrorActionPreference='Stop'
Add-Type -AssemblyName System.Drawing
$search=[Drawing.Bitmap]::FromFile((Join-Path $Folder 'search.png'))
$player=[Drawing.Bitmap]::FromFile((Join-Path $Folder 'before.png'))
$back=[Drawing.Bitmap]::FromFile((Join-Path $Folder 'back.png'))
function Measure-Difference($reference,$candidate){
 $changed=0
 $samples=0
 for($y=[int]($reference.Height*0.09);$y -lt $reference.Height*0.90;$y+=5){
  for($x=[int]($reference.Width*0.32);$x -lt $reference.Width*0.94;$x+=5){
   $a=$reference.GetPixel($x,$y)
   $b=$candidate.GetPixel($x,$y)
   if(([Math]::Abs([int]$a.R-$b.R)+[Math]::Abs([int]$a.G-$b.G)+[Math]::Abs([int]$a.B-$b.B)) -gt 30){$changed++}
   $samples++
  }
 }
 return $changed/[double]$samples
}
try {
 $opened=Measure-Difference $search $player
 $returned=Measure-Difference $search $back
 ConvertTo-Json -Compress -InputObject @($opened,$returned)
}finally{
 $search.Dispose()
 $player.Dispose()
 $back.Dispose()
}
