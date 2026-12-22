param(
    [string]$ReleaseVersion = '1.0.0-rc.2',
    [string]$DistDir = '',
    [switch]$TestRealUserPath
)

$ErrorActionPreference = 'Stop'
$repoRoot = (Resolve-Path (Join-Path $PSScriptRoot '..\..')).Path
if (-not $DistDir) {
    $DistDir = Join-Path $repoRoot "dist\release-$ReleaseVersion"
}

$msiPath = Join-Path $DistDir "veyxon-$ReleaseVersion-windows-x64.msi"
$setupExe = Join-Path $DistDir "veyxon-$ReleaseVersion-windows-x64-setup.exe"
$vsixPath = Join-Path $DistDir 'veyxon-extension-1.0.0.vsix'

foreach ($req in @($msiPath, $setupExe, $vsixPath)) {
    if (-not (Test-Path $req)) {
        throw "Missing expected distribution asset: $req"
    }
}

Add-Type -AssemblyName System.IO.Compression.FileSystem

function Stop-ProcessTree([int]$RootPid) {
    try {
        & taskkill.exe /PID $RootPid /T /F | Out-Null
    }
    catch {
        try {
            Stop-Process -Id $RootPid -Force -ErrorAction SilentlyContinue
        }
        catch {
            # Best-effort cleanup.
        }
    }
}

function Invoke-BoundedProcess {
    param(
        [string]$Phase,
        [string]$FilePath,
        [string[]]$ArgumentList = @(),
        [int]$TimeoutSeconds = 120,
        [switch]$CaptureOutput
    )

    $sw = [System.Diagnostics.Stopwatch]::StartNew()
    $argString = if ($ArgumentList.Count -gt 0) { $ArgumentList -join ' ' } else { '' }
    Write-Host "[$Phase] Starting (timeout=${TimeoutSeconds}s): $FilePath $argString"

    $psi = New-Object System.Diagnostics.ProcessStartInfo
    $psi.FileName = $FilePath
    $psi.Arguments = $argString
    $psi.UseShellExecute = $false
    $psi.CreateNoWindow = $true
    $psi.WindowStyle = [System.Diagnostics.ProcessWindowStyle]::Hidden
    if ($CaptureOutput) {
        $psi.RedirectStandardOutput = $true
        $psi.RedirectStandardError = $true
    }

    $proc = New-Object System.Diagnostics.Process
    $proc.StartInfo = $psi
    [void]$proc.Start()

    $stdoutTask = $null
    $stderrTask = $null
    if ($CaptureOutput) {
        $stdoutTask = $proc.StandardOutput.ReadToEndAsync()
        $stderrTask = $proc.StandardError.ReadToEndAsync()
    }

    $exited = $proc.WaitForExit($TimeoutSeconds * 1000)
    if (-not $exited) {
        $children = @()
        try {
            $children = @(Get-CimInstance Win32_Process -Filter "ParentProcessId = $($proc.Id)" -ErrorAction SilentlyContinue |
                ForEach-Object { "$($_.ProcessId):$($_.Name)" })
        }
        catch {
            # Ignore CIM probe errors on restricted hosts.
        }
        Stop-ProcessTree $proc.Id
        $outTail = if ($stdoutTask -and $stdoutTask.IsCompleted) { $stdoutTask.Result } else { '' }
        $errTail = if ($stderrTask -and $stderrTask.IsCompleted) { $stderrTask.Result } else { '' }
        $proc.Dispose()
        throw "[$Phase] Timed out after ${TimeoutSeconds}s (pid=$($proc.Id), children=[$($children -join ', ')]). stdout='$outTail' stderr='$errTail'"
    }

    $proc.WaitForExit()
    $exitCode = $proc.ExitCode
    $outText = if ($stdoutTask) { $stdoutTask.GetAwaiter().GetResult() } else { '' }
    $errText = if ($stderrTask) { $stderrTask.GetAwaiter().GetResult() } else { '' }
    $proc.Dispose()
    $sw.Stop()

    Write-Host ("[$Phase] Completed in {0:F2}s (exit={1})" -f $sw.Elapsed.TotalSeconds, $exitCode)
    return @{
        ExitCode = $exitCode
        StdOut   = $outText
        StdErr   = $errText
    }
}

