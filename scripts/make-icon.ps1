# สร้าง assets/icon.ico (หลายขนาด) จาก assets/icon.png
#
# ใช้ตอนเปลี่ยนไอคอนเท่านั้น (ไฟล์ .ico ที่ได้ถูก commit ไว้แล้ว)
#   powershell -ExecutionPolicy Bypass -File scripts/make-icon.ps1
#
# ทุกขนาดเก็บเป็น PNG ใน .ico (Windows Vista ขึ้นไปอ่านได้ ทั้ง Explorer และ CreateIconFromResourceEx)
# ขนาดที่มี: ครอบคลุม small icon ของ tray ที่ DPI 100–400% และไอคอนใหญ่ของ Explorer

$ErrorActionPreference = "Stop"
Add-Type -AssemblyName System.Drawing
$root = Split-Path -Parent $PSScriptRoot
$src = [System.Drawing.Image]::FromFile((Join-Path $root "assets\icon.png"))
$sizes = 16, 20, 24, 32, 40, 48, 64, 96, 128, 256

$images = foreach ($s in $sizes) {
    $bmp = New-Object System.Drawing.Bitmap $s, $s, ([System.Drawing.Imaging.PixelFormat]::Format32bppArgb)
    $g = [System.Drawing.Graphics]::FromImage($bmp)
    $g.InterpolationMode = [System.Drawing.Drawing2D.InterpolationMode]::HighQualityBicubic
    $g.PixelOffsetMode = [System.Drawing.Drawing2D.PixelOffsetMode]::HighQuality
    $g.SmoothingMode = [System.Drawing.Drawing2D.SmoothingMode]::HighQuality
    $g.CompositingQuality = [System.Drawing.Drawing2D.CompositingQuality]::HighQuality
    $g.Clear([System.Drawing.Color]::Transparent)
    $g.DrawImage($src, 0, 0, $s, $s)
    $g.Dispose()
    $ms = New-Object System.IO.MemoryStream
    $bmp.Save($ms, [System.Drawing.Imaging.ImageFormat]::Png)
    $bmp.Dispose()
    , @($s, $ms.ToArray())
}
$src.Dispose()

$out = New-Object System.IO.MemoryStream
$w = New-Object System.IO.BinaryWriter $out
# ICONDIR
$w.Write([UInt16]0); $w.Write([UInt16]1); $w.Write([UInt16]$images.Count)
$offset = 6 + 16 * $images.Count
foreach ($img in $images) {
    $s = $img[0]; $data = $img[1]
    $dim = if ($s -ge 256) { 0 } else { $s }
    $w.Write([byte]$dim); $w.Write([byte]$dim)  # width, height (0 = 256)
    $w.Write([byte]0); $w.Write([byte]0)        # colors, reserved
    $w.Write([UInt16]1); $w.Write([UInt16]32)   # planes, bpp
    $w.Write([UInt32]$data.Length); $w.Write([UInt32]$offset)
    $offset += $data.Length
}
foreach ($img in $images) { $w.Write([byte[]]$img[1]) }
$w.Flush()
[System.IO.File]::WriteAllBytes((Join-Path $root "assets\icon.ico"), $out.ToArray())
"assets\icon.ico: $($out.Length) bytes, sizes: $($sizes -join ', ')"
