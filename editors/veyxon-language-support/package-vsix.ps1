param(
    [string]$OutFile = ''
)

$ErrorActionPreference = 'Stop'
$extDir = Split-Path -Parent $MyInvocation.MyCommand.Path
$pkg = Get-Content -Raw (Join-Path $extDir 'package.json') | ConvertFrom-Json

if (-not $OutFile) {
    $OutFile = Join-Path $extDir "$($pkg.name)-$($pkg.version).vsix"
}

$staging = Join-Path $env:TEMP "veyxon-ext-vsix-$([guid]::NewGuid().ToString('N'))"
$payload = Join-Path $staging 'extension'
New-Item -ItemType Directory -Force -Path $payload | Out-Null

try {
    $entryJs = Join-Path $extDir 'src\extension.js'
    if (-not (Test-Path $entryJs)) {
        throw "Missing extension entry point: $entryJs"
    }
    Copy-Item -Path (Join-Path $extDir 'package.json') -Destination $payload
    Copy-Item -Path (Join-Path $extDir 'language-configuration.json') -Destination $payload
    Copy-Item -Path (Join-Path $extDir 'README.md') -Destination $payload
    # Icon may be stored as a real PNG or as base64 text; always package
    # real PNG bytes so editors show the VEYXON logo, not the default icon.
    $iconSrc = Join-Path $extDir 'icon.png'
    $iconBytes = [System.IO.File]::ReadAllBytes($iconSrc)
    $pngSig = [byte[]](0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A)
    $isPng = $iconBytes.Length -ge 8
    if ($isPng) {
        for ($i = 0; $i -lt 8; $i++) {
            if ($iconBytes[$i] -ne $pngSig[$i]) { $isPng = $false; break }
        }
    }
    if (-not $isPng) {
        $iconText = [System.Text.Encoding]::UTF8.GetString($iconBytes).Trim()
        try {
            $iconBytes = [Convert]::FromBase64String($iconText)
        } catch {
            throw "Extension icon is neither a PNG nor base64 PNG text: $iconSrc"
        }
        if ($iconBytes.Length -lt 8 -or $iconBytes[0] -ne 0x89 -or $iconBytes[1] -ne 0x50) {
            throw "Extension icon does not decode to a PNG: $iconSrc"
        }
    }
    [System.IO.File]::WriteAllBytes((Join-Path $payload 'icon.png'), $iconBytes)
    $repoRoot = (Resolve-Path (Join-Path $extDir '..\..')).Path
    foreach ($rootFile in @('ASSET_PROVENANCE.md', 'LICENSE-MIT', 'LICENSE-APACHE')) {
        $p = Join-Path $repoRoot $rootFile
        if (Test-Path $p) {
            Copy-Item -Path $p -Destination $payload
        }
    }
    foreach ($sub in @('src', 'syntaxes', 'snippets', 'icons', 'themes')) {
        $subPath = Join-Path $extDir $sub
        if (-not (Test-Path $subPath)) {
            throw "Missing extension subdirectory: $subPath"
        }
        Copy-Item -Recurse -Path $subPath -Destination $payload
    }

    $contentTypes = @'
<?xml version="1.0" encoding="utf-8"?>
<Types xmlns="http://schemas.microsoft.com/package/2006/content-types">
  <Default Extension=".json" ContentType="application/json"/>
  <Default Extension=".js" ContentType="application/javascript"/>
  <Default Extension=".svg" ContentType="image/svg+xml"/>
  <Default Extension=".png" ContentType="image/png"/>
  <Default Extension=".md" ContentType="text/markdown"/>
  <Default Extension=".vsixmanifest" ContentType="text/xml"/>
  <Override PartName="/extension/LICENSE-MIT" ContentType="text/plain"/>
  <Override PartName="/extension/LICENSE-APACHE" ContentType="text/plain"/>
</Types>
'@
    [System.IO.File]::WriteAllText((Join-Path $staging '[Content_Types].xml'), $contentTypes, [System.Text.UTF8Encoding]::new($false))

    $categories = ($pkg.categories -join ',')
    $manifest = @"
<?xml version="1.0" encoding="utf-8"?>
<PackageManifest Version="2.0.0" xmlns="http://schemas.microsoft.com/developer/vsx-schema/2011">
  <Metadata>
    <Identity Language="en-US" Id="$($pkg.name)" Version="$($pkg.version)" Publisher="$($pkg.publisher)"/>
    <DisplayName>$($pkg.displayName)</DisplayName>
    <Description xml:space="preserve">$($pkg.description)</Description>
    <Categories>$categories</Categories>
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
    [System.IO.Compression.ZipFile]::CreateFromDirectory($staging, $OutFile, [System.IO.Compression.CompressionLevel]::Optimal, $false)
    Write-Output "Packaged: $OutFile ($((Get-Item $OutFile).Length) bytes)"
}
finally {
    Remove-Item -Recurse -Force $staging -ErrorAction SilentlyContinue
}
