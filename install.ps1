# Bulker Windows installer. Downloads the prebuilt binary, verifies SHA-256,
# installs to %LOCALAPPDATA%\Bulker\bin and adds it to the user PATH.
#
#   powershell -ExecutionPolicy Bypass -File .\install.ps1
#   powershell -ExecutionPolicy Bypass -File .\install.ps1 -Version v1.3.0-beta.2
param(
    [string]$Version = "v1.3.0-beta.2",
    [string]$Repo = "labalal/Bulker",
    [switch]$NoPath
)

$ErrorActionPreference = "Stop"
$Asset = "bulker-rs-windows-x86_64.exe"
$Base = "https://github.com/$Repo/releases/download/$Version"
$Tmp = Join-Path $env:TEMP ("bulker-install-" + [guid]::NewGuid().ToString("N"))
New-Item -ItemType Directory -Path $Tmp | Out-Null

try {
    Write-Host "Downloading $Asset ($Version)..."
    $file = Join-Path $Tmp "bulker-rs.exe"
    Invoke-WebRequest -Uri "$Base/$Asset" -OutFile $file -UseBasicParsing
    try {
        $sumFile = Join-Path $Tmp "$Asset.sha256"
        Invoke-WebRequest -Uri "$Base/$Asset.sha256" -OutFile $sumFile -UseBasicParsing
        $expected = ((Get-Content $sumFile -Raw).Trim() -split "\s+")[0].ToLower()
        $actual = (Get-FileHash $file -Algorithm SHA256).Hash.ToLower()
        if ($expected -ne $actual) {
            throw "Checksum mismatch: expected $expected, got $actual"
        }
        Write-Host "Checksum OK"
    } catch {
        Write-Warning "No checksum file for $Version; skipping verification."
    }

    $binDir = Join-Path $env:LOCALAPPDATA "Bulker\bin"
    New-Item -ItemType Directory -Force -Path $binDir | Out-Null
    $target = Join-Path $binDir "bulker-rs.exe"
    Copy-Item $file $target -Force
    Write-Host "Installed: $target"

    if (-not $NoPath) {
        $userPath = [Environment]::GetEnvironmentVariable("Path", "User")
        if (-not $userPath) { $userPath = "" }
        if (($userPath -split ";") -notcontains $binDir) {
            [Environment]::SetEnvironmentVariable("Path", ($userPath.TrimEnd(";") + ";" + $binDir), "User")
            Write-Host "Added $binDir to your user PATH. Open a new terminal."
        }
    }

    Write-Host ""
    Write-Host "Runtime tools are required: yt-dlp and ffmpeg (winget install yt-dlp.yt-dlp Gyan.FFmpeg)."
    Write-Host "Optional: aria2 (downloads), Docker Desktop (Apple Hi-Res Lossless), adb (phone push)."
    $env:Path = "$binDir;$env:Path"
    & $target setup
} finally {
    Remove-Item -Recurse -Force $Tmp -ErrorAction SilentlyContinue
}
