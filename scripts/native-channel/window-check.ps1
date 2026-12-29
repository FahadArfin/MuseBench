# Use the binary produced in this job. Cargo caches must never select the test host.
$ErrorActionPreference = 'Stop'
if ($env:RUNNER_ENVIRONMENT -ne 'github-hosted') { throw 'Use a disposable hosted runner' }
$hosts = @(Get-ChildItem rust/target/debug -Filter 'MuseBenchPilot-*.exe' -File -Recurse |
    Where-Object { $_.Name -cmatch '^MuseBenchPilot-[a-f0-9]+\.exe$' })
if ($hosts.Count -ne 1) { throw "Expected one standalone test host, found $($hosts.Count)" }
$binary = $hosts[0].FullName
$hash = (Get-FileHash $binary).Hash
git fetch --no-tags --depth=2 origin 37216e9e31badfb13ab086819d7d9fc8f6c59cff
if ($LASTEXITCODE) { throw 'Missing diff fixtures' }
$failed = @()
foreach ($case in 'welcome','keyboard','background','finish-away','reload','escape','auth','cancel','mixed','diff') {
    Write-Host "Checking $case"
    if ($case -eq 'diff') {
        python -B scripts/rust-migration/verify-native-diff.py $binary $hash --mixed
    } else {
        python -B scripts/rust-migration/verify-native-chat.py $binary $hash "--$case"
    }
    if ($LASTEXITCODE) {
        $failed += $case
        $latest = Get-ChildItem rust/target/private-window-proofs -Filter test.log -File -Recurse -ErrorAction SilentlyContinue |
            Sort-Object LastWriteTime -Descending | Select-Object -First 1
        if ($latest) { Get-Content $latest.FullName -Tail 12 }
    }
}
if ($failed) { throw "Window checks failed for $($failed -join ', ')" }
