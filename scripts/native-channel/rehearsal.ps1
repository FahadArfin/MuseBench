# Builds two test package versions from a single verified optimized payload.
# The temporary publisher never produces release assets.
param([Parameter(Mandatory)][string]$Package)
$ErrorActionPreference = 'Stop'
if ($env:RUNNER_ENVIRONMENT -ne 'github-hosted' -or $env:GITHUB_EVENT_NAME -ne 'workflow_dispatch' -or
    $env:CARGO_PROFILE_RELEASE_OPT_LEVEL -eq '0') { throw 'Hosted optimized preview only' }
$root = (New-Item -Type Directory "$env:RUNNER_TEMP/msix-rehearsal-$([guid]::NewGuid())").FullName
foreach ($version in '1.0.0.0','1.1.0.0') {
    & "$PSScriptRoot/package.ps1" -Package $Package -Output "$root/$version" -Publisher 'CN=MuseBench Fixture' -Version $version -Commit $env:GITHUB_SHA
    $feed = ([xml](Get-Content "$root/$version/MuseBench.appinstaller" -Raw)).AppInstaller
    if ($feed.Version -ne $version -or $feed.MainPackage.Version -ne $version -or
        $feed.MainPackage.Uri -cne "https://github.com/FahadArfin/MuseBench/releases/download/native-stable/MuseBench-$version-x64.msix") {
        throw 'Unexpected descriptor'
    }
}
$manifest = (Get-FileHash "$Package/manifest.json").Hash
& powershell.exe -NoProfile -NonInteractive -File "$PSScriptRoot/upgrade-test.ps1" -Root $root -ExpectedManifest $manifest
if ($LASTEXITCODE) { throw 'Real payload upgrade failed' }
