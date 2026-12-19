[CmdletBinding()]
param(
 [Parameter(Mandatory)][ValidatePattern('^[a-z0-9]{1,16}$')][string]$Slug,
 [Parameter(Mandatory)][ValidateLength(1,64)][string]$Name,
 [Parameter(Mandatory)][version]$Version,
 [Parameter(Mandatory)][string]$Publisher,
 [Parameter(Mandatory)][ValidatePattern('^[0-9a-fA-F]{40}$')][string]$Thumbprint,
 [Parameter(Mandatory)][string]$Assets,
 [Parameter(Mandatory)][string]$Output,
 [ValidateSet('x64','arm64')][string]$Arch = 'x64',
 [switch]$Sign
)
$ErrorActionPreference = 'Stop'
if ($Slug -cnotmatch '^[a-z0-9]{1,16}$' -or $Version.Revision -ne 0 -or $Version.Major -lt 1 -or
    ($Version.Major,$Version.Minor,$Version.Build | Where-Object { $_ -gt 65535 })) { throw 'Check lowercase slug and four-part MSIX version ending in .0' }
$target = Join-Path $Output "$Slug-$Version-$Arch.msix"
Write-Output "Allternit.$Slug | $Name | https://ai.allternit.com/app/$Slug | $Publisher | $Arch | $target"
if (!$Sign) { return }
if ((Test-Path $target) -or (Test-Path "$target.sha256")) { throw 'Release already exists' }
$cert = Get-Item "Cert:\CurrentUser\My\$Thumbprint"
if (!$cert.HasPrivateKey -or $cert.Subject -cne $Publisher) { throw 'Publisher does not match signing identity' }
function Invoke-ClientTool([string]$File, [string[]]$Arguments) {
    & $File @Arguments
    if ($LASTEXITCODE -ne 0) { throw "$File failed ($LASTEXITCODE)" }
}
$dir = Join-Path ([IO.Path]::GetTempPath()) ([guid]::NewGuid().ToString())
$dest = Join-Path $dir 'package'
New-Item -Type Directory -Path $dir | Out-Null
try {
    foreach ($file in 'Program.cs','AccountApp.csproj') { Copy-Item -LiteralPath (Join-Path $PSScriptRoot $file) -Destination $dir }
    Copy-Item -LiteralPath (Join-Path $Assets 'client.ico') -Destination $dir
    Invoke-ClientTool 'dotnet' @('publish',"$dir/AccountApp.csproj",'-c','Release','-r',"win-$Arch",'--self-contained','true','-o',$dest)
    foreach ($file in 'small.png','tile.png','store.png') { Copy-Item -LiteralPath (Join-Path $Assets $file) -Destination $dest }
    $client = @{ Name=$Name; Slug=$Slug } | ConvertTo-Json
    [IO.File]::WriteAllText("$dest/client.json",$client)
    $display = [Security.SecurityElement]::Escape($Name)
    $subject = [Security.SecurityElement]::Escape($Publisher)
    $manifest = @"
<Package xmlns="http://schemas.microsoft.com/appx/manifest/foundation/windows10" xmlns:uap="http://schemas.microsoft.com/appx/manifest/uap/windows10" xmlns:rescap="http://schemas.microsoft.com/appx/manifest/foundation/windows10/restrictedcapabilities" IgnorableNamespaces="uap rescap">
 <Identity Name="Allternit.$Slug" Publisher="$subject" Version="$Version" ProcessorArchitecture="$Arch"/>
 <Properties><DisplayName>$display</DisplayName><PublisherDisplayName>$subject</PublisherDisplayName><Logo>store.png</Logo></Properties>
 <Dependencies><TargetDeviceFamily Name="Windows.Desktop" MinVersion="10.0.19041.0" MaxVersionTested="10.0.22621.0"/></Dependencies>
 <Resources><Resource Language="en-us"/></Resources>
 <Applications><Application Id="Client" Executable="AccountApp.exe" EntryPoint="Windows.FullTrustApplication">
 <uap:VisualElements DisplayName="$display" Description="$display" BackgroundColor="transparent" Square150x150Logo="tile.png" Square44x44Logo="small.png"/>
 </Application></Applications>
 <Capabilities><rescap:Capability Name="runFullTrust"/></Capabilities>
</Package>
"@
    [IO.File]::WriteAllText("$dest/AppxManifest.xml",$manifest)
    $package = Join-Path $dir 'client.msix'
    Invoke-ClientTool 'makeappx.exe' @('pack','/d',$dest,'/p',$package)
    Invoke-ClientTool 'signtool.exe' @('sign','/fd','SHA256','/sha1',$Thumbprint,'/tr','http://timestamp.digicert.com','/td','SHA256',$package)
    Invoke-ClientTool 'signtool.exe' @('verify','/pa','/all',$package)
    Move-Item -LiteralPath $package -Destination $target
    (Get-FileHash -LiteralPath $target -Algorithm SHA256).Hash | Out-File "$target.sha256" -Encoding ascii -NoClobber
} finally {
    Remove-Item -LiteralPath $dir -Recurse -Force
}
