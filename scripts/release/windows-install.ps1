param(
    [string]$InstallDir = $(Join-Path $env:LOCALAPPDATA 'Programs\VEYXON'),
    [switch]$NoModifyPath,
    [switch]$NoShortcuts,
    [switch]$NoRegistry,
    [switch]$SystemPath,
    [switch]$Silent
)

$ErrorActionPreference = 'Stop'
$scriptDir = Split-Path -Parent $MyInvocation.MyCommand.Path

function Expand-PayloadIfNeeded([string]$SourceRoot) {
    $payloadZip = Join-Path $SourceRoot 'payload.zip'
    if (Test-Path $payloadZip) {
        $tmpExtract = Join-Path $env:TEMP ("veyxon-sfx-" + [guid]::NewGuid().ToString('N'))
        New-Item -ItemType Directory -Force -Path $tmpExtract | Out-Null
        Add-Type -AssemblyName System.IO.Compression.FileSystem
        [System.IO.Compression.ZipFile]::ExtractToDirectory($payloadZip, $tmpExtract)
        return @{ Root = $tmpExtract; Cleanup = $true }
    }
    return @{ Root = $SourceRoot; Cleanup = $false }
}

function Broadcast-EnvChange {
    try {
        Add-Type -Namespace Win32 -Name NativeMethods -MemberDefinition @'
[System.Runtime.InteropServices.DllImport("user32.dll", SetLastError = true, CharSet = System.Runtime.InteropServices.CharSet.Auto)]
public static extern System.IntPtr SendMessageTimeout(
    System.IntPtr hWnd, uint Msg, System.UIntPtr wParam, string lParam,
    uint fuFlags, uint uTimeout, out System.UIntPtr lpdwResult);
'@ -ErrorAction SilentlyContinue | Out-Null
        [UIntPtr]$res = [UIntPtr]::Zero
        [Win32.NativeMethods]::SendMessageTimeout([IntPtr]0xffff, 0x001A, [UIntPtr]::Zero, 'Environment', 0x0002, 1000, [ref]$res) | Out-Null
    }
    catch {
        # Best-effort notification only.
    }
}

