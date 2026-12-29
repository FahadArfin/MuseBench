# Test-only media for the archived waveform oracle. Never stage in release inputs.
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
$root = (New-Item -ItemType Directory -Path (Join-Path $env:TEMP "mb-waveform-$([guid]::NewGuid())")).FullName
$media = (New-Item -ItemType Directory -Path (Join-Path $root 'runtime/media')).FullName
$zip = Join-Path $root 'ffmpeg.zip'
Invoke-WebRequest -Uri 'https://github.com/GyanD/codexffmpeg/releases/download/9.0/ffmpeg-9.0-full_build.zip' -OutFile $zip
if ((Get-FileHash -LiteralPath $zip -Algorithm SHA256).Hash -ne 'f42f0c4b04eae3ac918707ff66e3e0ff0cee527bfa6d322624d4bc1160d5055e') {
    throw 'Gyan FFmpeg 9.0 archive pin mismatch'
}

# Independent executable pins from scripts/native-release/continuation.mjs.
$files = @(
    [ordered]@{ path = 'runtime/media/ffmpeg.exe'; bytes = 222248960; sha256 = '05f4251bce9293c2ab492cb17ca7724a0ffd0d06c881ba2ee83b82a89c2fc740' }
    [ordered]@{ path = 'runtime/media/ffprobe.exe'; bytes = 222044160; sha256 = '51e0780cd881f83749b029ed716cbb841c2eac6289f418050f2f2961b158896b' }
)
$archive = [IO.Compression.ZipFile]::OpenRead($zip)
try {
    foreach ($file in $files) {
        $name = Split-Path -Leaf $file.path
        $entry = $archive.GetEntry("ffmpeg-9.0-full_build/bin/$name")
        if (!$entry -or $entry.Length -ne $file.bytes) { throw "Missing or wrong size for $name" }
        $exe = Join-Path $media $name
        [IO.Compression.ZipFileExtensions]::ExtractToFile($entry, $exe)
        if ((Get-FileHash -LiteralPath $exe -Algorithm SHA256).Hash -ne $file.sha256) {
            throw "Waveform fixture pin mismatch for $name"
        }
    }
} finally {
    $archive.Dispose()
    Remove-Item -LiteralPath $zip
}

# Bind the oracle's own read-time checks to the two pinned entries above.
$manifest = Join-Path $root 'manifest.json'
[IO.File]::WriteAllText($manifest, (ConvertTo-Json -InputObject @{ files = $files } -Depth 3 -Compress))
$env:MUSEBENCH_WORK_PRINT_MANIFEST = (Get-FileHash -LiteralPath $manifest -Algorithm SHA256).Hash.ToLowerInvariant()
$env:MUSEBENCH_WORK_PRINT_PACKAGE = $root
