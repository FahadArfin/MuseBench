# Keep both commands and their log handles in the same process across Actions steps.
$ErrorActionPreference = 'Stop'
Set-Location -LiteralPath (Join-Path $env:GITHUB_WORKSPACE 'rust')
$log = Join-Path $env:RUNNER_TEMP 'dev-fetch.log'
rustup toolchain install 1.101.0 --profile minimal *> $log
if ($LASTEXITCODE) { exit $LASTEXITCODE }
cargo +1.101.0 fetch --locked *>> $log
if ($LASTEXITCODE) { exit $LASTEXITCODE }
Set-Content -LiteralPath (Join-Path $env:RUNNER_TEMP 'dev-fetch.ready') -Value $env:GITHUB_SHA