function Add-ToRegistryPath([string]$DirToAdd, [bool]$UseMachine) {
    $subKey = if ($UseMachine) { 'SYSTEM\CurrentControlSet\Control\Session Manager\Environment' } else { 'Environment' }
    $hive = if ($UseMachine) { [Microsoft.Win32.Registry]::LocalMachine } else { [Microsoft.Win32.Registry]::CurrentUser }
    $key = $hive.OpenSubKey($subKey, $true)
    if ($null -eq $key) {
        $key = $hive.CreateSubKey($subKey)
    }
    try {
        $existing = $key.GetValue('Path', '', [Microsoft.Win32.RegistryValueOptions]::DoNotExpandEnvironmentNames)
        if ($null -eq $existing) { $existing = '' }
        $parts = @($existing -split ';' | Where-Object { $_.Trim() -ne '' })
        $normTarget = $DirToAdd.TrimEnd('\').ToLowerInvariant()
        $already = $false
        foreach ($p in $parts) {
            if ($p.Trim().TrimEnd('\').ToLowerInvariant() -eq $normTarget) {
                $already = $true
                break
            }
        }
        if (-not $already) {
            $newPath = ($parts + @($DirToAdd)) -join ';'
            $key.SetValue('Path', $newPath, [Microsoft.Win32.RegistryValueKind]::ExpandString)
            Broadcast-EnvChange
            return $true
        }
        return $false
    }
    finally {
        $key.Close()
    }
}

$payload = Expand-PayloadIfNeeded $scriptDir
try {
    $srcRoot = $payload.Root
    $srcVeyxon = Join-Path $srcRoot 'bin\veyxon.exe'
    $srcRt = Join-Path $srcRoot 'bin\libveyxon_rt_native.a'
    if (-not (Test-Path $srcVeyxon) -or -not (Test-Path $srcRt)) {
        throw "Invalid VEYXON installer payload under '$srcRoot': missing bin\veyxon.exe or bin\libveyxon_rt_native.a."
    }

    $InstallDir = [System.IO.Path]::GetFullPath($InstallDir)
    if (-not $Silent) {
        Write-Host "Installing VEYXON 1.2.4 - Created by Piyush Verma"
        Write-Host "Target directory: $InstallDir"
    }

    New-Item -ItemType Directory -Force -Path $InstallDir | Out-Null
    foreach ($sub in @('bin', 'editors', 'examples', 'docs', 'third-party-notices')) {
        $srcSub = Join-Path $srcRoot $sub
        if (Test-Path $srcSub) {
            $dstSub = Join-Path $InstallDir $sub
            if (Test-Path $dstSub) {
                Remove-Item -Recurse -Force $dstSub
            }
            Copy-Item -Recurse -Force -Path $srcSub -Destination $dstSub
        }
    }
    foreach ($f in @('LICENSE', 'LICENSING_HISTORY.md', 'THIRD_PARTY_NOTICES.md', 'README.md', 'INSTALL.md', 'RELEASE_NOTES.md')) {
        $srcF = Join-Path $srcRoot $f
        if (Test-Path $srcF) {
            Copy-Item -Force -Path $srcF -Destination (Join-Path $InstallDir $f)
        }
    }
    $uninstallSrc = Join-Path $srcRoot 'uninstall.ps1'
    if (-not (Test-Path $uninstallSrc)) {
        $uninstallSrc = Join-Path $scriptDir 'windows-uninstall.ps1'
    }
    if (Test-Path $uninstallSrc) {
        Copy-Item -Force -Path $uninstallSrc -Destination (Join-Path $InstallDir 'uninstall.ps1')
    }

    $binDir = Join-Path $InstallDir 'bin'
    $pathScope = if ($NoModifyPath) { 'none' } elseif ($SystemPath) { 'Machine' } else { 'User' }
    if (-not $NoModifyPath) {
        $changed = Add-ToRegistryPath $binDir ([bool]$SystemPath)
        if (-not $Silent) {
            if ($changed) {
                Write-Host "Added '$binDir' to $pathScope PATH."
            }
            else {
                Write-Host "'$binDir' is already on $pathScope PATH."
            }
        }
    }

    $shortcutsDir = $null
    if (-not $NoShortcuts) {
        try {
            $shortcutsDir = Join-Path $env:APPDATA 'Microsoft\Windows\Start Menu\Programs\VEYXON'
            New-Item -ItemType Directory -Force -Path $shortcutsDir | Out-Null
            $wsh = New-Object -ComObject WScript.Shell
            $lnk = $wsh.CreateShortcut((Join-Path $shortcutsDir 'VEYXON Prompt.lnk'))
            $lnk.TargetPath = 'powershell.exe'
            $lnk.Arguments = "-NoExit -Command `"`$env:PATH = '$binDir;' + `$env:PATH; Set-Location '$InstallDir'; & '$binDir\veyxon.exe' --version`""
            $lnk.WorkingDirectory = $InstallDir
            $lnk.Description = 'Open PowerShell with VEYXON 1.2.4 on PATH'
            $lnk.Save()

            $docPath = Join-Path $InstallDir 'docs\USER_GUIDE.md'
            if (Test-Path $docPath) {
                $docLnk = $wsh.CreateShortcut((Join-Path $shortcutsDir 'VEYXON User Guide.lnk'))
                $docLnk.TargetPath = $docPath
                $docLnk.WorkingDirectory = $InstallDir
                $docLnk.Save()
            }
        }
        catch {
            Write-Warning "Shortcut creation skipped: $($_.Exception.Message)"
        }
    }

    if (-not $NoRegistry) {
        $regPath = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\VEYXON'
        New-Item -Path $regPath -Force | Out-Null
        Set-ItemProperty -Path $regPath -Name 'DisplayName' -Value 'VEYXON 1.2.4 - Created by Piyush Verma'
        Set-ItemProperty -Path $regPath -Name 'DisplayVersion' -Value '1.2.4'
        Set-ItemProperty -Path $regPath -Name 'Publisher' -Value 'Piyush Verma'
        Set-ItemProperty -Path $regPath -Name 'URLInfoAbout' -Value 'https://github.com/piyushverma70/VEYXON_Language'
        Set-ItemProperty -Path $regPath -Name 'InstallLocation' -Value $InstallDir
        Set-ItemProperty -Path $regPath -Name 'UninstallString' -Value "powershell.exe -NoProfile -ExecutionPolicy Bypass -File `"$InstallDir\uninstall.ps1`""
        Set-ItemProperty -Path $regPath -Name 'NoModify' -Value 1 -Type DWord
        Set-ItemProperty -Path $regPath -Name 'NoRepair' -Value 1 -Type DWord
    }

    $manifest = @{
        version = '1.2.4'
        installDir = $InstallDir
        binDir = $binDir
        pathScope = $pathScope
        shortcutsDir = $shortcutsDir
        registryKey = if ($NoRegistry) { $null } else { 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\VEYXON' }
    } | ConvertTo-Json
    [System.IO.File]::WriteAllText((Join-Path $InstallDir '.veyxon-install-manifest.json'), $manifest, [System.Text.UTF8Encoding]::new($false))

    if (-not $Silent) {
        $verOut = & (Join-Path $binDir 'veyxon.exe') --version
        Write-Host "Installed: $verOut"
        $hasLlvm = $null -ne (Get-Command 'llvm-as.exe' -ErrorAction SilentlyContinue)
        $hasGcc = $null -ne (Get-Command 'gcc.exe' -ErrorAction SilentlyContinue)
        if (-not ($hasLlvm -and $hasGcc)) {
            Write-Host "Note: Interpreter, VM, check, test, pkg, and LSP work immediately."
            Write-Host "      Native 'veyxon build' requires LLVM (llvm-as/opt/llc) and MinGW-w64 GCC on PATH (see INSTALL.md)."
        }
        Write-Host "Open a new PowerShell session and run: veyxon --version"
    }
}
finally {
    if ($payload.Cleanup) {
        Remove-Item -Recurse -Force $payload.Root -ErrorAction SilentlyContinue
    }
}
