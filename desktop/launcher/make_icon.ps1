Add-Type -AssemblyName System.Drawing

$RootDir = Split-Path -Parent (Split-Path -Parent $MyInvocation.MyCommand.Path)
$AssetsDir = Join-Path $RootDir "assets"
New-Item -ItemType Directory -Force -Path $AssetsDir | Out-Null

function New-NexusLogoBitmap([int]$Size) {
    $bmp = New-Object System.Drawing.Bitmap($Size, $Size, [System.Drawing.Imaging.PixelFormat]::Format32bppArgb)
    $g = [System.Drawing.Graphics]::FromImage($bmp)
    $g.SmoothingMode = [System.Drawing.Drawing2D.SmoothingMode]::AntiAlias
    $g.InterpolationMode = [System.Drawing.Drawing2D.InterpolationMode]::HighQualityBicubic
    $g.PixelOffsetMode = [System.Drawing.Drawing2D.PixelOffsetMode]::HighQuality
    $g.Clear([System.Drawing.Color]::Transparent)

    $pad = [float]($Size * 0.06)
    $rect = [System.Drawing.RectangleF]::new($pad, $pad, ($Size - 2 * $pad), ($Size - 2 * $pad))

    # Spatial Glass crystal rim gradient (#FFFFFF -> #67E8F9 -> #0066CC)
    $rimBrush = New-Object System.Drawing.Drawing2D.LinearGradientBrush(
        [System.Drawing.PointF]::new($pad, $pad),
        [System.Drawing.PointF]::new($Size - $pad, $Size - $pad),
        [System.Drawing.Color]::FromArgb(245, 255, 255, 255),
        [System.Drawing.Color]::FromArgb(255, 0, 102, 204)
    )
    $rimPenWidth = [Math]::Max(1.4, $Size * 0.055)
    $rimPen = New-Object System.Drawing.Pen($rimBrush, $rimPenWidth)

    # Faceted cyan-blue crystal sphere fill (#E0F2FE -> #38BDF8 -> #0071A4 -> #0F172A)
    $bodyPath = New-Object System.Drawing.Drawing2D.GraphicsPath
    $bodyPath.AddEllipse($rect)
    $pgb = New-Object System.Drawing.Drawing2D.PathGradientBrush($bodyPath)
    $pgb.CenterPoint = [System.Drawing.PointF]::new($Size * 0.36, $Size * 0.28)
    $pgb.CenterColor = [System.Drawing.Color]::FromArgb(255, 186, 230, 253)
    $pgb.SurroundColors = @([System.Drawing.Color]::FromArgb(255, 0, 113, 164))

    $g.FillEllipse($pgb, $rect)

    # Subtle lower shadow arc for 3D spherical depth
    $depthBrush = New-Object System.Drawing.Drawing2D.LinearGradientBrush(
        [System.Drawing.PointF]::new(0, $Size * 0.45),
        [System.Drawing.PointF]::new(0, $Size),
        [System.Drawing.Color]::FromArgb(0, 15, 23, 42),
        [System.Drawing.Color]::FromArgb(145, 15, 23, 42)
    )
    $g.FillEllipse($depthBrush, $rect)
    $g.DrawEllipse($rimPen, $rect)

    # Specular spatial highlight crescent on top-left
    $highlightRect = [System.Drawing.RectangleF]::new($Size * 0.22, $Size * 0.15, $Size * 0.42, $Size * 0.18)
    $hiBrush = New-Object System.Drawing.SolidBrush([System.Drawing.Color]::FromArgb(115, 255, 255, 255))
    $g.FillEllipse($hiBrush, $highlightRect)

    # Crisp white geometric "N" prism mark
    $nPenWidth = [Math]::Max(1.6, $Size * 0.085)
    $nPen = New-Object System.Drawing.Pen([System.Drawing.Color]::FromArgb(252, 255, 255, 255), $nPenWidth)
    $nPen.StartCap = [System.Drawing.Drawing2D.LineCap]::Round
    $nPen.EndCap = [System.Drawing.Drawing2D.LineCap]::Round
    $nPen.LineJoin = [System.Drawing.Drawing2D.LineJoin]::Round

    $pts = [System.Drawing.PointF[]]@(
        [System.Drawing.PointF]::new($Size * 0.35, $Size * 0.66),
        [System.Drawing.PointF]::new($Size * 0.35, $Size * 0.34),
        [System.Drawing.PointF]::new($Size * 0.65, $Size * 0.66),
        [System.Drawing.PointF]::new($Size * 0.65, $Size * 0.34)
    )
    $g.DrawLines($nPen, $pts)

    $nPen.Dispose()
    $hiBrush.Dispose()
    $depthBrush.Dispose()
    $pgb.Dispose()
    $bodyPath.Dispose()
    $rimPen.Dispose()
    $rimBrush.Dispose()
    $g.Dispose()
    return $bmp
}

$png256 = New-NexusLogoBitmap 256
$pngPath = Join-Path $AssetsDir "nexus.png"
$png256.Save($pngPath, [System.Drawing.Imaging.ImageFormat]::Png)
$png256.Dispose()

# Write multi-resolution PNG-encoded ICO (16, 32, 48, 256)
$sizes = @(16, 32, 48, 256)
$icoPath = Join-Path $AssetsDir "nexus.ico"
$entries = @()
foreach ($sz in $sizes) {
    $bmp = New-NexusLogoBitmap $sz
    $ms = New-Object System.IO.MemoryStream
    $bmp.Save($ms, [System.Drawing.Imaging.ImageFormat]::Png)
    $bytes = $ms.ToArray()
    $ms.Dispose()
    $bmp.Dispose()
    $entries += @{ Size = $sz; Data = $bytes }
}

$fs = [System.IO.File]::Open($icoPath, [System.IO.FileMode]::Create)
$bw = New-Object System.IO.BinaryWriter($fs)
# ICONDIR header: 0, 1 (ICO), count
$bw.Write([uint16]0)
$bw.Write([uint16]1)
$bw.Write([uint16]$entries.Count)

$offset = 6 + (16 * $entries.Count)
foreach ($e in $entries) {
    $dimByte = if ($e.Size -ge 256) { [byte]0 } else { [byte]$e.Size }
    $bw.Write($dimByte)            # width
    $bw.Write($dimByte)            # height
    $bw.Write([byte]0)             # color count
    $bw.Write([byte]0)             # reserved
    $bw.Write([uint16]1)           # planes
    $bw.Write([uint16]32)          # bpp
    $bw.Write([uint32]$e.Data.Length)
    $bw.Write([uint32]$offset)
    $offset += $e.Data.Length
}
foreach ($e in $entries) {
    $bw.Write($e.Data)
}
$bw.Flush()
$bw.Dispose()
$fs.Dispose()

Write-Output "Generated $pngPath and $icoPath"
