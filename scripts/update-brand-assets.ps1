param(
  [string]$SourceImage = (Join-Path $PSScriptRoot "..\assets\snakedev.png")
)

$ErrorActionPreference = "Stop"
Add-Type -AssemblyName System.Drawing
$projectRoot = [System.IO.Path]::GetFullPath((Join-Path $PSScriptRoot ".."))
$source = [System.Drawing.Image]::FromFile([System.IO.Path]::GetFullPath($SourceImage))

function Get-IconFrame([int]$Size) {
  $bitmap = New-Object System.Drawing.Bitmap($Size, $Size, ([System.Drawing.Imaging.PixelFormat]::Format32bppArgb))
  $graphics = [System.Drawing.Graphics]::FromImage($bitmap)
  $stream = New-Object System.IO.MemoryStream
  try {
    $graphics.Clear([System.Drawing.Color]::Transparent)
    $graphics.CompositingQuality = [System.Drawing.Drawing2D.CompositingQuality]::HighQuality
    $graphics.InterpolationMode = [System.Drawing.Drawing2D.InterpolationMode]::HighQualityBicubic
    $graphics.PixelOffsetMode = [System.Drawing.Drawing2D.PixelOffsetMode]::HighQuality
    $scale = [Math]::Min($Size / $source.Width, $Size / $source.Height)
    $frameWidth = [int][Math]::Round($source.Width * $scale)
    $frameHeight = [int][Math]::Round($source.Height * $scale)
    $graphics.DrawImage($source, [int](($Size - $frameWidth) / 2), [int](($Size - $frameHeight) / 2), $frameWidth, $frameHeight)
    $bitmap.Save($stream, [System.Drawing.Imaging.ImageFormat]::Png)
    return ,$stream.ToArray()
  } finally {
    $stream.Dispose()
    $graphics.Dispose()
    $bitmap.Dispose()
  }
}

try {
  $sizes = @(16, 24, 32, 48, 64, 128, 256)
  $frames = @($sizes | ForEach-Object { ,(Get-IconFrame $_) })
  $iconStream = New-Object System.IO.MemoryStream
  $writer = New-Object System.IO.BinaryWriter($iconStream)
  try {
    $writer.Write([uint16]0)
    $writer.Write([uint16]1)
    $writer.Write([uint16]$sizes.Count)
    $offset = 6 + 16 * $sizes.Count
    for ($index = 0; $index -lt $sizes.Count; $index++) {
      $dimension = if ($sizes[$index] -eq 256) { 0 } else { $sizes[$index] }
      $writer.Write([byte]$dimension)
      $writer.Write([byte]$dimension)
      $writer.Write([byte]0)
      $writer.Write([byte]0)
      $writer.Write([uint16]1)
      $writer.Write([uint16]32)
      $writer.Write([uint32]$frames[$index].Length)
      $writer.Write([uint32]$offset)
      $offset += $frames[$index].Length
    }
    foreach ($frame in $frames) { $writer.Write([byte[]]$frame) }
    $writer.Flush()
    $iconBytes = $iconStream.ToArray()
  } finally {
    $writer.Dispose()
    $iconStream.Dispose()
  }
  $pngBytes = Get-IconFrame 512
  foreach ($directory in @("assets", "mystack\apps\desktop\src-tauri\icons")) {
    [System.IO.File]::WriteAllBytes((Join-Path $projectRoot "$directory\icon.ico"), $iconBytes)
    [System.IO.File]::WriteAllBytes((Join-Path $projectRoot "$directory\icon.png"), $pngBytes)
  }
  foreach ($directory in @("ui\assets", "mystack\apps\desktop\ui\assets")) {
    $destination = Join-Path $projectRoot $directory
    New-Item -ItemType Directory -Path $destination -Force | Out-Null
    [System.IO.File]::WriteAllBytes((Join-Path $destination "brand.png"), $pngBytes)
  }
  Write-Output "Updated SnekBox PNG and multi-resolution ICO assets."
} finally {
  $source.Dispose()
}
