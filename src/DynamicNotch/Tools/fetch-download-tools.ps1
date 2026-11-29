# The Downloads page's tools, fetched when Pixo is built (never by Pixo itself): yt-dlp (videos and music from about
# 1,800 sites) and ffmpeg (joins the best video with its sound, makes MP3s), the newest official builds for the
# processor being built for, each checked against the checksums its release publishes. The installer carries them.
param(
    [ValidateSet("win-x64", "win-arm64")] [string]$Rid = "win-x64",
    [Parameter(Mandatory = $true)] [string]$Out
)
$ErrorActionPreference = "Stop"
$ProgressPreference = "SilentlyContinue"
[Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12
$headers = @{ "User-Agent" = "Pixo-build" }
if ($env:GITHUB_TOKEN) { $headers["Authorization"] = "Bearer $env:GITHUB_TOKEN" }

# a "latest" build can be replaced while it's fetched (its checksum then changes): try again a little later
function Retry([scriptblock]$what) {
    for ($i = 1; ; $i++) {
        try { & $what; return }
        catch { if ($i -ge 3) { throw }; Write-Host "retrying ($i): $($_.Exception.Message)"; Start-Sleep -Seconds (20 * $i) }
    }
}

function Get-Checked([string]$url, [string]$file, [string]$sumsUrl, [string]$name) {
    Invoke-WebRequest $url -OutFile $file -Headers $headers -UseBasicParsing
    $sums = [Text.Encoding]::UTF8.GetString((Invoke-WebRequest $sumsUrl -Headers $headers -UseBasicParsing).RawContentStream.ToArray())
    $want = ($sums -split "`n" | Where-Object { ($_.Trim() -split '\s+')[-1].TrimStart('*') -eq $name } | Select-Object -First 1)
    if (-not $want) { throw "no checksum for $name" }
    $want = ($want.Trim() -split '\s+')[0]
    $got = (Get-FileHash $file -Algorithm SHA256).Hash
    if ($got -ne $want.ToUpperInvariant()) { throw "$name doesn't match its checksum" }
}

$tmp = Join-Path ([IO.Path]::GetTempPath()) ("pixo-tools-" + [guid]::NewGuid().ToString("N"))
New-Item -ItemType Directory -Force $tmp | Out-Null
try {
    # yt-dlp
    $rel = Invoke-RestMethod "https://api.github.com/repos/yt-dlp/yt-dlp/releases/latest" -Headers $headers
    $exe = if ($Rid -eq "win-arm64") { "yt-dlp_arm64.exe" } else { "yt-dlp.exe" }
    $base = "https://github.com/yt-dlp/yt-dlp/releases/download/$($rel.tag_name)"
    Retry { Get-Checked "$base/$exe" (Join-Path $tmp "yt-dlp.exe") "$base/SHA2-256SUMS" $exe }

    # ffmpeg (the build yt-dlp's team makes for it; ffplay, a player, is left out)
    $arch = if ($Rid -eq "win-arm64") { "winarm64" } else { "win64" }
    $zipName = "ffmpeg-master-latest-$arch-gpl-shared.zip"
    $fbase = "https://github.com/yt-dlp/FFmpeg-Builds/releases/download/latest"
    $zip = Join-Path $tmp $zipName
    Retry { Get-Checked "$fbase/$zipName" $zip "$fbase/checksums.sha256" $zipName }
    Expand-Archive $zip -DestinationPath (Join-Path $tmp "ff") -Force
    $root = Get-ChildItem (Join-Path $tmp "ff") -Directory | Select-Object -First 1

    # QuickJS (MIT): the small JavaScript engine yt-dlp needs for YouTube's full list of qualities (the x64 build: it
    # runs on Windows on ARM too), checked against the digest GitHub keeps for the file
    $qrel = Invoke-RestMethod "https://api.github.com/repos/quickjs-ng/quickjs/releases/latest" -Headers $headers
    $qa = $qrel.assets | Where-Object name -eq "qjs-windows-x86_64.exe" | Select-Object -First 1
    if (-not $qa -or -not $qa.digest) { throw "no QuickJS build with a digest" }
    $qfile = Join-Path $tmp "qjs.exe"
    Retry {
        Invoke-WebRequest $qa.browser_download_url -OutFile $qfile -Headers $headers -UseBasicParsing
        if ((Get-FileHash $qfile -Algorithm SHA256).Hash -ne $qa.digest.Replace("sha256:", "").ToUpperInvariant()) { throw "QuickJS doesn't match its digest" }
    }

    $stage = Join-Path $tmp "out"
    New-Item -ItemType Directory -Force (Join-Path $stage "ffmpeg") | Out-Null
    Copy-Item (Join-Path $tmp "yt-dlp.exe") $stage
    Copy-Item $qfile $stage
    Get-ChildItem (Join-Path $root.FullName "bin") -File | Where-Object Name -ne "ffplay.exe" | Copy-Item -Destination (Join-Path $stage "ffmpeg")
    if (Test-Path (Join-Path $root.FullName "LICENSE.txt")) { Copy-Item (Join-Path $root.FullName "LICENSE.txt") (Join-Path $stage "ffmpeg\LICENSE.txt") }
    Set-Content (Join-Path $stage "versions.txt") "yt-dlp $($rel.tag_name)`nffmpeg $($root.Name)`nquickjs $($qrel.tag_name)" -Encoding UTF8

    if (Test-Path $Out) { Remove-Item $Out -Recurse -Force }
    New-Item -ItemType Directory -Force (Split-Path $Out) | Out-Null
    Move-Item $stage $Out
    Write-Host "download tools ($Rid): yt-dlp $($rel.tag_name), $($root.Name)"
}
finally { Remove-Item $tmp -Recurse -Force -ErrorAction SilentlyContinue }
