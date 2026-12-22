param(
    [int]$Runs = 10,
    [int]$Warmups = 2
)

$ErrorActionPreference = 'Stop'
$veyxon = $env:VEYXON
if (-not $veyxon) {
    $cmd = Get-Command veyxon -ErrorAction SilentlyContinue
    if ($cmd) { $veyxon = $cmd.Source }
    elseif (Test-Path 'target\release\veyxon.exe') { $veyxon = (Resolve-Path 'target\release\veyxon.exe').Path }
}
if (-not $veyxon -or -not (Test-Path $veyxon)) {
    throw 'Could not locate veyxon compiler. Set VEYXON, add veyxon to PATH, or build target\release\veyxon.exe.'
}
$tmp = Join-Path ([System.IO.Path]::GetTempPath()) 'veyxon_bench'
New-Item -ItemType Directory -Force -Path $tmp | Out-Null

function Get-Stats {
    param([double[]]$Values)
    $sorted = @($Values | Sort-Object)
    $n = $sorted.Count
    $avg = ($sorted | Measure-Object -Average).Average
    $min = $sorted[0]
    $med = if ($n % 2 -eq 1) { $sorted[[int]($n / 2)] } else { 0.5 * ($sorted[$n / 2 - 1] + $sorted[$n / 2]) }
    $sumSq = 0.0
    foreach ($v in $sorted) { $sumSq += ($v - $avg) * ($v - $avg) }
    $sd = [math]::Sqrt($sumSq / [math]::Max($n, 1))
    [PSCustomObject]@{ Avg = $avg; Med = $med; Min = $min; Sd = $sd }
}

function Measure-PeakKB {
    param([string]$Exe, [string[]]$ArgList)
    $p = New-Object System.Diagnostics.Process
    $p.StartInfo.FileName = $Exe
    $p.StartInfo.Arguments = ($ArgList -join ' ')
    $p.StartInfo.UseShellExecute = $false
    $p.StartInfo.RedirectStandardOutput = $true
    $p.StartInfo.RedirectStandardError = $true
    $p.Start() | Out-Null
    $peak = 0L
    while (-not $p.HasExited) {
        try {
            $p.Refresh()
            if ($p.PeakWorkingSet64 -gt $peak) { $peak = $p.PeakWorkingSet64 }
        } catch {}
        Start-Sleep -Milliseconds 1
    }
    try {
        $p.Refresh()
        if ($p.PeakWorkingSet64 -gt $peak) { $peak = $p.PeakWorkingSet64 }
    } catch {}
    $p.StandardOutput.ReadToEnd() | Out-Null
    $p.StandardError.ReadToEnd() | Out-Null
    $p.WaitForExit()
    $p.Dispose()
    [math]::Round($peak / 1024.0, 1)
}

function Measure-Process {
    param([string]$Exe, [string[]]$ArgList)
    $sw = [System.Diagnostics.Stopwatch]::StartNew()
    $p = New-Object System.Diagnostics.Process
    $p.StartInfo.FileName = $Exe
    $p.StartInfo.Arguments = ($ArgList -join ' ')
    $p.StartInfo.UseShellExecute = $false
    $p.StartInfo.RedirectStandardOutput = $true
    $p.StartInfo.RedirectStandardError = $true
    $p.Start() | Out-Null
    $out = $p.StandardOutput.ReadToEnd().Trim()
    $err = $p.StandardError.ReadToEnd().Trim()
    $p.WaitForExit()
    $sw.Stop()
    $exitCode = $p.ExitCode
    $p.Dispose()
    if ($exitCode -ne 0) {
        throw "Process failed ($Exe $($ArgList -join ' ')): $err"
    }
    $execMs = $null
    if ($err -match 'VEYXON_EXEC_MS=([0-9.]+)') {
        $execMs = [double]$Matches[1]
    }
    [PSCustomObject]@{
        Ms = $sw.Elapsed.TotalMilliseconds
        ExecMs = $execMs
        Out = ($out -replace "\r?\n", ", ")
    }
}

