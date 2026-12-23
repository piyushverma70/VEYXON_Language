param(
    [string]$ReleaseVersion = '1.1.2',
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

    $vsixPath = Join-Path $OutDir 'veyxon-extension-1.1.2.vsix'
    & python (Join-Path $repoRoot 'editors\veyxon-language-support\package-vsix.py') --out $vsixPath
    if ($LASTEXITCODE -ne 0 -or -not (Test-Path $vsixPath)) { throw "Combined VSIX packaging failed." }

    $stage = Join-Path $env:TEMP ("veyxon-win-pkg-" + [guid]::NewGuid().ToString('N'))
    $wixWork = Join-Path $env:TEMP ("veyxon-win-wix-" + [guid]::NewGuid().ToString('N'))
    New-Item -ItemType Directory -Force -Path $stage, $wixWork | Out-Null
    try {
        New-Item -ItemType Directory -Force -Path (Join-Path $stage 'bin'), (Join-Path $stage 'editors'), (Join-Path $stage 'docs') | Out-Null
        Copy-Item -Force $veyxonExe (Join-Path $stage 'bin\veyxon.exe')
        Copy-Item -Force $rtLib (Join-Path $stage 'bin\libveyxon_rt_native.a')
        Copy-Item -Force $vsixPath (Join-Path $stage 'editors\veyxon-extension-1.1.2.vsix')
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
        } else {
            # Auto-stage LLVM tools (with sibling DLLs) and the MinGW-w64
            # linker subset from PATH so new users need no separate
            # LLVM/MinGW install and no PATH editing. Missing tools only
            # warn; local packaging must not fail.
            $llvmBin = Join-Path $stage 'tools\llvm\bin'
            foreach ($tool in @('llvm-as.exe', 'opt.exe', 'llc.exe')) {
                $cmd = Get-Command $tool -ErrorAction SilentlyContinue
                if ($cmd) {
                    New-Item -ItemType Directory -Force -Path $llvmBin | Out-Null
                    Copy-Item -Force $cmd.Source (Join-Path $llvmBin $tool)
                    $toolDir = Split-Path -Parent $cmd.Source
                    Get-ChildItem -Path $toolDir -Filter '*.dll' -ErrorAction SilentlyContinue |
                        ForEach-Object { Copy-Item -Force $_.FullName (Join-Path $llvmBin $_.Name) }
                } else {
                    Write-Warning "$tool not found on PATH; not bundled"
                }
            }
            $gcc = Get-Command 'gcc.exe' -ErrorAction SilentlyContinue
            if ($gcc) {
                $mingwRoot = Split-Path -Parent (Split-Path -Parent $gcc.Source)
                $mingwStage = Join-Path $stage 'tools\mingw'
                foreach ($sub in @('bin', 'lib\gcc', 'x86_64-w64-mingw32\lib', 'libexec\gcc')) {
                    $src = Join-Path $mingwRoot $sub
                    if (Test-Path $src) {
                        $dst = Join-Path $mingwStage $sub
                        New-Item -ItemType Directory -Force -Path (Split-Path -Parent $dst) | Out-Null
                        Copy-Item -Recurse -Force $src $dst
                    }
                }
                Write-Host "Bundled MinGW-w64 linker subset from $mingwRoot into tools\mingw"
            } else {
                Write-Warning "gcc.exe (MinGW-w64) not found on PATH; not bundled"
            }
        }
        $toolsStage = Join-Path $stage 'tools'
        if (Test-Path $toolsStage) {
            @(
                'Bundled compiler tools (when present in this folder) are third-party'
                'software under their own licenses:'
                '- LLVM tools (llvm-as, opt, llc): Apache License 2.0 WITH LLVM-exception.'
                '- MinGW-w64 (Windows packages): runtime libraries are public domain /'
                '  MIT-style; GCC components are GPL with the GCC Runtime Library Exception.'
                'VEYXON itself is dual-licensed MIT OR Apache-2.0; see LICENSE-MIT and'
                'LICENSE-APACHE in the install folder.'
            ) | Set-Content -Path (Join-Path $toolsStage 'TOOLS_LICENSE.txt') -Encoding ASCII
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

        # Wrap the real VEYXON logo (icon.png) as a PNG-in-ICO for the MSI
        # product icon (Apps & Features). ICO header + one directory entry
        # + the PNG bytes; width/height come from the PNG IHDR chunk.
        $logoPng = Join-Path $repoRoot 'editors\veyxon-language-support\icon.png'
        if (-not (Test-Path $logoPng)) { throw "VEYXON logo not found: $logoPng" }
        $pngBytes = [System.IO.File]::ReadAllBytes($logoPng)
        $pngWidth = [System.Net.IPAddress]::NetworkToHostOrder([System.BitConverter]::ToInt32($pngBytes, 16))
        $pngHeight = [System.Net.IPAddress]::NetworkToHostOrder([System.BitConverter]::ToInt32($pngBytes, 20))
        if ($pngWidth -gt 256 -or $pngHeight -gt 256) { throw "Logo PNG is ${pngWidth}x${pngHeight}; ICO entries cap at 256x256." }
        $iconPath = Join-Path $wixWork 'veyxon.ico'
        $ico = New-Object System.IO.MemoryStream
        $writer = New-Object System.IO.BinaryWriter($ico)
        $writer.Write([uint16]0); $writer.Write([uint16]1); $writer.Write([uint16]1)
        $writer.Write([byte]($pngWidth % 256)); $writer.Write([byte]($pngHeight % 256))
        $writer.Write([byte]0); $writer.Write([byte]0)
        $writer.Write([uint16]1); $writer.Write([uint16]32)
        $writer.Write([uint32]$pngBytes.Length); $writer.Write([uint32]22)
        $writer.Write($pngBytes); $writer.Flush()
        [System.IO.File]::WriteAllBytes($iconPath, $ico.ToArray())
        $writer.Dispose(); $ico.Dispose()
        & (Join-Path $wixBin 'candle.exe') -nologo -arch x64 `
            "-dVeyxonDisplayVersion=$ReleaseVersion" `
            "-dVeyxonMsiVersion=$msiVersion" `
            "-dVeyxonStageDir=$stage" `            "-dVeyxonIconPath=$iconPath" `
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