function Get-VeyxonArpEntries {
    $entries = @()
    foreach ($path in @(
        'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\*',
        'HKLM:\Software\Microsoft\Windows\CurrentVersion\Uninstall\*'
    )) {
        $items = Get-ItemProperty $path -ErrorAction SilentlyContinue | Where-Object { $_.DisplayName -like 'VEYXON*' }
        if ($items) { $entries += $items }
    }
    return $entries
}

# 1. Verify combined VSIX archive structure and contents
$vsixInspect = Join-Path $env:TEMP ("veyxon-vsix-verify-" + [guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Force -Path $vsixInspect | Out-Null
try {
    [System.IO.Compression.ZipFile]::ExtractToDirectory($vsixPath, $vsixInspect)
    foreach ($entry in @(
        '[Content_Types].xml',
        'extension.vsixmanifest',
        'extension\package.json',
        'extension\src\extension.js',
        'extension\icons\veyxon.svg',
        'extension\themes\veyxon-icon-theme.json',
        'extension\ASSET_PROVENANCE.md',
        'extension\LICENSE-MIT',
        'extension\LICENSE-APACHE'
    )) {
        if (-not (Test-Path -LiteralPath (Join-Path $vsixInspect $entry))) {
            throw "Combined VSIX missing entry: $entry"
        }
    }
    $vsixPkg = Get-Content -Raw (Join-Path $vsixInspect 'extension\package.json') | ConvertFrom-Json
    if ($vsixPkg.name -ne 'veyxon-extension' -or $vsixPkg.version -ne '1.0.0') {
        throw "Expected VSIX veyxon-extension@1.0.0, found $($vsixPkg.name)@$($vsixPkg.version)"
    }
    if ($vsixPkg.contributes.languages.Count -ne 1 -or $vsixPkg.contributes.iconThemes.Count -ne 1) {
        throw "Combined VSIX must contribute exactly 1 language and 1 iconTheme."
    }
    Write-Host "Combined VSIX check passed: $($vsixPkg.name)@$($vsixPkg.version)"
}
finally {
    Remove-Item -Recurse -Force $vsixInspect -ErrorAction SilentlyContinue
}

# 2. Verify bootstrapper editor probe works without prompting
$probeRes = Invoke-BoundedProcess -Phase 'setup-probe-editors' -FilePath $setupExe -ArgumentList @('--probe-editors') -TimeoutSeconds 30 -CaptureOutput
if ($probeRes.ExitCode -ne 0) {
    throw "setup.exe --probe-editors failed (exit=$($probeRes.ExitCode)): $($probeRes.StdErr)"
}
Write-Host ("Editor probe output:`n" + $probeRes.StdOut.Trim())

# 3. Helper to exercise an installed VEYXON tree end-to-end
function Test-InstalledTree([string]$InstallRoot, [string]$Label, [switch]$SkipNativeBuild) {
    $veyxonExe = Join-Path $InstallRoot 'bin\veyxon.exe'
    $rtLib = Join-Path $InstallRoot 'bin\libveyxon_rt_native.a'
    $bundledVsix = Join-Path $InstallRoot 'editors\veyxon-extension-1.0.0.vsix'
    $uninstallPs1 = Join-Path $InstallRoot 'uninstall.ps1'
    foreach ($reqFile in @($veyxonExe, $rtLib, $bundledVsix, $uninstallPs1)) {
        if (-not (Test-Path $reqFile)) {
            throw "[$Label] Missing installed asset: $reqFile"
        }
    }

    $ver = & $veyxonExe --version
    if ($LASTEXITCODE -ne 0 -or $ver -notmatch 'veyxon 1\.0\.0') {
        throw "[$Label] Unexpected --version output: '$ver'"
    }
    $legacyShim = Join-Path $InstallRoot 'bin\vyron.exe'
    if (Test-Path $legacyShim) {
        $lver = (& cmd /c "`"$legacyShim`" --version 2>nul") -join ''
        if ($LASTEXITCODE -ne 0 -or $lver -notmatch 'veyxon 1\.0\.0') {
            throw "[$Label] Deprecated vyron.exe shim failed: '$lver'"
        }
    }

    $work = Join-Path $env:TEMP ("veyxon-work-" + [guid]::NewGuid().ToString('N'))
    New-Item -ItemType Directory -Force -Path $work | Out-Null
    try {
        $srcFile = Join-Path $work 'starter.vy'
        $code = @'
name = "World"
show "Hello, {name}"

function add(a: i32, b: i32)
    return a + b
end

show add(10, 20)
'@
        [System.IO.File]::WriteAllText($srcFile, $code, [System.Text.UTF8Encoding]::new($false))

        & $veyxonExe check $srcFile | Out-Null
        if ($LASTEXITCODE -ne 0) { throw "[$Label] veyxon check failed" }

        $runOut = (& $veyxonExe $srcFile) -join "`n"
        if ($LASTEXITCODE -ne 0 -or $runOut -ne "Hello, World`n30") {
            throw "[$Label] Unexpected direct 'veyxon file.vy' output: '$runOut'"
        }

        $vmOut = (& $veyxonExe vm $srcFile) -join "`n"
        if ($LASTEXITCODE -ne 0 -or $vmOut -ne "Hello, World`n30") {
            throw "[$Label] Unexpected 'veyxon vm' output: '$vmOut'"
        }

        if (-not $SkipNativeBuild -and (Get-Command 'llvm-as.exe' -ErrorAction SilentlyContinue) -and (Get-Command 'gcc.exe' -ErrorAction SilentlyContinue)) {
            $exeOut = Join-Path $work 'starter.exe'
            & $veyxonExe build $srcFile --release -o $exeOut | Out-Null
            if ($LASTEXITCODE -ne 0 -or -not (Test-Path $exeOut)) {
                throw "[$Label] veyxon build failed"
            }
            $natOut = (& $exeOut) -join "`n"
            if ($LASTEXITCODE -ne 0 -or $natOut -ne "Hello, World`n30") {
                throw "[$Label] Unexpected native output: '$natOut'"
            }
        }
    }
    finally {
        Remove-Item -Recurse -Force $work -ErrorAction SilentlyContinue
    }

    $env:VEYXON_EXE = $veyxonExe
    try {
        $lspScript = Join-Path $repoRoot 'editors\veyxon-language-support\test_lsp_stdio.mjs'
        $lspRes = Invoke-BoundedProcess -Phase "$Label-lsp" -FilePath 'node' -ArgumentList @("`"$lspScript`"") -TimeoutSeconds 45 -CaptureOutput
        if ($lspRes.StdOut) { Write-Host ($lspRes.StdOut.TrimEnd()) }
        if ($lspRes.ExitCode -ne 0) {
            throw "[$Label] LSP stdio test failed (exit=$($lspRes.ExitCode)): $($lspRes.StdErr)"
        }
    }
    finally {
        Remove-Item Env:\VEYXON_EXE -ErrorAction SilentlyContinue
    }
    Write-Host "[$Label] Verified: $ver"
}

function Invoke-Msi([string]$Phase, [string[]]$ArgsList) {
    $res = Invoke-BoundedProcess -Phase $Phase -FilePath 'msiexec.exe' -ArgumentList $ArgsList -TimeoutSeconds 180
    if ($res.ExitCode -ne 0 -and $res.ExitCode -ne 3010) {
        throw "[$Phase] msiexec.exe exited with code $($res.ExitCode)"
    }
}

# 4. Run full live MSI + EXE matrix only when requested on a clean test host
if ($TestRealUserPath) {
    $defDir = Join-Path $env:LOCALAPPDATA 'Programs\VEYXON'
    $existingArp = Get-VeyxonArpEntries
    if ((Test-Path $defDir) -or $existingArp.Count -gt 0) {
        throw "Refusing to run -TestRealUserPath: pre-existing VEYXON installation or ARP entry detected ('$defDir', arp=$($existingArp.Count))."
    }

    $spaceDir = Join-Path $env:TEMP ("Veyxon Space Install " + [guid]::NewGuid().ToString('N'))
    $latinWord = 'Caf' + [char]0x00E9
    $latinDir = Join-Path $env:TEMP ("Veyxon_${latinWord}_" + [guid]::NewGuid().ToString('N'))
    $hindiWord = -join ([char[]]@(0x092A, 0x094D, 0x0930, 0x094B, 0x0917, 0x094D, 0x0930, 0x093E, 0x092E))
    $unicodeDir = Join-Path $env:TEMP ("Veyxon_${hindiWord}_" + [guid]::NewGuid().ToString('N'))

    $userEnvKey = 'HKCU:\Environment'
    $userPathBefore = (Get-Item $userEnvKey).GetValue('Path', '', 'DoNotExpandEnvironmentNames')

    try {
        # A. MSI install to space-containing path + repair + uninstall
        Invoke-Msi 'msi-install-spaces' @('/i', "`"$msiPath`"", '/qn', "INSTALLFOLDER=`"$spaceDir`"", 'ALLUSERS=2', 'MSIINSTALLPERUSER=1')
        Test-InstalledTree $spaceDir 'msi-spaces'
        # Simulate missing binary and verify MSI repair restores it
        Remove-Item -Force (Join-Path $spaceDir 'bin\veyxon.exe')
        Invoke-Msi 'msi-repair-spaces' @('/fa', "`"$msiPath`"", '/qn', "INSTALLFOLDER=`"$spaceDir`"", 'ALLUSERS=2', 'MSIINSTALLPERUSER=1')
        if (-not (Test-Path (Join-Path $spaceDir 'bin\veyxon.exe'))) {
            throw "MSI repair failed to restore bin\veyxon.exe"
        }
        Invoke-Msi 'msi-uninstall-spaces' @('/x', "`"$msiPath`"", '/qn')

        # B. MSI install to Latin-1 accented path -> check native build -> uninstall
        Invoke-Msi 'msi-install-latin' @('/i', "`"$msiPath`"", '/qn', "INSTALLFOLDER=`"$latinDir`"", 'ALLUSERS=2', 'MSIINSTALLPERUSER=1')
        Test-InstalledTree $latinDir 'msi-unicode-latin'
        Invoke-Msi 'msi-uninstall-latin' @('/x', "`"$msiPath`"", '/qn')

        # C. MSI install to Devanagari non-ACP path -> check/run/vm/lsp -> uninstall
        Invoke-Msi 'msi-install-nonacp' @('/i', "`"$msiPath`"", '/qn', "INSTALLFOLDER=`"$unicodeDir`"", 'ALLUSERS=2', 'MSIINSTALLPERUSER=1')
        Test-InstalledTree $unicodeDir 'msi-unicode-nonacp' -SkipNativeBuild
        Invoke-Msi 'msi-uninstall-nonacp' @('/x', "`"$msiPath`"", '/qn')

        # D. EXE clean quiet install to default %LOCALAPPDATA%\Programs\VEYXON + user file preservation + EXE->MSI transition
        $exeInst = Invoke-BoundedProcess -Phase 'setup-exe-quiet-install' -FilePath $setupExe -ArgumentList @('/Q') -TimeoutSeconds 180
        if ($exeInst.ExitCode -ne 0) { throw "setup.exe /Q failed ($($exeInst.ExitCode))" }
        Test-InstalledTree $defDir 'exe-default-clean'

        $arpAfterExe = @(Get-VeyxonArpEntries)
        if ($arpAfterExe.Count -ne 1) {
            throw "Expected exactly 1 ARP entry after EXE install, found $($arpAfterExe.Count)"
        }

        # Fresh PowerShell session reads User PATH from HKCU and executes `veyxon --version`
        $freshCmd = @'
$userPath = (Get-Item 'HKCU:\Environment').GetValue('Path', '', 'DoNotExpandEnvironmentNames')
$env:PATH = [Environment]::ExpandEnvironmentVariables($userPath) + ';' + $env:PATH
$v = & veyxon --version
if ($LASTEXITCODE -ne 0 -or $v -notmatch 'veyxon 1\.0\.0') { exit 11 }
Write-Output $v
'@
        $encodedFresh = [Convert]::ToBase64String([System.Text.Encoding]::Unicode.GetBytes($freshCmd))
        $freshRes = Invoke-BoundedProcess -Phase 'fresh-powershell-path' -FilePath 'powershell.exe' -ArgumentList @(
            '-NoProfile', '-NonInteractive', '-EncodedCommand', $encodedFresh
        ) -TimeoutSeconds 30 -CaptureOutput
        if ($freshRes.ExitCode -ne 0) {
            throw "Fresh PowerShell PATH check failed (exit=$($freshRes.ExitCode)): $($freshRes.StdErr)"
        }
        Write-Host "Fresh PowerShell PATH check passed: $($freshRes.StdOut.Trim())"

        # Add unrelated sentinel file inside InstallDir to verify preservation across upgrades and uninstall
        $sentinel = Join-Path $defDir 'user_saved_project.vy'
        [System.IO.File]::WriteAllText($sentinel, 'show "kept"', [System.Text.UTF8Encoding]::new($false))

        # E. EXE-to-MSI transition + EXE upgrade + MSI-to-EXE transition (single ARP entry always)
        Invoke-Msi 'exe-to-msi-upgrade' @('/i', "`"$msiPath`"", '/qn', 'ALLUSERS=2', 'MSIINSTALLPERUSER=1')
        if (@(Get-VeyxonArpEntries).Count -ne 1) { throw "EXE->MSI left duplicate ARP entries." }
        Test-InstalledTree $defDir 'exe-to-msi'

        $exeUp = Invoke-BoundedProcess -Phase 'msi-to-exe-upgrade' -FilePath $setupExe -ArgumentList @('/Q') -TimeoutSeconds 180
        if ($exeUp.ExitCode -ne 0) { throw "MSI->EXE setup.exe /Q failed ($($exeUp.ExitCode))" }
        if (@(Get-VeyxonArpEntries).Count -ne 1) { throw "MSI->EXE left duplicate ARP entries." }
        if (-not (Test-Path $sentinel)) { throw "Upgrade deleted pre-existing user file '$sentinel'" }

        # Repair via EXE
        Remove-Item -Force (Join-Path $defDir 'LICENSE-MIT')
        $exeRep = Invoke-BoundedProcess -Phase 'setup-exe-repair' -FilePath $setupExe -ArgumentList @('/repair', '/Q') -TimeoutSeconds 180
        if ($exeRep.ExitCode -ne 0 -or -not (Test-Path (Join-Path $defDir 'LICENSE-MIT'))) {
            throw "EXE /repair failed to restore LICENSE-MIT"
        }

        # Uninstall via EXE and verify clean removal + sentinel preservation + User PATH restoration
        $exeUn = Invoke-BoundedProcess -Phase 'setup-exe-uninstall' -FilePath $setupExe -ArgumentList @('/uninstall', '/Q') -TimeoutSeconds 180
        if ($exeUn.ExitCode -ne 0) { throw "setup.exe /uninstall /Q failed ($($exeUn.ExitCode))" }
        if (Test-Path (Join-Path $defDir 'bin\veyxon.exe')) {
            throw "Uninstall failed to remove bin\veyxon.exe"
        }
        if (-not (Test-Path $sentinel)) {
            throw "Uninstall deleted unrelated user file '$sentinel'"
        }
        Remove-Item -Force $sentinel -ErrorAction SilentlyContinue
        if (Test-Path $defDir) {
            Remove-Item -Recurse -Force $defDir -ErrorAction SilentlyContinue
        }

        $userPathAfter = (Get-Item $userEnvKey).GetValue('Path', '', 'DoNotExpandEnvironmentNames')
        $normTarget = (Join-Path $defDir 'bin').TrimEnd('\').ToLowerInvariant()
        $remainingVeyxonPath = @($userPathAfter -split ';' | Where-Object { $_.Trim().TrimEnd('\').ToLowerInvariant() -eq $normTarget })
        if ($remainingVeyxonPath.Count -gt 0) {
            throw "User PATH still contains VEYXON entry after uninstall: $userPathAfter"
        }
        $beforeParts = @($userPathBefore -split ';' | Where-Object { $_.Trim() -ne '' })
        $afterParts = @($userPathAfter -split ';' | Where-Object { $_.Trim() -ne '' })
        foreach ($origEntry in $beforeParts) {
            if ($origEntry.Trim().TrimEnd('\').ToLowerInvariant() -ne $normTarget -and ($afterParts -notcontains $origEntry)) {
                throw "Uninstall dropped unrelated User PATH entry '$origEntry'"
            }
        }
        Write-Host "Verified single-ARP EXE<->MSI transitions, repair, sentinel preservation, and PATH cleanup."
    }
    finally {
        try { Invoke-Msi 'cleanup-msi' @('/x', "`"$msiPath`"", '/qn') } catch {}
        foreach ($d in @($spaceDir, $latinDir, $unicodeDir)) {
            if ($d -and (Test-Path $d)) { Remove-Item -Recurse -Force $d -ErrorAction SilentlyContinue }
        }
    }
}

Write-Host "All Windows installer and distribution verification checks PASSED."
