# Exact failed cases from run 52496900730, deduplicated across shared desktop hosts.
param([Parameter(Mandatory)][ValidateSet('platform','bridge','integration')][string]$Suite)
$ErrorActionPreference = 'Stop'
$plan = (Get-Content "$PSScriptRoot/regression-targets.json" -Raw | ConvertFrom-Json -AsHashtable)[$Suite]
if (!$plan.Count) { throw "No targets for $Suite" }
$options = switch ($Suite) {
    platform { '-p','musebench-platform','--features','standalone-image' }
    bridge { '-p','musebench-bridge' }
    integration { '-p','musebench-desktop','--features','standalone' }
}
if ($env:MUSEBENCH_TEST_TARGETS) {
    $requested = $env:MUSEBENCH_TEST_TARGETS.Split(',')
    foreach ($item in $requested) {
        if (!$plan.Contains($item)) { throw "Unknown test target $item" }
    }
    foreach ($item in @($plan.Keys)) {
        if ($item -notin $requested) { $plan.Remove($item) }
    }
}
$failures = @()
foreach ($name in $plan.Keys) {
    [string[]]$target = if ($name -eq 'lib') { '--lib' } else { '--test', $name }
    $cases = @($plan[$name])
    if (!$cases.Count) { throw "Missing cases for $name" }
    Write-Host "Running $($cases.Count) exact cases for $name"
    $log = "$env:RUNNER_TEMP/$Suite-$name.log"
    cargo test --locked @options @target -- --exact @cases 2>&1 | Tee-Object -FilePath $log
    $status = $LASTEXITCODE
    $observed = @(Select-String -Path $log -Pattern '^test (\S+) \.\.\. ' | ForEach-Object { $_.Matches[0].Groups[1].Value })
    $missing = @($cases | Where-Object { $_ -cnotin $observed })
    if ($status -or $missing.Count -or !(Select-String -SimpleMatch "test result: ok. $($cases.Count) passed; 0 failed; 0 ignored;" -Path $log -Quiet)) {
        $failures += "$name ($($missing.Count) missing)"
    }
}
if ($failures) { throw "Regression failures $($failures -join ', ')" }
exit 0