function Measure-Build {
    param([string[]]$ArgList, [string]$WorkDir)
    $sw = [System.Diagnostics.Stopwatch]::StartNew()
    $p = New-Object System.Diagnostics.Process
    $p.StartInfo.FileName = $veyxon
    $p.StartInfo.Arguments = ($ArgList -join ' ')
    if ($WorkDir) { $p.StartInfo.WorkingDirectory = $WorkDir }
    $p.StartInfo.UseShellExecute = $false
    $p.StartInfo.RedirectStandardOutput = $true
    $p.StartInfo.RedirectStandardError = $true
    $p.Start() | Out-Null
    $out = $p.StandardOutput.ReadToEnd()
    $err = $p.StandardError.ReadToEnd()
    $p.WaitForExit()
    $sw.Stop()
    if ($p.ExitCode -ne 0) {
        throw "Build failed ($($ArgList -join ' ')): $err"
    }
    [PSCustomObject]@{ Ms = $sw.Elapsed.TotalMilliseconds; Out = $out.Trim() }
}

# 1. Compilation & Incremental Cache Benchmarks
$buildBenchDir = Join-Path $tmp 'build_bench'
$modBenchDir   = Join-Path $buildBenchDir 'modules'
New-Item -ItemType Directory -Force -Path $buildBenchDir | Out-Null
Copy-Item -Recurse -Force 'examples\modules' $modBenchDir
Remove-Item -Recurse -Force (Join-Path $buildBenchDir '.veyxon-build') -ErrorAction SilentlyContinue

$helloAbs = (Resolve-Path 'examples\native\hello_native.vy').Path
$benchHelloDbg = Join-Path $buildBenchDir 'hello_dbg.exe'
$benchHelloRel = Join-Path $buildBenchDir 'hello_rel.exe'
$modEntry      = Join-Path $modBenchDir 'main.vy'
$modMath       = Join-Path $modBenchDir 'math_utils.vy'
$modOut        = Join-Path $buildBenchDir 'mod_app.exe'

