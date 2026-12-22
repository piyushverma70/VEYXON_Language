param(
    [switch]$TryP3 = $true
)

$ErrorActionPreference = "Stop"
$ProbeDir = $PSScriptRoot
Push-Location $ProbeDir

$savedEnv = @{}
foreach ($k in @('TEMP', 'TMP', 'RUSTUP_HOME', 'CARGO_HOME', 'PATH')) {
    if (Test-Path "Env:$k") {
        $savedEnv[$k] = (Get-Item "Env:$k").Value
    } else {
        $savedEnv[$k] = $null
    }
}

try {
    Write-Output "=== 1. Build WASI 0.2 (wasm32-wasip2) ==="
    cargo build --release --target wasm32-wasip2
    if ($LASTEXITCODE -ne 0) { throw "wasm32-wasip2 build failed" }
    $p2Wasm = "target\wasm32-wasip2\release\veyxon-wasi-probe.wasm"

    Write-Output "=== 2. Validate P2 component & inspect WIT ==="
    wasm-tools validate $p2Wasm
    if ($LASTEXITCODE -ne 0) { throw "wasm-tools validate failed for P2" }
    Write-Output "P2_VALIDATE=OK ($((Get-Item $p2Wasm).Length) bytes)"
    wasm-tools component wit $p2Wasm

    Write-Output "=== 3. Execute P2 baseline (no fs, no env) ==="
    wasmtime run $p2Wasm arg1 arg2
    if ($LASTEXITCODE -ne 0) { throw "wasmtime P2 baseline failed" }

    Write-Output "=== 4. Execute P2 with explicit --env ==="
    wasmtime run --env VEYXON_PROBE_ENV=sandbox-ok $p2Wasm
    if ($LASTEXITCODE -ne 0) { throw "wasmtime P2 env failed" }

    Write-Output "=== 5. Capability-based filesystem isolation tests ==="
    $sandboxRoot = Join-Path ([System.IO.Path]::GetTempPath()) 'veyxon_wasi_sandbox'
    $allowedDir = Join-Path $sandboxRoot 'allowed'
    $outsideFile = Join-Path $sandboxRoot 'secret.txt'
    if (Test-Path $sandboxRoot) { Remove-Item -Recurse -Force $sandboxRoot }
    New-Item -ItemType Directory -Force -Path $allowedDir | Out-Null
    Set-Content -Path (Join-Path $allowedDir 'hello.txt') -Value 'inside-preopen-dir' -NoNewline
    Set-Content -Path $outsideFile -Value 'top-secret-outside' -NoNewline

    Write-Output "--- Test A: No --dir (deny by default) ---"
    $outA = (wasmtime run $p2Wasm --probe-fs /sandbox/hello.txt) -join "`n"
    if ($LASTEXITCODE -ne 0) { throw "wasmtime P2 Test A unexpected exit" }
    Write-Output $outA
    if ($outA -notmatch 'FS_ERR\(/sandbox/hello\.txt\)=NotFound') {
        throw "Test A expected FS_ERR NotFound"
    }

    Write-Output "--- Test B: Explicit --dir ${allowedDir}::/sandbox ---"
    $outB = (wasmtime run --dir "${allowedDir}::/sandbox" $p2Wasm --probe-fs /sandbox/hello.txt) -join "`n"
    if ($LASTEXITCODE -ne 0) { throw "wasmtime P2 Test B unexpected exit" }
    Write-Output $outB
    if ($outB -notmatch 'FS_OK\(/sandbox/hello\.txt\)=inside-preopen-dir') {
        throw "Test B expected FS_OK inside-preopen-dir"
    }

    Write-Output "--- Test C: Traversal / outside-preopen access ---"
    $outC = (wasmtime run --dir "${allowedDir}::/sandbox" $p2Wasm --probe-fs /sandbox/../secret.txt --probe-fs $outsideFile) -join "`n"
    if ($LASTEXITCODE -ne 0) { throw "wasmtime P2 Test C unexpected exit" }
    Write-Output $outC
    if ($outC -notmatch 'FS_ERR\(/sandbox/\.\./secret\.txt\)=PermissionDenied' -or $outC -notmatch 'FS_ERR\([^\)]*secret\.txt\)=NotFound') {
        throw "Test C expected FS_ERR rejections for traversal and host path"
    }

    Remove-Item -Recurse -Force $sandboxRoot

    if ($TryP3) {
        Write-Output "=== 6. Build & evaluate WASI 0.3 (wasm32-wasip3) ==="
        $ErrorActionPreference = "Continue"
        cargo build --release --target wasm32-wasip3
        $p3Build = $LASTEXITCODE
        $ErrorActionPreference = "Stop"
        if ($p3Build -eq 0) {
            $p3Wasm = "target\wasm32-wasip3\release\veyxon-wasi-probe.wasm"
            wasm-tools validate $p3Wasm
            Write-Output "P3_VALIDATE=$LASTEXITCODE ($((Get-Item $p3Wasm).Length) bytes)"
            wasm-tools component wit $p3Wasm
            Write-Output "--- Execute P3 with wasmtime run -S p3 ---"
            $ErrorActionPreference = "Continue"
            wasmtime run -S p3 $p3Wasm arg1
            Write-Output "P3_RUN_EXIT=$LASTEXITCODE"
            $ErrorActionPreference = "Stop"
        } else {
            Write-Output "P3_BUILD_EXIT=$p3Build"
        }
    }
} finally {
    foreach ($k in $savedEnv.Keys) {
        if ($null -eq $savedEnv[$k]) {
            Remove-Item "Env:$k" -ErrorAction SilentlyContinue
        } else {
            Set-Item "Env:$k" -Value $savedEnv[$k]
        }
    }
    Pop-Location
}
