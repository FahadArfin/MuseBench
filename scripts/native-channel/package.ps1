# Creates unsigned inputs for signing. Never installs or publishes.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Package,
    [Parameter(Mandatory)][string]$Output,
    [Parameter(Mandatory)][string]$Publisher,
    [Parameter(Mandatory)][version]$Version,
    [Parameter(Mandatory)][string]$Commit
)
$ErrorActionPreference = 'Stop'
if ($Version.Revision -ne 0 -or $Version.Major -gt 65535 -or $Version.Minor -gt 65535 -or $Version.Build -gt 65535 -or
    $Publisher -notmatch '^CN=.{1,240}$' -or $Commit -cnotmatch '^[0-9a-f]{40}$') { throw 'Invalid channel identity' }
$inputDir = (Resolve-Path -LiteralPath $Package).Path
$manifest = Get-Content -LiteralPath "$inputDir/manifest.json" -Raw | ConvertFrom-Json
if ($manifest.sourceCommit -cne $Commit -or $manifest.executableFlavor -ne 'standalone-workspace' -or
    $manifest.target -ne 'x86_64-pc-windows-msvc') { throw 'Wrong native package' }
$exe = @($manifest.files | Where-Object path -eq 'MuseBenchPilot.exe')
if ($exe.Count -ne 1 -or (Get-FileHash "$inputDir/MuseBenchPilot.exe").Hash -ne $exe[0].sha256) { throw 'Wrong binary' }
# Never copy unlisted files such as a profile placed alongside a portable build.
$inventory = @{}
foreach ($record in $manifest.files) {
    if ($inventory.ContainsKey($record.path)) { throw 'Duplicate package entry' }
    $inventory[$record.path] = $record.sha256
}
$items = Get-ChildItem -LiteralPath $inputDir -Force -Recurse
foreach ($item in $items) {
    if ($item.Attributes -band [IO.FileAttributes]::ReparsePoint) { throw 'Linked payload' }
    if ($item.PSIsContainer) { continue }
    $name = $item.FullName.Substring($inputDir.Length + 1).Replace('\','/')
    if ($name -ceq 'manifest.json') { continue }
    if (!$inventory.ContainsKey($name) -or (Get-FileHash -LiteralPath $item.FullName).Hash -ne $inventory[$name]) {
        throw 'Unexpected package content'
    }
    $inventory.Remove($name)
}
if ($inventory.Count) { throw 'Incomplete package' }
$make = Get-ChildItem "${env:ProgramFiles(x86)}\Windows Kits\10\bin\*\x64\makeappx.exe" |
    Sort-Object FullName -Descending | Select-Object -First 1
if (!$make) { throw 'Windows SDK required' }
$dest = (New-Item -ItemType Directory -Path $Output).FullName
$stage = (New-Item -ItemType Directory -Path "$dest/layout").FullName
Copy-Item -LiteralPath $inputDir -Destination "$stage/App" -Recurse
Add-Type -AssemblyName System.Drawing
foreach ($size in 44,50,150) {
    $icon = [Drawing.Icon]::new("$PSScriptRoot/../../rust/crates/musebench-desktop/assets/musebench.ico",$size,$size)
    $bitmap = [Drawing.Bitmap]::new($size,$size)
    $graphics = [Drawing.Graphics]::FromImage($bitmap)
    try {
        $graphics.DrawIcon($icon,[Drawing.Rectangle]::new(0,0,$size,$size))
        $bitmap.Save("$stage/Logo$size.png",[Drawing.Imaging.ImageFormat]::Png)
    } finally { $graphics.Dispose(); $bitmap.Dispose(); $icon.Dispose() }
}
$publisherXml = [Security.SecurityElement]::Escape($Publisher)
$id = "Name=""FahadArfin.MuseBench.Native"" Publisher=""$publisherXml"" Version=""$Version"" ProcessorArchitecture=""x64"""
@"
<Package xmlns="http://schemas.microsoft.com/appx/manifest/foundation/windows10"
 xmlns:uap="http://schemas.microsoft.com/appx/manifest/uap/windows10"
 xmlns:desktop6="http://schemas.microsoft.com/appx/manifest/desktop/windows10/6"
 xmlns:rescap="http://schemas.microsoft.com/appx/manifest/foundation/windows10/restrictedcapabilities"
 IgnorableNamespaces="uap desktop6 rescap">
 <Identity $id />
 <Properties>
   <DisplayName>MuseBench</DisplayName><PublisherDisplayName>MuseBench</PublisherDisplayName><Logo>Logo50.png</Logo>
   <desktop6:FileSystemWriteVirtualization>disabled</desktop6:FileSystemWriteVirtualization>
   <desktop6:RegistryWriteVirtualization>disabled</desktop6:RegistryWriteVirtualization>
 </Properties>
 <Dependencies><TargetDeviceFamily Name="Windows.Desktop" MinVersion="10.0.19041.0" MaxVersionTested="10.0.26100.0"/></Dependencies>
 <Resources><Resource Language="en-us"/></Resources>
 <Applications>
   <Application Id="MuseBench" Executable="App\MuseBenchPilot.exe" EntryPoint="Windows.FullTrustApplication">
    <uap:VisualElements DisplayName="MuseBench" Description="MuseBench" BackgroundColor="transparent" Square150x150Logo="Logo150.png" Square44x44Logo="Logo44.png"/>
   </Application>
 </Applications>
 <Capabilities><rescap:Capability Name="runFullTrust"/><rescap:Capability Name="unvirtualizedResources"/></Capabilities>
</Package>
"@ | Set-Content "$stage/AppxManifest.xml" -Encoding utf8
$base = 'https://github.com/FahadArfin/MuseBench/releases/download/native-stable'
$file = "MuseBench-$Version-x64.msix"
& $make.FullName pack /d $stage /p "$dest/$file" /h SHA256 | Select-Object -Last 8
if ($LASTEXITCODE) { throw 'MSIX packing failed' }
@"
<AppInstaller xmlns="http://schemas.microsoft.com/appx/appinstaller/2018" Version="$Version" Uri="$base/MuseBench.appinstaller">
 <MainPackage $id Uri="$base/$file"/>
 <UpdateSettings><OnLaunch HoursBetweenUpdateChecks="0" UpdateBlocksActivation="false" ShowPrompt="true"/></UpdateSettings>
</AppInstaller>
"@ | Set-Content "$dest/MuseBench.appinstaller" -Encoding utf8
