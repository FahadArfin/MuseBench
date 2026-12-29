param([Parameter(Mandatory)][ValidateSet('core','bridge','platform','desktop','integration','public-web','voice','tools')][string]$Suite)
$ErrorActionPreference = 'Stop'
if ($env:GITHUB_ACTIONS -ne 'true' -or $env:RUNNER_ENVIRONMENT -ne 'github-hosted') {
    throw 'Use a disposable GitHub-hosted runner.'
}
if ($Suite -eq 'tools') {
    python -B scripts/rust-migration/test_compat_fixtures.py
    if ($LASTEXITCODE) { throw 'Compatibility fixture tests failed' }
    node --test scripts/native-channel/source-check.test.mjs
    exit $LASTEXITCODE
}
if ($Suite -eq 'voice') {
    Set-Location rust/crates/musebench-voice
    cargo test --locked --no-fail-fast
    $tests = $LASTEXITCODE
    cargo clippy --locked --all-targets -- -D warnings
    if ($tests -or $LASTEXITCODE) { throw 'Voice tests or lint failed' }
    exit 0
}
$env:CARGO_TARGET_DIR = "$PWD\rust\target"
# Windows may expose TEMP as an 8.3 alias. Use one long, unlinked path for
# Rust and Node so recorded profile paths agree with opened directory handles.
$env:TEMP = (New-Item -ItemType Directory -Path "$HOME\mb-test-temp").FullName
$env:TMP = $env:TEMP
$env:MUSEBENCH_LG_BASE = (New-Item -ItemType Directory -Path "$HOME\mb-fixtures").FullName
$env:MUSEBENCH_PROJECT_IMPORT_FIXTURE_BASE = $env:MUSEBENCH_LG_BASE
$runtime = New-Item -ItemType Directory -Force artifacts/rust-migration/runtime-download
$env:MUSEBENCH_LG_NODE = "$runtime\node.exe"
Copy-Item (Get-Command node.exe).Source $env:MUSEBENCH_LG_NODE
if ((Get-FileHash $env:MUSEBENCH_LG_NODE).Hash -ne '33b1bc1a8aca11fd5a4f2699e51019c63c0af30cf437701d07af69be7706771b') { throw 'Node pin mismatch' }
if ($Suite -in 'platform','integration','desktop','bridge') {
    $paths = python -B scripts/rust-migration/build-launch-guard-probes.py
    if ($LASTEXITCODE) { throw 'Broker fixtures failed' }
    . ($paths | Select-Object -Last 1)
    $env:MUSEBENCH_LG_BROKER_PEER = "$env:CARGO_TARGET_DIR\Peer.exe"
    & "$env:SystemRoot\Microsoft.NET\Framework64\v4.0.30319\csc.exe" /nologo /target:exe /platform:x64 /optimize+ "/out:$env:MUSEBENCH_LG_BROKER_PEER" (Resolve-Path scripts/rust-migration/launch-guard-peer.cs).Path
    if ($LASTEXITCODE) { throw 'Peer fixture failed' }
    $env:MUSEBENCH_LG_BROKER_PEER_SHA256 = (Get-FileHash $env:MUSEBENCH_LG_BROKER_PEER).Hash.ToLowerInvariant()
    $helper = New-Item -ItemType Directory -Force native/bin
    $env:MUSEBENCH_LG_HELPER = "$helper\MuseBenchJob.exe"
    & "$env:SystemRoot\Microsoft.NET\Framework64\v4.0.30319\csc.exe" /nologo /target:exe /platform:anycpu /optimize+ /r:System.Web.Extensions.dll "/out:$env:MUSEBENCH_LG_HELPER" (Resolve-Path native/windows-job.cs).Path
    if ($LASTEXITCODE) { throw 'Helper fixture failed' }
    $env:MUSEBENCH_LG_HELPER_SHA256 = (Get-FileHash $env:MUSEBENCH_LG_HELPER).Hash.ToLowerInvariant()
    New-Item -ItemType Directory -Force artifacts/p3-ordinary-profile-tests | Out-Null
}
if ($Suite -ne 'core') {
    # The archived JS implementation is an oracle for parity tests only.
    $archive = 'ec5dd1a6284b9e8ed2ce01437685eb49c8ecef62'
    git fetch --no-tags --depth=1 origin $archive
    if ($LASTEXITCODE) { throw 'Archived comparison source unavailable' }
    if ($Suite -eq 'public-web') {
        git restore --source=$archive --worktree -- electron/app-updates.mjs
        if ($LASTEXITCODE) { throw 'Release comparison source unavailable' }
    } else {
        if ($Suite -eq 'platform') {
            $probe = python -B scripts/rust-migration/hosted-artifact-probe.py
            if ($LASTEXITCODE) { throw 'Pinned test helper failed' }
            . ($probe | Select-Object -Last 1)
            $receipt = python -B scripts/rust-migration/hosted-measurement.py
            if ($LASTEXITCODE) { throw 'Measurement fixture failed' }
            $env:MUSEBENCH_MEASUREMENT_SOURCE_RECEIPT = $receipt | Select-Object -Last 1
        }
        python -B scripts/rust-migration/compat-fixtures.py public
        if ($LASTEXITCODE) { throw 'Staging comparison source failed' }
        $env:MUSEBENCH_REGRESSION_SUITE = $Suite
        python -B scripts/rust-migration/hosted-reference.py
        if ($LASTEXITCODE) { throw 'Reference overlay failed' }
        if ($Suite -in 'integration','platform') {
            node scripts/native-channel/history-fixture.mjs
            if ($LASTEXITCODE) { throw 'H3 fixture failed' }
        }
        if ($Suite -eq 'integration') {
            & "$PSScriptRoot/media-fixture.ps1"
        }
    }
}
Set-Location rust
if ($Suite -eq 'platform') {
    & "$PSScriptRoot/platform-fixtures.ps1"
    cargo build --locked -p musebench-platform --features standalone-image --example storage_profile_fixture
    if ($LASTEXITCODE) { throw 'Building the migration storage host failed' }
}
if ($env:MUSEBENCH_TARGETED -eq 'true') {
    & "$PSScriptRoot/targeted.ps1" -Suite $Suite
    exit $LASTEXITCODE
}
$targets = switch ($Suite) {
    desktop { '-p','musebench-desktop','--features','standalone','--bin','MuseBenchPilot' }
    integration {
        '-p','musebench-desktop','--features','standalone'
        Get-ChildItem crates/musebench-desktop/tests/*.rs | ForEach-Object { '--test'; $_.BaseName }
    }
    platform { '-p','musebench-platform','--features','standalone-image' }
    default { '-p',"musebench-$Suite" }
}
if ($Suite -in 'integration','platform') {
    # Compile together, then isolate deadlines so a hung host cannot hide later failures.
    cargo test --locked --no-run @targets
    if ($LASTEXITCODE) { throw 'Integration compilation failed' }
    $failed = @()
    foreach ($test in (Get-ChildItem crates/musebench-desktop/tests/*.rs)) {
        $name = $test.BaseName
        Write-Host "Testing $name"
        $info = [Diagnostics.ProcessStartInfo]::new('cargo')
        $info.WorkingDirectory = $PWD.Path
        $info.UseShellExecute = $false
        foreach ($arg in @('test','--locked','-p','musebench-desktop','--features','standalone','--test',$name)) {
            $info.ArgumentList.Add($arg)
        }
        $process = [Diagnostics.Process]::Start($info)
        try {
            if (!$process.WaitForExit(600000)) {
                $process.Kill($true)
                $process.WaitForExit()
                $failed += "$name (timeout)"
            } elseif ($process.ExitCode) {
                $failed += $name
            }
        } finally { $process.Dispose() }
    }
    if ($failed) { throw "Failed integration targets $($failed -join ', ')" }
    exit 0
}
cargo test --locked --no-fail-fast @targets
exit $LASTEXITCODE
