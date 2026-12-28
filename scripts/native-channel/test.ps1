$ErrorActionPreference = 'Stop'
$root = Join-Path ([IO.Path]::GetTempPath()) ("MuseBench-channel-" + [guid]::NewGuid())
$app = (New-Item -ItemType Directory "$root/app").FullName
$profile = (New-Item -ItemType Directory "$root/profile").FullName
Set-Content "$profile/history" "fixture"
$exe = "$app/MuseBenchPilot.exe"
Copy-Item "$env:SystemRoot/System32/where.exe" $exe
$commit = '1' * 40
@{sourceCommit=$commit; executableFlavor='standalone-workspace'; target='x86_64-pc-windows-msvc'
  files=@(@{path='MuseBenchPilot.exe';sha256=(Get-FileHash $exe).Hash})} |
    ConvertTo-Json -Depth 5 | Set-Content "$app/manifest.json"
function New-ChannelFixture([string]$version) {
    & "$PSScriptRoot/package.ps1" -Package $app -Output "$root/$version" -Publisher 'CN=MuseBench Fixture' -Version $version -Commit $commit
}
foreach ($version in '1.0.0.0','1.1.0.0') {
    New-ChannelFixture $version
    $feed = ([xml](Get-Content "$root/$version/MuseBench.appinstaller" -Raw)).AppInstaller
    $manifest = ([xml](Get-Content "$root/$version/layout/AppxManifest.xml" -Raw)).Package
    if ($feed.Version -ne $version -or $feed.MainPackage.Version -ne $version -or
        $feed.MainPackage.Name -ne $manifest.Identity.Name -or $manifest.Identity.Version -ne $version -or
        $feed.MainPackage.Publisher -ne $manifest.Identity.Publisher -or
        $feed.Uri -ne 'https://github.com/FahadArfin/MuseBench/releases/download/native-stable/MuseBench.appinstaller' -or
        $feed.MainPackage.Uri -ne "https://github.com/FahadArfin/MuseBench/releases/download/native-stable/MuseBench-$version-x64.msix" -or
        !(Test-Path "$root/$version/MuseBench-$version-x64.msix")) { throw 'Channel mismatch' }
    if ($prior -and ($prior.MainPackage.Name -ne $feed.MainPackage.Name -or
        $prior.MainPackage.Publisher -ne $feed.MainPackage.Publisher -or
        [version]$prior.Version -ge [version]$feed.Version)) { throw 'Unexpected identity change' }
    $prior = $feed
}
Set-Content "$app/profile.txt" 'not for distribution'
try { New-ChannelFixture '1.2.0.0'; throw 'Accepted unrelated file' }
catch { if ($_.Exception.Message -ne 'Unexpected package content') { throw } }
Set-Content $exe 'changed'
try { New-ChannelFixture '1.2.0.0'; throw 'Accepted modified payload' }
catch { if ($_.Exception.Message -ne 'Wrong binary') { throw } }
if ((Get-Content "$profile/history") -ne 'fixture') { throw 'Fixture changed' }
Write-Output 'MSIX layouts, upgrade identities and tamper rejection verified. No app installed.'
if ($env:GITHUB_EVENT_NAME -eq 'workflow_dispatch' -and $env:RUNNER_ENVIRONMENT -eq 'github-hosted') {
    # Use Windows PowerShell only for the in-box Appx deployment module.
    & powershell.exe -NoProfile -NonInteractive -File "$PSScriptRoot/upgrade-test.ps1" -Root $root
    if ($LASTEXITCODE) { throw 'Signed upgrade test failed' }
}
