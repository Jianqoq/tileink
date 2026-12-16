# Each target runs alone. Validation and CPU readbacks stay outside timed dispatches.
[CmdletBinding()]
param(
    [string]$Output = "target/sampling-regression",
    [string]$Baseline,
    [ValidateRange(20,10000)][int]$Frames = 120,
    [ValidateSet(1,3,5,7,9)][int]$Repeats = 3,
    [double]$MaxDelta = 0.00001,
    [double]$MaxSlowdown = 0.25,
    [double]$QualitySlack = 0.00001,
    [switch]$Validation
)
$ErrorActionPreference = 'Stop'
$priorValidation = $env:TILEINK_TEST_VALIDATION
$priorThreads = $env:RUST_TEST_THREADS
Push-Location (Join-Path $PSScriptRoot '..')
try {
    if ($Baseline) {
        foreach ($api in 'dx12','vulkan') {
            $prior = (Resolve-Path -LiteralPath (Join-Path $Baseline $api)).ProviderPath
            $next = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath((Join-Path $Output $api))
            if ($prior -eq $next) { throw "Set a different output directory to preserve the baseline" }
        }
    }
    $env:RUST_TEST_THREADS = '1'
    $tests = @(foreach ($test in Get-ChildItem tests -File -Filter 'sampling_*.rs') { '--test'; $test.BaseName })
    if (!$tests.Count) { throw 'Missing sampling tests' }
    python scripts/test_sampling_report.py
    if ($LASTEXITCODE) { throw 'Report tests failed' }
    foreach ($api in 'dx12','vulkan') {
        $features = if ($api -eq 'vulkan') { @('--no-default-features','--features','vulkan') } else { @() }
        $env:TILEINK_TEST_VALIDATION = if ($Validation) { '1' } else { $null }
        cargo test --release @features @tests -- --test-threads=1
        if ($LASTEXITCODE) { throw "$api sampling tests failed" }
        $env:TILEINK_TEST_VALIDATION = $null
        $folder = Join-Path $Output $api
        $trials = @()
        foreach ($iteration in 1..$Repeats) {
            $trial = Join-Path $folder "run-$iteration"
            $trials += $trial
            cargo run --release @features --example sampling_lab -- $trial $Frames
            if ($LASTEXITCODE) { throw "$api sampling lab failed" }
        }
        python scripts/sampling_runs.py $folder @trials
        if ($LASTEXITCODE) { throw "$api sampling repeatability check failed" }
    }
    $report = @((Join-Path $Output 'dx12'),(Join-Path $Output 'vulkan'),(Join-Path $Output 'index.html'),
        '--max-delta',$MaxDelta,'--max-slowdown',$MaxSlowdown,'--quality-slack',$QualitySlack)
    if ($Baseline) {
        $report += @('--baseline',(Join-Path $Baseline 'dx12'),(Join-Path $Baseline 'vulkan'))
    }
    python scripts/sampling_report.py @report
    if ($LASTEXITCODE) { throw 'Sampling comparison failed' }
} finally {
    $env:TILEINK_TEST_VALIDATION = $priorValidation
    $env:RUST_TEST_THREADS = $priorThreads
    Pop-Location
}
