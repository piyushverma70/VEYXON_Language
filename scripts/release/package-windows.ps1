param(
    [string]$ReleaseVersion = '1.3.0',
    [string]$OutDir = '',
    [string]$WixBinDir = '',
    [switch]$SkipBuild
)

$ErrorActionPreference = 'Stop'
trap {
    $msg = $_.Exception.Message -replace "[`r`n]+", ' '
    Write-Host "::error::$msg"
    exit 1
}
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

# --- Slim tool bundling helpers -------------------------------------------
# Native builds (crates/veyxon-backend-llvm/src/builder.rs) only run
# llvm-as, opt and llc, then invoke gcc purely as a linker driver over a
# prebuilt object + libveyxon_rt_native.a. Nothing compiles C/C++, so
# cc1/cc1plus, headers, docs and unrelated DLLs/tools are dead weight and
# are excluded below; each exclusion is commented where it happens.

function Get-PeImportedDllNames([string]$Path) {
    # Minimal PE import-table reader: returns the DLL names $Path imports.
    # Used to bundle only the DLLs a tool actually loads instead of every
    # sibling DLL in the source bin folder. System DLLs (kernel32.dll
    # etc.) are returned too; callers ignore names not found next to the
    # tool because Windows resolves those from System32 at runtime.
    $bytes = [System.IO.File]::ReadAllBytes($Path)
    if ($bytes.Length -lt 64 -or $bytes[0] -ne 0x4D -or $bytes[1] -ne 0x5A) { return @() }
    $peOff = [System.BitConverter]::ToInt32($bytes, 0x3C)
    if ($peOff -le 0 -or ($peOff + 24) -gt $bytes.Length) { return @() }
    $numSections = [System.BitConverter]::ToUInt16($bytes, $peOff + 6)
    $optSize = [System.BitConverter]::ToUInt16($bytes, $peOff + 20)
    $optOff = $peOff + 24
    if (($optOff + $optSize) -gt $bytes.Length) { return @() }
    $magic = [System.BitConverter]::ToUInt16($bytes, $optOff)
    # Data directories start at +96 in PE32, +112 in PE32+; the import
    # table is entry 1 (8 bytes per entry).
    $dirBase = if ($magic -eq 0x20B) { 112 } else { 96 }
    $importRva = [System.BitConverter]::ToUInt32($bytes, $optOff + $dirBase + 8)
    # Delay-load import table is directory entry 13; tools such as the
    # LLVM binaries delay-load some sibling DLLs, and missing one breaks
    # them at runtime, so those names are collected too.
    $delayRva = [System.BitConverter]::ToUInt32($bytes, $optOff + $dirBase + (13 * 8))
    if ($importRva -eq 0 -and $delayRva -eq 0) { return @() }
    $sections = @()
    for ($i = 0; $i -lt $numSections; $i++) {
        $s = $optOff + $optSize + ($i * 40)
        $sections += , @(
            [System.BitConverter]::ToUInt32($bytes, $s + 12),  # VirtualAddress
            [System.BitConverter]::ToUInt32($bytes, $s + 8),   # VirtualSize
            [System.BitConverter]::ToUInt32($bytes, $s + 20))  # PointerToRawData
    }
    $rvaToOffset = {
        param([uint32]$Rva)
        foreach ($sec in $sections) {
            if ($Rva -ge $sec[0] -and $Rva -lt ($sec[0] + $sec[1])) {
                return [int]($sec[2] + ($Rva - $sec[0]))
            }
        }
        return -1
    }
    $names = @()
    # Import descriptors are 20 bytes with the name RVA at +12;
    # delay-load descriptors are 32 bytes with the name RVA at +4.
    foreach ($table in @(@($importRva, 20, 12), @($delayRva, 32, 4))) {
        if ($table[0] -eq 0) { continue }
        $descOff = & $rvaToOffset $table[0]
        while ($descOff -ge 0 -and ($descOff + $table[1]) -le $bytes.Length) {
            $nameRva = [System.BitConverter]::ToUInt32($bytes, $descOff + $table[2])
            if ($nameRva -eq 0) { break }
            $nameOff = & $rvaToOffset $nameRva
            if ($nameOff -lt 0) { break }
            $end = $nameOff
            while ($end -lt $bytes.Length -and $bytes[$end] -ne 0) { $end++ }
            $names += [System.Text.Encoding]::ASCII.GetString($bytes, $nameOff, $end - $nameOff)
            $descOff += $table[1]
        }
    }
    return $names
}

