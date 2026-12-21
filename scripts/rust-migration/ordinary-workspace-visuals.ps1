#requires -Version 7
# Invoke via invoke-private-desktop.ps1 with the current standalone debug test binary.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$TestHost,
    [Parameter(Mandatory)][string]$TestHostSha256,
    [Parameter(Mandatory)][string]$Dir,
    [switch]$ConnectedProject
)
$ErrorActionPreference = 'Stop'
$tag = $env:MUSEBENCH_PROBE_DESKTOP
if ($tag -cnotmatch '^MuseBenchProbe[a-f0-9]{32}$' -or
    [MuseBenchTestDesktop]::Current() -cne $tag -or [MuseBenchTestDesktop]::Input() -ceq $tag) {
    throw 'The operator requires a newly allocated private desktop.'
}
$exe = (Get-Item -LiteralPath $TestHost).FullName
if ([IO.Path]::GetFileName($exe) -notmatch '^MuseBenchPilot-[a-f0-9]+\.exe$' -or
    (Get-FileHash -LiteralPath $exe -Algorithm SHA256).Hash -ne $TestHostSha256) {
    throw 'Unexpected native test binary.'
}
$root = (New-Item -ItemType Directory -Path $Dir).FullName
$env:RUST_MIN_STACK = '67108864'
if ($ConnectedProject) {
    $target = (Get-Item -LiteralPath $exe).Directory.Parent.Parent.FullName
    $expected = [IO.Path]::GetFullPath((Join-Path $target 'private-window-proofs'))
    if ([IO.Path]::GetDirectoryName($root) -ne $expected) {
        throw 'Use a fresh private-window-proofs subdirectory under the test Cargo target.'
    }
    $env:CARGO_TARGET_DIR = $target
    $run = (New-Item -ItemType Directory -Path (Join-Path $root 'run')).FullName
    $process = Start-Process -FilePath $exe -ArgumentList '--ignored','--test-threads=1','--nocapture','private_connected_project_hub' `
        -WorkingDirectory $run -RedirectStandardOutput "$root/out.log" -RedirectStandardError "$root/err.log" `
        -WindowStyle Hidden -PassThru
    if (!$process.WaitForExit(90000)) {
        $process.Kill($true)
        $process.WaitForExit()
        throw 'Connected project window timed out.'
    }
    if ($process.ExitCode -ne 0 -or !(Test-Path -LiteralPath "$run/observed.json")) {
        Get-Content -LiteralPath "$root/err.log" -Tail 15
        throw 'Connected project proof failed.'
    }
    Get-Content -LiteralPath "$run/observed.json"
    return
}
foreach ($view in 'home','chat') {
    $folder = (New-Item -ItemType Directory -Path (Join-Path $root $view)).FullName
    $env:MUSEBENCH_VISUAL_CHAT = if ($view -eq 'chat') { '1' } else { $null }
    Push-Location -LiteralPath $folder
    try {
        & $exe --ignored --test-threads=1 --nocapture private_workspace_visuals
        if ($LASTEXITCODE -ne 0) { throw "Native $view rendering failed." }
        foreach ($name in "$view.jpg",'profile.jpg','settings.jpg') {
            $file = Get-Item -LiteralPath $name
            if (!$file.Length) { throw "Empty $name" }
            Get-FileHash -LiteralPath $file.FullName -Algorithm SHA256
        }
    } finally {
        Pop-Location
    }
}
