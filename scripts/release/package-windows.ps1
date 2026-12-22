param(
    [string]$ReleaseVersion = '1.1.0',
    [string]$OutDir = '',
    [string]$WixBinDir = '',
    [switch]$SkipBuild
)

$ErrorActionPreference = 'Stop'
$repoRoot = (Resolve-Path (Join-Path $PSScriptRoot '..\..')).Path
if (-not $OutDir) {
    $OutDir = Join-Path $repoRoot "dist\release-$ReleaseVersion"
}
$OutDir = [System.IO.Path]::GetFullPath($OutDir)
New-Item -ItemType Directory -Force -Path $OutDir | Out-Null

function Resolve-WixBinDir([string]$Requested) {
    $candidates = @()
    if ($Requested) { $candidates += $Requested }
    if ($env:WIX_BIN) { $candidates += $env:WIX_BIN }
    if ($env:WIX) { $candidates += (Join-Path $env:WIX 'bin'); $candidates += $env:WIX }
    $candidates += 'F:\VEYXON\09_TOOLS\wix314'
    foreach ($c in $candidates) {
        if ($c -and (Test-Path (Join-Path $c 'candle.exe')) -and (Test-Path (Join-Path $c 'light.exe')) -and (Test-Path (Join-Path $c 'heat.exe'))) {
            return (Resolve-Path $c).Path
        }
    }
    $candle = Get-Command 'candle.exe' -ErrorAction SilentlyContinue
    if ($candle) {
        return (Split-Path -Parent $candle.Source)
    }
    throw "WiX Toolset 3.14.1 (candle.exe, light.exe, heat.exe) not found. Set -WixBinDir or WIX_BIN."
}

function ConvertTo-MsiNumericVersion([string]$Ver) {
    if ($Ver -match '^(\d+)\.(\d+)\.(\d+)-rc\.(\d+)$') {
        $maj = [int]$Matches[1]
        $rc = [int]$Matches[4]
        if ($maj -ge 1) {
            return "0.99.$rc"
        }
        return "0.0.$rc"
    }
    if ($Ver -match '^(\d+)\.(\d+)\.(\d+)$') {
        return "$($Matches[1]).$($Matches[2]).$($Matches[3])"
    }
    throw "Cannot map release version '$Ver' to numeric Windows Installer version."
}

$wixBin = Resolve-WixBinDir $WixBinDir
$msiVersion = ConvertTo-MsiNumericVersion $ReleaseVersion

