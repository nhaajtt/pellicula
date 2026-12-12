# Put into folder $Into the programs Pellicula uses that this computer lacks:
# FFmpeg (gyan.dev), yt-dlp and Deno (their GitHub releases). Every download
# is compared with the checksum its project publishes. Run again to update a
# yt-dlp that this script installed and that is over 90 days old.
param([Parameter(Mandatory)] [string] $Into)
$ErrorActionPreference = 'Stop'
$curl = "$env:SystemRoot\System32\curl.exe"
$tar = "$env:SystemRoot\System32\tar.exe"
$env:PATH += ";$Into"
$scratch = Join-Path ([IO.Path]::GetTempPath()) "pellicula-$([guid]::NewGuid())"

# What a program prints, or nothing if it is not there or fails.
function Get-Output([string] $Name, [string[]] $Arguments) {
    $ErrorActionPreference = 'SilentlyContinue' # programs may write to stderr
    if (-not (Get-Command "$Name.exe" -CommandType Application)) { return '' }
    $text = & "$Name.exe" @Arguments 2>$null | Out-String
    if ($LASTEXITCODE -eq 0) { $text } else { '' }
}

function Save-Url([string] $Url, [string] $Path, [string] $Progress) {
    & $curl --fail --location --proto '=https' --tlsv1.2 --retry 3 $Progress --output $Path $Url
    if ($LASTEXITCODE) { throw "cannot download $Url" }
}

# Get-FileHash is missing when PowerShell 7 started this Windows PowerShell.
function Get-Sha256([string] $Path) {
    $stream = [IO.File]::OpenRead($Path)
    try {
        $hash = [Security.Cryptography.SHA256]::Create().ComputeHash($stream)
        [BitConverter]::ToString($hash) -replace '-', ''
    } finally {
        $stream.Dispose()
    }
}

# Download $Url as $File and compare it with the checksum listed at $Sums.
function Save-Checked([string] $Url, [string] $Sums, [string] $File) {
    $path = Join-Path $scratch $File
    Save-Url $Sums "$path.sum" '--silent'
    $lines = @(Get-Content "$path.sum")
    $named = @($lines | Where-Object { $_ -match "[\s*]$([regex]::Escape($File))\s*$" })
    if ($named) { $lines = $named }
    if (-not (($lines -join ' ') -match '\b[0-9a-fA-F]{64}\b')) { throw "no checksum for $File" }
    $wanted = $Matches[0]
    Save-Url $Url $path '--progress-bar'
    $got = Get-Sha256 $path
    if ($got -ne $wanted) { throw "$File does not match its checksum" }
    $path
}

function Expand-Programs([string] $Archive, [string[]] $Names) {
    & $tar -xf $Archive -C $scratch
    if ($LASTEXITCODE) { throw "cannot unpack $Archive" }
    foreach ($name in $Names) {
        $file = Get-ChildItem $scratch -Recurse -File -Filter $name | Select-Object -First 1
        if (-not $file) { throw "$name is not in $Archive" }
        Move-Item $file.FullName (Join-Path $Into $name) -Force
    }
}

try {
    New-Item -ItemType Directory $scratch | Out-Null

    # Version 5.1 or newer, with the encoder that makes the videos.
    if ((Get-Output ffmpeg '-hide_banner', '-encoders') -match 'libx264' -and
        (Get-Output ffmpeg '-hide_banner', '-h', 'long') -match '-fps_mode' -and
        (Get-Output ffprobe '-version')) {
        'FFmpeg is already here.'
    } else {
        'Downloading FFmpeg (about 115 MB)...'
        $url = 'https://www.gyan.dev/ffmpeg/builds/ffmpeg-release-essentials.zip'
        Expand-Programs (Save-Checked $url "$url.sha256" 'ffmpeg.zip') 'ffmpeg.exe', 'ffprobe.exe'
    }

    $version = Get-Output yt-dlp '--version'
    $ours = Test-Path (Join-Path $Into 'yt-dlp.exe')
    $old = (Get-Date).AddDays(-90).ToString('yyyy.MM.dd')
    if ($version -and -not ($ours -and $version.Trim() -lt $old)) {
        'yt-dlp is already here.'
    } else {
        'Downloading yt-dlp (about 20 MB)...'
        $url = 'https://github.com/yt-dlp/yt-dlp/releases/latest/download'
        $file = Save-Checked "$url/yt-dlp.exe" "$url/SHA2-256SUMS" 'yt-dlp.exe'
        Move-Item $file (Join-Path $Into 'yt-dlp.exe') -Force
    }

    if (Get-Output deno '--version') {
        'Deno is already here.'
    } else {
        'Downloading Deno, which yt-dlp needs for YouTube (about 50 MB)...'
        $name = 'deno-x86_64-pc-windows-msvc.zip'
        $url = "https://github.com/denoland/deno/releases/latest/download/$name"
        Expand-Programs (Save-Checked $url "$url.sha256sum" $name) 'deno.exe'
    }
} catch {
    Write-Host "error: $_" -ForegroundColor Red
    exit 1
} finally {
    Remove-Item $scratch -Recurse -Force -ErrorAction SilentlyContinue
}
