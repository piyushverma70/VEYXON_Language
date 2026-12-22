param(
    [string]$OutFile = ''
)

$ErrorActionPreference = 'Stop'
$extDir = Split-Path -Parent $MyInvocation.MyCommand.Path
$pkg = Get-Content -Raw (Join-Path $extDir 'package.json') | ConvertFrom-Json

if (-not $OutFile) {
    $OutFile = Join-Path $extDir "$($pkg.name)-$($pkg.version).vsix"
}

$staging = Join-Path $env:TEMP "veyxon-vsix-$([guid]::NewGuid().ToString('N'))"
$payload = Join-Path $staging 'extension'
New-Item -ItemType Directory -Force -Path $payload | Out-Null

try {
    Copy-Item -Path (Join-Path $extDir 'package.json') -Destination $payload
    Copy-Item -Path (Join-Path $extDir 'language-configuration.json') -Destination $payload
    Copy-Item -Path (Join-Path $extDir 'README.md') -Destination $payload
    Copy-Item -Path (Join-Path (Split-Path -Parent (Split-Path -Parent $extDir)) 'ASSET_PROVENANCE.md') -Destination $payload
    Copy-Item -Path (Join-Path (Split-Path -Parent (Split-Path -Parent $extDir)) 'LICENSE-MIT') -Destination (Join-Path $payload 'LICENSE-MIT.txt')
    Copy-Item -Path (Join-Path (Split-Path -Parent (Split-Path -Parent $extDir)) 'LICENSE-APACHE') -Destination (Join-Path $payload 'LICENSE-APACHE.txt')
    Copy-Item -Recurse -Path (Join-Path $extDir 'icons') -Destination $payload
    Copy-Item -Recurse -Path (Join-Path $extDir 'themes') -Destination $payload

    $contentTypes = @'
<?xml version="1.0" encoding="utf-8"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
  <Default Extension=".json" ContentType="application/json"/>
  <Default Extension=".svg" ContentType="image/svg+xml"/>
  <Default Extension=".md" ContentType="text/markdown"/>
  <Default Extension=".txt" ContentType="text/plain"/>
  <Default Extension=".vsixmanifest" ContentType="text/xml"/>
</Types>
'@
    [System.IO.File]::WriteAllText((Join-Path $staging '[Content_Types].xml'), $contentTypes, [System.Text.UTF8Encoding]::new($false))

    $manifest = @"
<?xml version="1.0" encoding="utf-8"?>
<PackageManifest Version="2.0.0" xmlns="http://schemas.microsoft.com/developer/vsx-schema/2011">
  <Metadata>
    <Identity Language="en-US" Id="$($pkg.name)" Version="$($pkg.version)" Publisher="$($pkg.publisher)"/>
    <DisplayName>$($pkg.displayName)</DisplayName>
    <Description xml:space="preserve">$($pkg.description)</Description>
    <Categories>Themes,Programming Languages</Categories>
  </Metadata>
  <Installation>
    <InstallationTarget Id="Microsoft.VisualStudio.Code"/>
  </Installation>
  <Dependencies/>
  <Assets>
    <Asset Type="Microsoft.VisualStudio.Code.Manifest" Path="extension/package.json" Addressable="true"/>
  </Assets>
</PackageManifest>
"@
    [System.IO.File]::WriteAllText((Join-Path $staging 'extension.vsixmanifest'), $manifest, [System.Text.UTF8Encoding]::new($false))

    if (Test-Path $OutFile) {
        Remove-Item -Force $OutFile
    }
    Add-Type -AssemblyName System.IO.Compression
    Add-Type -AssemblyName System.IO.Compression.FileSystem
    $stagingFull = (Resolve-Path $staging).Path.TrimEnd('\')
    [System.IO.Compression.ZipFile]::CreateFromDirectory($stagingFull, $OutFile, [System.IO.Compression.CompressionLevel]::Optimal, $false)
    Write-Output "Packaged: $OutFile ($((Get-Item $OutFile).Length) bytes)"
}
finally {
    Remove-Item -Recurse -Force $staging -ErrorAction SilentlyContinue
}
