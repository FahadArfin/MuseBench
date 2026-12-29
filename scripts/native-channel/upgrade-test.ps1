# Disposable GitHub-hosted Windows runner only. No production signing material.
param([Parameter(Mandatory)][string]$Root, [ValidatePattern("^[a-fA-F0-9]{64}$")][string]$ExpectedManifest)
$profile = Join-Path $Root 'profile'
$ErrorActionPreference = 'Stop'
if ($env:GITHUB_ACTIONS -ne 'true' -or $env:RUNNER_ENVIRONMENT -ne 'github-hosted' -or
    $env:GITHUB_EVENT_NAME -ne 'workflow_dispatch') { throw 'Hosted dispatch only' }
$sign = Get-ChildItem "${env:ProgramFiles(x86)}\Windows Kits\10\bin\*\x64\signtool.exe" |
    Sort-Object FullName -Descending | Select-Object -First 1
if (!$sign) { throw 'Windows SDK required' }
if (Get-AppxPackage -Name FahadArfin.MuseBench.Native) { throw 'Expected clean runner' }
$cert = New-SelfSignedCertificate -Type CodeSigningCert -Subject 'CN=MuseBench Fixture' -KeyExportPolicy NonExportable -CertStoreLocation Cert:\CurrentUser\My -NotAfter (Get-Date).AddHours(2)
try {
    $public = Export-Certificate -Cert $cert -FilePath "$root/fixture.cer"
    $trust = Import-Certificate -FilePath $public.FullName -CertStoreLocation Cert:\LocalMachine\TrustedPeople
    $session = [guid]::NewGuid().ToString()
    Add-Type -AssemblyName System.Security
    $scope = [Security.Cryptography.DataProtectionScope]::CurrentUser
    $browser = (New-Item -ItemType Directory "$profile/webview-partitions/personal-official-v1" -Force).FullName
    $cookie = "$browser/session.fixture"
    [IO.File]::WriteAllBytes($cookie,[Security.Cryptography.ProtectedData]::Protect([Text.Encoding]::UTF8.GetBytes($session),$null,$scope))
    $db = "$profile/chat.sqlite"
    python -c "import sqlite3,sys; db=sqlite3.connect(sys.argv[1]); db.execute('create table chat(id integer primary key, content text)'); db.execute('insert into chat values(1,?)',('prior conversation',)); db.commit()" $db
    if ($LASTEXITCODE) { throw 'Failed creating fixture' }
    foreach ($v in '1.0.0.0','1.1.0.0') {
        $msix = "$root/$v/MuseBench-$v-x64.msix"
        & $sign.FullName sign /fd SHA256 /sha1 $cert.Thumbprint $msix
        if ($LASTEXITCODE) { throw 'Fixture signing failed' }
        # Windows validates the MSIX signature during deployment using TrustedPeople.
        # The disposable certificate is intentionally not a trusted root.
        Add-AppxPackage -Path $msix
        $pkg = Get-AppxPackage -Name FahadArfin.MuseBench.Native
        if (!$pkg -or $pkg.Version -ne $v -or $pkg.Publisher -ne $cert.Subject) { throw 'Registration mismatch' }
        if ($ExpectedManifest) {
            $installed = Join-Path $pkg.InstallLocation 'App'
            if ((Get-FileHash "$installed/manifest.json").Hash -ne $ExpectedManifest) { throw 'Installed manifest changed' }
            $manifest = Get-Content "$installed/manifest.json" -Raw -Encoding UTF8 | ConvertFrom-Json
            foreach ($entry in $manifest.files) {
                if ((Get-FileHash -LiteralPath (Join-Path $installed $entry.path)).Hash -ne $entry.sha256) {
                    throw "Installed payload mismatch for $($entry.path)"
                }
            }
            Write-Output "Verified $($manifest.files.Count) installed files for $v."
        }
        $state = "$env:LOCALAPPDATA\Packages\$($pkg.PackageFamilyName)\LocalState"
        $file = "$state\native-profile-path.txt"
        if ($v -eq '1.0.0.0') {
            New-Item -ItemType Directory -Force $state | Out-Null
            [IO.File]::WriteAllText($file,$profile)
            $first = $pkg.PackageFamilyName
        }
        if ($pkg.PackageFamilyName -ne $first -or [IO.File]::ReadAllText($file) -cne $profile) { throw 'Profile location changed' }
        $raw = [Security.Cryptography.ProtectedData]::Unprotect([IO.File]::ReadAllBytes($cookie),$null,$scope)
        if ([Text.Encoding]::UTF8.GetString($raw) -cne $session) { throw 'Session fixture mismatch' }
        python -c "import sqlite3,sys; db=sqlite3.connect(sys.argv[1]); assert db.execute('select * from chat').fetchall()==[(1,'prior conversation')]" $db
        if ($LASTEXITCODE) { throw 'Chat history mismatch' }
    }
    Write-Output 'MSIX upgrade retained package family, profile bookmark, SQLite row and DPAPI fixture.'
} finally {
    if ($trust) { Remove-Item -LiteralPath "Cert:\LocalMachine\TrustedPeople\$($trust.Thumbprint)" }
    Remove-Item -LiteralPath "Cert:\CurrentUser\My\$($cert.Thumbprint)" -DeleteKey
}
