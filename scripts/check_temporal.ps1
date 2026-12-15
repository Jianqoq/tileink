# Repeat a deterministic Studio playback on one graphics device at a time.
param(
    [ValidateSet('dx12','vulkan')] [string] $Backend = 'dx12',
    [ValidateSet('fsr','fsr2','dlss','dlaa','off')] [string] $Candidate = 'fsr',
    [string] $Executable,
    [string] $BuildDirectory = "bevy_tileink/target",
    [ValidateRange(1,15)] [int] $Rounds = 3
)
$ErrorActionPreference = 'Stop'
Push-Location (Split-Path -Parent $PSScriptRoot)
try {
    $folder = "target/quality-$Backend"
    New-Item -ItemType Directory -Force -Path $folder | Out-Null
    if (-not $Executable) {
        cargo build --manifest-path games/breakwater/Cargo.toml --target-dir $BuildDirectory --release --no-default-features --features "desktop,$Backend" --example quality
        if ($LASTEXITCODE) { exit $LASTEXITCODE }
    }
    $suffix = if ($env:OS -eq "Windows_NT") { ".exe" } else { "" }
    $runner = "$folder/quality$suffix"
    if (-not $Executable) { $Executable = "$BuildDirectory/release/examples/quality$suffix" }
    Copy-Item -LiteralPath $Executable -Destination $runner
    function Invoke-SceneCapture([string] $mode, [string] $name) {
        $path = "$folder/$name"
        $lines = & $runner archipelago $path $mode
        if ($LASTEXITCODE) { throw "Replay failed for $mode" }
        $lines | Set-Content "$path.jsonl" -Encoding UTF8
        return "$path.jsonl"
    }
    Invoke-SceneCapture 'ssaa' 'reference' | Out-Null
    $cases = @('before','after')
    $filters = @{before='off';after=$Candidate}
    $runs = @{before=@();after=@()}
    foreach ($i in 1..$Rounds) {
        foreach ($name in $cases) {
            $runs[$name] += Invoke-SceneCapture $filters[$name] "$name-$i"
        }
        [array]::Reverse($cases)
    }
    $config = @{
        size=@(1920,1080,16)
        reference="$folder/reference"
        regions=@{
            wall=@(660,184,100,112)
            post=@(875,317,38,43)
            window=@(618,235,64,45)
            water=@(241,378,355,237)
            shadow=@(565,272,212,131)
            far=@(0,60,420,200)
        }
        before=@{prefix="$folder/before-$Rounds";runs=$runs.before}
        after=@{prefix="$folder/after-$Rounds";runs=$runs.after}
        limits=@{
            fps=-0.10
            gpu_ms=0.10
            vram_mib=0.20
            'wall.flicker'=0.05
            'post.flicker'=0.05
            'window.sharpness'=-0.05
            'water.motion'=0.10
            'shadow.ghost'=0.10
            'far.missing_edges'=0.10
        }
    }
    $config | ConvertTo-Json -Depth 6 | Set-Content "$folder/check.json" -Encoding UTF8
    python -B scripts/image_quality.py "$folder/check.json" | Tee-Object "$folder/report.json"
    exit $LASTEXITCODE
} finally {
    Pop-Location
}
