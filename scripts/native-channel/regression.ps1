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
    $helper = New-Item -ItemType Directory -Force native/bin
    $env:MUSEBENCH_LG_HELPER = "$helper\MuseBenchJob.exe"
    & "$env:SystemRoot\Microsoft.NET\Framework64\v4.0.30319\csc.exe" /nologo /target:exe /platform:anycpu /optimize+ /r:System.Web.Extensions.dll "/out:$env:MUSEBENCH_LG_HELPER" native/windows-job.cs
    if ($LASTEXITCODE) { throw 'Helper fixture failed' }
    $env:MUSEBENCH_LG_HELPER_SHA256 = (Get-FileHash $env:MUSEBENCH_LG_HELPER).Hash.ToLowerInvariant()
}
Set-Location rust
$targets = switch ($Suite) {
    desktop { '-p','musebench-desktop','--features','standalone','--bin','MuseBenchPilot' }
    integration {
        '-p','musebench-desktop','--features','standalone'
        Get-ChildItem crates/musebench-desktop/tests/*.rs | ForEach-Object { '--test'; $_.BaseName }
    }
    platform { '-p','musebench-platform','--features','standalone-image' }
    default { '-p',"musebench-$Suite" }
}
cargo test --locked --no-fail-fast @targets
exit $LASTEXITCODE
