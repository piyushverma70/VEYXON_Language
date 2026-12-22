param(
    [string]$InstallDir = '',
    [switch]$Silent
)

$ErrorActionPreference = 'Stop'
if (-not $InstallDir) {
    $InstallDir = Split-Path -Parent $MyInvocation.MyCommand.Path
}
$InstallDir = [System.IO.Path]::GetFullPath($InstallDir)

# Prefer uninstalling via canonical Windows Installer ProductCode when registered.
$msiArgs = $null
foreach ($hivePath in @(
    'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\*',
    'HKLM:\Software\Microsoft\Windows\CurrentVersion\Uninstall\*'
)) {
    $match = Get-ItemProperty $hivePath -ErrorAction SilentlyContinue | Where-Object {
        $_.DisplayName -like 'VEYXON*' -and $_.PSChildName -match '^\{[0-9A-Fa-f-]+\}$'
    } | Select-Object -First 1
    if ($match) {
        $msiArgs = @('/x', $match.PSChildName)
        if ($Silent) { $msiArgs += '/qn' }
        break
    }
}

if ($msiArgs) {
    $cwd = (Get-Location).Path.TrimEnd('\').ToLowerInvariant()
    if ($cwd.StartsWith($InstallDir.TrimEnd('\').ToLowerInvariant())) {
        Set-Location $env:TEMP
    }
    $p = Start-Process -FilePath 'msiexec.exe' -ArgumentList $msiArgs -Wait -PassThru
    if ($p.ExitCode -ne 0 -and $p.ExitCode -ne 3010) {
        throw "msiexec uninstall failed with exit code $($p.ExitCode)"
    }
    if (-not $Silent) {
        Write-Host "Uninstalled VEYXON via Windows Installer."
    }
    exit 0
}

# Fallback only for standalone non-MSI script/archive extracts.
$manifestPath = Join-Path $InstallDir '.veyxon-install-manifest.json'
if (-not (Test-Path $manifestPath)) {
    throw "No MSI registration or standalone VEYXON install manifest found under '$InstallDir'."
}

$manifest = Get-Content -Raw $manifestPath | ConvertFrom-Json
$binDir = if ($manifest.binDir) { $manifest.binDir } else { Join-Path $InstallDir 'bin' }
$pathScope = if ($manifest.pathScope) { $manifest.pathScope } else { 'User' }

if ($pathScope -eq 'User' -or $pathScope -eq 'Machine') {
    $subKey = if ($pathScope -eq 'Machine') { 'SYSTEM\CurrentControlSet\Control\Session Manager\Environment' } else { 'Environment' }
    $hive = if ($pathScope -eq 'Machine') { [Microsoft.Win32.Registry]::LocalMachine } else { [Microsoft.Win32.Registry]::CurrentUser }
    $key = $hive.OpenSubKey($subKey, $true)
    if ($null -ne $key) {
        try {
            $existing = $key.GetValue('Path', '', [Microsoft.Win32.RegistryValueOptions]::DoNotExpandEnvironmentNames)
            if ($existing) {
                $normTarget = $binDir.TrimEnd('\').ToLowerInvariant()
                $kept = @($existing -split ';' | Where-Object {
                    $_.Trim() -ne '' -and $_.Trim().TrimEnd('\').ToLowerInvariant() -ne $normTarget
                })
                $newPath = $kept -join ';'
                if ($newPath -ne $existing) {
                    $key.SetValue('Path', $newPath, [Microsoft.Win32.RegistryValueKind]::ExpandString)
                }
            }
        }
        finally {
            $key.Close()
        }
    }
}

if ($manifest.shortcutsDir -and (Test-Path $manifest.shortcutsDir)) {
    Remove-Item -Recurse -Force $manifest.shortcutsDir -ErrorAction SilentlyContinue
}
if ($manifest.registryKey -and (Test-Path $manifest.registryKey)) {
    Remove-Item -Force $manifest.registryKey -ErrorAction SilentlyContinue
}
if (Test-Path $InstallDir) {
    $cwd = (Get-Location).Path.TrimEnd('\').ToLowerInvariant()
    if ($cwd.StartsWith($InstallDir.TrimEnd('\').ToLowerInvariant())) {
        Set-Location $env:TEMP
    }
    Remove-Item -Recurse -Force $InstallDir -ErrorAction SilentlyContinue
}

if (-not $Silent) {
    Write-Host "Uninstalled VEYXON from '$InstallDir'."
}
