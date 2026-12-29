# Comparison binaries are only for disposable Windows tests, never the app.
$ErrorActionPreference = 'Stop'
function Expand-ComparisonArchive($Url, $Digest, $Name) {
    $archive = Join-Path $env:RUNNER_TEMP "$Name.zip"
    $folder = Join-Path $env:RUNNER_TEMP $Name
    curl.exe --fail --location --silent --show-error --retry 3 --output $archive $Url
    if ($LASTEXITCODE -or (Get-FileHash $archive).Hash -ne $Digest) { throw "$Name archive verification failed" }
    [IO.Compression.ZipFile]::ExtractToDirectory($archive, $folder)
    return $folder
}
$git = Expand-ComparisonArchive 'https://github.com/git-for-windows/git/releases/download/v2.49.0.windows.1/MinGit-2.49.0-64-bit.zip' '971cdee7c0feaa1e41369c46da88d1000a24e79a6f50191c820100338fb7eca5' 'mb-mingit'
$env:MUSEBENCH_TEST_GIT_BIN = "$git\mingw64\bin"
$env:PATH = "$git\cmd;$env:PATH"
# Checksum from the archived electron@45.0.0 npm package.
$electron = Expand-ComparisonArchive 'https://github.com/electron/electron/releases/download/v45.0.0/electron-v45.0.0-win32-x64.zip' 'ae53887a23bb640369c93dbd38c408a2af5c0deb86f2fa76c6c244cb444b7f47' 'mb-electron'
$env:MUSEBENCH_TEST_ELECTRON_NODE = "$electron\electron.exe"