$bDbgCold    = Measure-Build @('build', "`"$helloAbs`"", '--debug', '--no-cache', '-o', "`"$benchHelloDbg`"") $buildBenchDir
$bDbgWarm    = Measure-Build @('build', "`"$helloAbs`"", '--debug', '-o', "`"$benchHelloDbg`"") $buildBenchDir
$bRelCold    = Measure-Build @('build', "`"$helloAbs`"", '--release', '--no-cache', '-o', "`"$benchHelloRel`"") $buildBenchDir
$bRelWarm    = Measure-Build @('build', "`"$helloAbs`"", '--release', '-o', "`"$benchHelloRel`"") $buildBenchDir
$mCold       = Measure-Build @('build', "`"$modEntry`"", '--release', '-o', "`"$modOut`"") $buildBenchDir
$mWarm       = Measure-Build @('build', "`"$modEntry`"", '--release', '-o', "`"$modOut`"") $buildBenchDir
Add-Content -Path $modEntry -Value "`nshow 999`n"
$mEditEntry  = Measure-Build @('build', "`"$modEntry`"", '--release', '-o', "`"$modOut`"") $buildBenchDir
(Get-Content $modMath -Raw) -replace 'return a \+ b', 'return (a + b) + 0' | Set-Content -NoNewline $modMath
$mEditImport = Measure-Build @('build', "`"$modEntry`"", '--release', '-o', "`"$modOut`"") $buildBenchDir

Write-Output "=== Compilation Benchmarks ==="
Write-Output ("  First --debug build   (cold):   {0,7:N2} ms" -f $bDbgCold.Ms)
Write-Output ("  Cached --debug build  (hit):    {0,7:N2} ms  (speedup: {1:N1}x)" -f $bDbgWarm.Ms, ($bDbgCold.Ms / [math]::Max($bDbgWarm.Ms, 0.01)))
Write-Output ("  First --release build (cold):   {0,7:N2} ms" -f $bRelCold.Ms)
Write-Output ("  Cached --release build (hit):   {0,7:N2} ms  (speedup: {1:N1}x)" -f $bRelWarm.Ms, ($bRelCold.Ms / [math]::Max($bRelWarm.Ms, 0.01)))
Write-Output ("  Multi-file first build:         {0,7:N2} ms" -f $mCold.Ms)
Write-Output ("  Multi-file cached build:        {0,7:N2} ms  (speedup: {1:N1}x)" -f $mWarm.Ms, ($mCold.Ms / [math]::Max($mWarm.Ms, 0.01)))
Write-Output ("  Multi-file entry-file edited:   {0,7:N2} ms" -f $mEditEntry.Ms)
Write-Output ("  Multi-file import edited:       {0,7:N2} ms" -f $mEditImport.Ms)
Write-Output ""

# 2. Build all workload executables (excluded from execution benchmark timing)
$suites = @(
    @{ Name = 'hello_native (startup baseline)'; File = 'examples\native\hello_native.vy'; MaxSteps = 1000000 },
    @{ Name = 'arith_mix (int/float/loops)';     File = 'benchmarks\workloads\arith_mix.vy'; MaxSteps = 20000000 },
    @{ Name = 'funcs_fib (calls+fib26+stack)'; File = 'benchmarks\workloads\funcs_fib.vy'; MaxSteps = 20000000 },
    @{ Name = 'strings_work (concat/utf8/fmt)';  File = 'benchmarks\workloads\strings_work.vy'; MaxSteps = 5000000 },
    @{ Name = 'collections_work (list+map+cow)'; File = 'benchmarks\workloads\collections_work.vy'; MaxSteps = 10000000 },
    @{ Name = 'mixed_workload (end-to-end)';     File = 'benchmarks\workloads\mixed_workload.vy'; MaxSteps = 5000000 }
)

Write-Output "Binary sizes:"
foreach ($s in $suites) {
    $stem = [System.IO.Path]::GetFileNameWithoutExtension($s.File)
    $s.Debug = Join-Path $tmp "${stem}_debug.exe"
    $s.Rel   = Join-Path $tmp "${stem}_release.exe"
    & $veyxon build $s.File --debug --no-cache -o $s.Debug | Out-Null
    & $veyxon build $s.File --release --no-cache -o $s.Rel | Out-Null
    Write-Output ("  {0,-18} debug={1,10:N0} B   release={2,9:N0} B" -f $stem, (Get-Item $s.Debug).Length, (Get-Item $s.Rel).Length)
}

foreach ($suite in $suites) {
    Write-Output "`n=== $($suite.Name) (warmups=$Warmups, runs=$Runs) ==="
    $engines = @(
        @{ Label = 'Interpreter';      Exe = $veyxon;       Args = @('run', '--max-steps', "$($suite.MaxSteps)", '--bench-timing', $suite.File) },
        @{ Label = 'Bytecode VM';      Exe = $veyxon;       Args = @('vm',  '--max-steps', "$($suite.MaxSteps)", '--bench-timing', $suite.File) },
        @{ Label = 'Native --debug';   Exe = $suite.Debug; Args = @() },
        @{ Label = 'Native --release'; Exe = $suite.Rel;   Args = @() }
    )
    $firstOut = $null
    foreach ($engine in $engines) {
        for ($w = 0; $w -lt $Warmups; $w++) {
            Measure-Process -Exe $engine.Exe -ArgList $engine.Args | Out-Null
        }
        $times = @()
        $execTimes = @()
        $lastOut = ''
        for ($r = 0; $r -lt $Runs; $r++) {
            $res = Measure-Process -Exe $engine.Exe -ArgList $engine.Args
            $times += $res.Ms
            if ($null -ne $res.ExecMs) { $execTimes += $res.ExecMs }
            $lastOut = $res.Out
        }
        if ($null -eq $firstOut) { $firstOut = $lastOut }
        elseif ($lastOut -ne $firstOut) {
            throw "Parity mismatch on $($suite.Name) ($($engine.Label)): expected [$firstOut], got [$lastOut]"
        }
        $ps = Get-Stats $times
        $peakAvg = Measure-PeakKB -Exe $engine.Exe -ArgList $engine.Args
        $execStr = ""
        if ($execTimes.Count -gt 0) {
            $es = Get-Stats $execTimes
            $execStr = ("  exec(avg={0,7:N2} med={1,7:N2} min={2,7:N2})" -f $es.Avg, $es.Med, $es.Min)
        }
        Write-Output ("  {0,-16} wall(avg={1,7:N2} med={2,7:N2} min={3,7:N2} sd={4,5:N2} ms)  ws={5,7:N1} KB{6}  out=[{7}]" -f $engine.Label, $ps.Avg, $ps.Med, $ps.Min, $ps.Sd, $peakAvg, $execStr, $lastOut)
    }
}

Remove-Item -Recurse -Force $tmp -ErrorAction SilentlyContinue
Remove-Item -Recurse -Force '.veyxon-build' -ErrorAction SilentlyContinue
