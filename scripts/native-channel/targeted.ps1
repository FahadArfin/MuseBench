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
function Test-ExactResult([string]$Name, [int]$ExitCode, [object[]]$Lines) {
    if ($ExitCode -or !$Lines) { return $false }
    $seen = $Lines -cmatch "^test $([regex]::Escape($Name)) \.\.\.( |$)"
    $summaries = @($Lines -cmatch '^test result:')
    return $seen.Count -gt 0 -and $summaries.Count -gt 0 -and
        $summaries[-1] -cmatch '^test result: ok\. 1 passed; 0 failed; 0 ignored;'
}
$failures = @()
foreach ($name in $plan.Keys) {
    [string[]]$target = if ($name -eq 'lib') { '--lib' } else { '--test', $name }
    $cases = @($plan[$name])
    if (!$cases.Count) { throw "Missing cases for $name" }
    Write-Host "Running $($cases.Count) exact cases for $name"
    if ($name -eq 'lib') {
        # A child process abort must not hide subsequent regression results.
        $events = cargo test --locked @options @target --no-run --message-format=json
        if ($LASTEXITCODE) { throw 'Library test build failed' }
        $bins = @($events | ForEach-Object { $_ | ConvertFrom-Json } |
            Where-Object { $_.reason -eq 'compiler-artifact' -and $_.profile.test -and $_.executable })
        if ($bins.Count -ne 1) { throw 'Expected one library test binary' }
        Push-Location "crates/musebench-$Suite"
        try {
            foreach ($case in $cases) {
                $out = & $bins[0].executable --exact $case 2>&1
                $code = $LASTEXITCODE
                $out | Write-Output
                # Nested tests can print between the case name and the parent's ok.
                # Require the exact name, successful process and final parent summary.
                if (!(Test-ExactResult $case $code $out)) {
                    $failures += $case
                }
            }
        } finally { Pop-Location }
        continue
    }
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