function Copy-ToolWithDllClosure([string]$ExePath, [string]$DestDir, [string[]]$ExtraSearchDirs = @()) {
    # Copies one tool exe plus the transitive closure of DLLs it imports
    # that sit next to it (or in $ExtraSearchDirs). Imported names not
    # found there are Windows system DLLs, resolved from System32 at
    # runtime, so they are deliberately not bundled.
    New-Item -ItemType Directory -Force -Path $DestDir | Out-Null
    Copy-Item -Force $ExePath (Join-Path $DestDir (Split-Path -Leaf $ExePath))
    $searchDirs = @((Split-Path -Parent $ExePath)) + $ExtraSearchDirs
    $seen = @{}
    $queue = [System.Collections.Generic.Queue[string]]::new()
    foreach ($n in @(Get-PeImportedDllNames $ExePath)) { $queue.Enqueue($n) }
    while ($queue.Count -gt 0) {
        $name = $queue.Dequeue()
        $key = $name.ToLowerInvariant()
        if ($seen.ContainsKey($key)) { continue }
        $seen[$key] = $true
        if (Test-Path (Join-Path $DestDir $name)) { continue }
        foreach ($dir in $searchDirs) {
            $candidate = Join-Path $dir $name
            if (Test-Path $candidate) {
                Copy-Item -Force $candidate (Join-Path $DestDir $name)
                foreach ($n in @(Get-PeImportedDllNames $candidate)) { $queue.Enqueue($n) }
                break
            }
        }
    }
}

function Copy-MingwLibFiles([string]$SrcDir, [string]$DestDir) {
    # Link-time inputs only: CRT objects (crt2.o, crtbegin.o, crtend.o),
    # libgcc/libgcc_eh, libmingw32/libmingwex, libwinpthread and every
    # Windows import library (kernel32, ntdll, userenv, ws2_32, bcrypt,
    # dbghelp, synchronization from target.rs sys_libs, plus whatever the
    # distro's default gcc link spec adds: advapi32, shell32, user32,
    # msvcrt/ucrt, ...). The exact spec varies by MinGW distro and
    # version, so all import libraries stay; only the large libraries
    # for languages VEYXON never links are dropped: C++ (libstdc++,
    # libsupc++), Fortran (libgfortran, libquadmath), Objective-C
    # (libobjc), OpenMP (libgomp), transactional memory (libitm) and
    # GCJ (libgcj). Headers, .la libtool files and subfolders are not
    # read by the linker driver and are skipped.
    if (-not (Test-Path $SrcDir)) { return }
    New-Item -ItemType Directory -Force -Path $DestDir | Out-Null
    $exclude = @('libstdc++*', 'libsupc++*', 'libgfortran*', 'libquadmath*',
                 'libobjc*', 'libgomp*', 'libitm*', 'libgcj*')
    foreach ($file in Get-ChildItem -Path $SrcDir -File) {
        if ($file.Extension -notin @('.a', '.o', '.specs') -and $file.Name -ne 'specs') { continue }
        $skip = $false
        foreach ($pattern in $exclude) {
            if ($file.Name -like $pattern) { $skip = $true; break }
        }
        if (-not $skip) { Copy-Item -Force $file.FullName (Join-Path $DestDir $file.Name) }
    }
}