Push-Location $repoRoot
try {
    if (-not $SkipBuild) {
        & cargo build --release --locked -p veyxon-rt-native -p veyxon-cli
        if ($LASTEXITCODE -ne 0) { throw "Cargo release build failed." }
    }

    $veyxonExe = Join-Path $repoRoot 'target\release\veyxon.exe'
    $rtLib = Join-Path $repoRoot 'target\release\libveyxon_rt_native.a'
    if (-not (Test-Path $veyxonExe) -or -not (Test-Path $rtLib)) {
        throw "Missing release binary or runtime library under target\release."
    }

    $vsixPath = Join-Path $OutDir 'veyxon-extension-1.1.0.vsix'
    & python (Join-Path $repoRoot 'editors\veyxon-language-support\package-vsix.py') --out $vsixPath
    if ($LASTEXITCODE -ne 0 -or -not (Test-Path $vsixPath)) { throw "Combined VSIX packaging failed." }

    $stage = Join-Path $env:TEMP ("veyxon-win-pkg-" + [guid]::NewGuid().ToString('N'))
    $wixWork = Join-Path $env:TEMP ("veyxon-win-wix-" + [guid]::NewGuid().ToString('N'))
    New-Item -ItemType Directory -Force -Path $stage, $wixWork | Out-Null
    try {
        New-Item -ItemType Directory -Force -Path (Join-Path $stage 'bin'), (Join-Path $stage 'editors'), (Join-Path $stage 'docs') | Out-Null
        Copy-Item -Force $veyxonExe (Join-Path $stage 'bin\veyxon.exe')
        Copy-Item -Force $rtLib (Join-Path $stage 'bin\libveyxon_rt_native.a')
        Copy-Item -Force $vsixPath (Join-Path $stage 'editors\veyxon-extension-1.1.0.vsix')
        Copy-Item -Force (Join-Path $PSScriptRoot 'windows-uninstall.ps1') (Join-Path $stage 'uninstall.ps1')
        Copy-Item -Recurse -Force (Join-Path $repoRoot 'examples') (Join-Path $stage 'examples')

        # Optional bundled tools: when VEYXON_BUNDLE_TOOLS_DIR points at a
        # folder containing llvm\bin and/or mingw\bin, ship it as tools\
        # inside the install folder so new users need no separate LLVM/MinGW
        # install and no PATH editing. `veyxon doctor` and native builds look
        # in <install>\tools first.
        if ($env:VEYXON_BUNDLE_TOOLS_DIR) {
            if (-not (Test-Path $env:VEYXON_BUNDLE_TOOLS_DIR)) {
                throw "VEYXON_BUNDLE_TOOLS_DIR does not exist: $env:VEYXON_BUNDLE_TOOLS_DIR"
            }
            Copy-Item -Recurse -Force $env:VEYXON_BUNDLE_TOOLS_DIR (Join-Path $stage 'tools')
            Write-Host "Bundled tools from $env:VEYXON_BUNDLE_TOOLS_DIR into tools\"
        }

        foreach ($doc in @('README.md', 'USER_GUIDE.md', 'INSTALL.md', 'RELEASE_NOTES.md', 'CHANGELOG.md', 'LANGUAGE_SPECIFICATION.md', 'ARCHITECTURE.md', 'NETWORK_RUNTIME_DESIGN.md')) {
            $p = Join-Path $repoRoot $doc
            if (Test-Path $p) {
                Copy-Item -Force $p (Join-Path $stage "docs\$doc")
            }
        }
        foreach ($rootDoc in @('LICENSE-MIT', 'LICENSE-APACHE', 'THIRD_PARTY_NOTICES.md', 'ASSET_PROVENANCE.md', 'README.md', 'INSTALL.md', 'RELEASE_NOTES.md')) {
            $p = Join-Path $repoRoot $rootDoc
            if (Test-Path $p) {
                Copy-Item -Force $p (Join-Path $stage $rootDoc)
            }
        }

        $noticesDir = Join-Path $stage 'third-party-notices'
        & python (Join-Path $repoRoot 'scripts\package-third-party-notices.py') --target x86_64-pc-windows-gnu --output $noticesDir
        if ($LASTEXITCODE -ne 0) { throw "Failed to package Windows third-party notices." }

        # 1. Harvest shared payload and compile canonical MSI via WiX Toolset 3.14.1
        $harvestWxs = Join-Path $wixWork 'VeyxonFiles.wxs'
        $mainWxs = Join-Path $PSScriptRoot 'wix\veyxon.wxs'
        $msiPath = Join-Path $OutDir "veyxon-$ReleaseVersion-windows-x64.msi"
        if (Test-Path $msiPath) { Remove-Item -Force $msiPath }

        & (Join-Path $wixBin 'heat.exe') dir $stage -nologo -gg -sfrag -srd -sreg -suid -dr INSTALLFOLDER -cg VeyxonFilesGroup -var var.VeyxonStageDir -out $harvestWxs
        if ($LASTEXITCODE -ne 0 -or -not (Test-Path $harvestWxs)) {
            throw "WiX heat.exe failed (exit=$LASTEXITCODE)."
        }

        & (Join-Path $wixBin 'candle.exe') -nologo -arch x64 `
            "-dVeyxonDisplayVersion=$ReleaseVersion" `
            "-dVeyxonMsiVersion=$msiVersion" `
            "-dVeyxonStageDir=$stage" `
            -out "$wixWork\" $mainWxs $harvestWxs
        if ($LASTEXITCODE -ne 0) {
            throw "WiX candle.exe failed (exit=$LASTEXITCODE)."
        }

        # ICE38/ICE64/ICE91 flag dual-scope perUserOrMachine Directory authoring under LocalAppDataFolder;
        # Component KeyPaths are managed explicitly on HKCU/HKLM/HKMU in veyxon.wxs.
        & (Join-Path $wixBin 'light.exe') -nologo -spdb -sice:ICE38 -sice:ICE64 -sice:ICE91 `
            -out $msiPath `
            (Join-Path $wixWork 'veyxon.wixobj') `
            (Join-Path $wixWork 'VeyxonFiles.wixobj')
        if ($LASTEXITCODE -ne 0 -or -not (Test-Path $msiPath)) {
            throw "WiX light.exe failed (exit=$LASTEXITCODE)."
        }
        Write-Host "Created: $msiPath ($((Get-Item $msiPath).Length) bytes)"

        # 2. Build self-contained Rust bootstrapper EXE embedding the canonical MSI
        $setupExe = Join-Path $OutDir "veyxon-$ReleaseVersion-windows-x64-setup.exe"
        if (Test-Path $setupExe) { Remove-Item -Force $setupExe }
        $prevMsiEnv = $env:VEYXON_MSI_PATH
        $prevVerEnv = $env:VEYXON_RELEASE_VERSION
        try {
            $env:VEYXON_MSI_PATH = $msiPath
            $env:VEYXON_RELEASE_VERSION = $ReleaseVersion
            & cargo build --release --locked -p veyxon-setup --bin veyxon-setup
            if ($LASTEXITCODE -ne 0) {
                throw "Cargo build of veyxon-setup failed (exit=$LASTEXITCODE)."
            }
            $builtSetup = Join-Path $repoRoot 'target\release\veyxon-setup.exe'
            if (-not (Test-Path $builtSetup)) {
                throw "Missing compiled bootstrapper at '$builtSetup'."
            }
            Copy-Item -Force $builtSetup $setupExe
            Write-Host "Created: $setupExe ($((Get-Item $setupExe).Length) bytes)"
        }
        finally {
            if ($null -eq $prevMsiEnv) { Remove-Item Env:\VEYXON_MSI_PATH -ErrorAction SilentlyContinue } else { $env:VEYXON_MSI_PATH = $prevMsiEnv }
            if ($null -eq $prevVerEnv) { Remove-Item Env:\VEYXON_RELEASE_VERSION -ErrorAction SilentlyContinue } else { $env:VEYXON_RELEASE_VERSION = $prevVerEnv }
        }
    }
    finally {
        Remove-Item -Recurse -Force $stage, $wixWork -ErrorAction SilentlyContinue
    }
}
finally {
    Pop-Location
}