function Invoke-StripDebug([string[]]$Paths) {
    # Removes DWARF/debug sections only. Archive symbol tables and
    # exe/dll exports are kept, so linking and loading are unaffected;
    # this only drops data nothing reads at runtime. No-op when no
    # strip.exe is on PATH at packaging time.
    $strip = Get-Command 'strip.exe' -ErrorAction SilentlyContinue
    if (-not $strip) { return }
    foreach ($p in $Paths) {
        & $strip.Source --strip-debug $p
        if ($LASTEXITCODE -ne 0) { Write-Warning "strip --strip-debug failed for $p (kept unstripped)" }
    }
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

    $vsixPath = Join-Path $OutDir 'veyxon-extension-1.3.0.vsix'
    & python (Join-Path $repoRoot 'editors\veyxon-language-support\package-vsix.py') --out $vsixPath
    if ($LASTEXITCODE -ne 0 -or -not (Test-Path $vsixPath)) { throw "Combined VSIX packaging failed." }

    $stage = Join-Path $env:TEMP ("veyxon-win-pkg-" + [guid]::NewGuid().ToString('N'))
    $wixWork = Join-Path $env:TEMP ("veyxon-win-wix-" + [guid]::NewGuid().ToString('N'))
    New-Item -ItemType Directory -Force -Path $stage, $wixWork | Out-Null
    try {
        New-Item -ItemType Directory -Force -Path (Join-Path $stage 'bin'), (Join-Path $stage 'editors'), (Join-Path $stage 'docs') | Out-Null
        Copy-Item -Force $veyxonExe (Join-Path $stage 'bin\veyxon.exe')
        Copy-Item -Force $rtLib (Join-Path $stage 'bin\libveyxon_rt_native.a')
        Copy-Item -Force $vsixPath (Join-Path $stage 'editors\veyxon-extension-1.3.0.vsix')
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
            # Prune obvious dead weight from a prebuilt bundle too: the
            # linker-driver-only usage never reads headers, man/info/
            # locale data or PDBs, and never runs the C/C++/LTO compiler
            # front ends (cc1/cc1plus/lto1). doc/ folders stay because
            # they may carry the bundled tools' license texts.
            $pruneDirs = @('man', 'info', 'locale', 'include', 'include-fixed')
            Get-ChildItem -Path (Join-Path $stage 'tools') -Recurse -Directory |
                Where-Object { $_.Name -in $pruneDirs } |
                Sort-Object { $_.FullName.Length } -Descending |
                ForEach-Object { Remove-Item -Recurse -Force $_.FullName -ErrorAction SilentlyContinue }
            Get-ChildItem -Path (Join-Path $stage 'tools') -Recurse -File |
                Where-Object { $_.Extension -in @('.pdb', '.la') -or $_.Name -like 'cc1*.exe' -or $_.Name -eq 'lto1.exe' } |
                ForEach-Object { Remove-Item -Force $_.FullName -ErrorAction SilentlyContinue }
            Write-Host "Bundled tools from $env:VEYXON_BUNDLE_TOOLS_DIR into tools\"
        } else {
            # Auto-stage LLVM tools and the MinGW-w64 linker subset from
            # PATH so new users need no separate LLVM/MinGW install and
            # no PATH editing. Missing tools only warn; local packaging
            # must not fail.
            $llvmBin = Join-Path $stage 'tools\llvm\bin'
            foreach ($tool in @('llvm-as.exe', 'opt.exe', 'llc.exe')) {
                $cmd = Get-Command $tool -ErrorAction SilentlyContinue
                if ($cmd) {
                    # Only the DLLs the tool actually imports
                    # (transitively), not every sibling DLL: a full
                    # LLVM bin folder also carries clang/lld and other
                    # library DLLs these three tools never load.
                    Copy-ToolWithDllClosure $cmd.Source $llvmBin
                } else {
                    Write-Warning "$tool not found on PATH; not bundled"
                }
            }
            $gcc = Get-Command 'gcc.exe' -ErrorAction SilentlyContinue
            if ($gcc) {
                $mingwRoot = Split-Path -Parent (Split-Path -Parent $gcc.Source)
                $mingwStage = Join-Path $stage 'tools\mingw'
                $mingwBinSrc = Join-Path $mingwRoot 'bin'
                # bin: only the linker-driver chain. gcc.exe drives and
                # collect2 (libexec, below) invokes ld.exe; as.exe stays
                # because the driver/collect2 can shell out to it for
                # assembler inputs. Everything else in a MinGW bin
                # (g++, gdb, dlltool, windres, objdump, ...) is never
                # invoked by a VEYXON native build. Runtime DLLs are
                # included via each tool's import closure, not wholesale.
                foreach ($tool in @('gcc.exe', 'ld.exe', 'as.exe')) {
                    $src = Join-Path $mingwBinSrc $tool
                    if (Test-Path $src) {
                        Copy-ToolWithDllClosure $src (Join-Path $mingwStage 'bin')
                    } else {
                        Write-Warning "$tool not found in $mingwBinSrc; not bundled"
                    }
                }
                # libexec: collect2.exe only, kept at its original
                # relative path so gcc finds it. cc1/cc1plus/lto-wrapper
                # are the C/C++/LTO compiler front ends; gcc here only
                # links a prebuilt object, so they are never executed.
                # DLLs collect2 imports are copied next to it (Windows
                # searches the exe's own folder first), searched in bin
                # too, where MinGW keeps its runtime DLLs.
                $libexecSrc = Join-Path $mingwRoot 'libexec\gcc'
                if (Test-Path $libexecSrc) {
                    foreach ($collect2 in Get-ChildItem -Path $libexecSrc -Recurse -Filter 'collect2.exe' -File) {
                        $rel = $collect2.DirectoryName.Substring($mingwRoot.Length).TrimStart('\')
                        Copy-ToolWithDllClosure $collect2.FullName (Join-Path $mingwStage $rel) @($mingwBinSrc)
                    }
                }
                # lib\gcc\<triple>\<version>: crtbegin/crtend objects,
                # libgcc, libgcc_eh and a specs file if present (see
                # Copy-MingwLibFiles). include/, include-fixed/,
                # plugin/ and 32-bit multilib subfolders are
                # compile-time only or the wrong word size.
                $libGccSrc = Join-Path $mingwRoot 'lib\gcc'
                if (Test-Path $libGccSrc) {
                    foreach ($verDir in Get-ChildItem -Path $libGccSrc -Recurse -Directory) {
                        if ($verDir.Name -ne '32' -and (Test-Path (Join-Path $verDir.FullName 'crtbegin.o'))) {
                            $rel = $verDir.FullName.Substring($mingwRoot.Length).TrimStart('\')
                            Copy-MingwLibFiles $verDir.FullName (Join-Path $mingwStage $rel)
                        }
                    }
                }
                # x86_64-w64-mingw32\bin: gcc/collect2 also search the
                # target-prefixed bin folder for ld/as, so keep those two
                # there as well (with their DLL closure).
                $targetBinSrc = Join-Path $mingwRoot 'x86_64-w64-mingw32\bin'
                foreach ($tool in @('ld.exe', 'as.exe')) {
                    $src = Join-Path $targetBinSrc $tool
                    if (Test-Path $src) {
                        Copy-ToolWithDllClosure $src (Join-Path $mingwStage 'x86_64-w64-mingw32\bin') @($mingwBinSrc)
                    }
                }
                # x86_64-w64-mingw32\lib: CRT + import libraries (see
                # Copy-MingwLibFiles). ldscripts stay: tiny text files
                # ld may read for its default script on some distros.
                $targetLibSrc = Join-Path $mingwRoot 'x86_64-w64-mingw32\lib'
                Copy-MingwLibFiles $targetLibSrc (Join-Path $mingwStage 'x86_64-w64-mingw32\lib')
                $ldscripts = Join-Path $targetLibSrc 'ldscripts'
                if (Test-Path $ldscripts) {
                    Copy-Item -Recurse -Force $ldscripts (Join-Path $mingwStage 'x86_64-w64-mingw32\lib\ldscripts')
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
                'VEYXON itself is source-available under the VEYXON Custom Licence; see'
                'LICENSE and LICENSING_HISTORY.md in the install folder.'
            ) | Set-Content -Path (Join-Path $toolsStage 'TOOLS_LICENSE.txt') -Encoding ASCII
        }

        # Strip debug sections from everything staged that can carry
        # them (see Invoke-StripDebug), after bundling so both the
        # auto-staged and VEYXON_BUNDLE_TOOLS_DIR paths benefit. Docs
        # and examples are plain text (examples are ~150 KB total), so
        # they stay as-is; the size is in the bundled tools above.
        $stripTargets = @((Join-Path $stage 'bin\veyxon.exe'))
        if (Test-Path $toolsStage) {
            $stripTargets += @(Get-ChildItem -Path $toolsStage -Recurse -File |
                Where-Object { $_.Extension -in @('.exe', '.dll') } |
                ForEach-Object { $_.FullName })
        }
        Invoke-StripDebug $stripTargets

        foreach ($doc in @('README.md', 'USER_GUIDE.md', 'INSTALL.md', 'RELEASE_NOTES.md', 'CHANGELOG.md', 'LANGUAGE_SPECIFICATION.md', 'ARCHITECTURE.md', 'NETWORK_RUNTIME_DESIGN.md')) {
            $p = Join-Path $repoRoot $doc
            if (Test-Path $p) {
                Copy-Item -Force $p (Join-Path $stage "docs\$doc")
            }
        }
        foreach ($rootDoc in @('LICENSE', 'LICENSING_HISTORY.md', 'THIRD_PARTY_NOTICES.md', 'ASSET_PROVENANCE.md', 'README.md', 'INSTALL.md', 'RELEASE_NOTES.md')) {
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
