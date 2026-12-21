# Build a local Windows extension. NVIDIA SDK libraries stay on the host.
param([string]$Blender = "blender.exe", [string]$AgilitySdk)
$ErrorActionPreference = "Stop"
Push-Location (Join-Path $PSScriptRoot "../..")
try {
    $metadata = cargo metadata --format-version 1 --no-deps | ConvertFrom-Json
    if ($LASTEXITCODE -ne 0) { throw "Cargo metadata failed" }
    $directory = "blender"
    if ($AgilitySdk) {
        $manifest = Join-Path $AgilitySdk "Microsoft.Direct3D.D3D12.nuspec"
        $package = ([xml](Get-Content -LiteralPath $manifest -Raw)).package.metadata
        if ($package.id -ne "Microsoft.Direct3D.D3D12" -or $package.version -notmatch '^1\.620\.\d+$') {
            throw "Expected the extracted Microsoft.Direct3D.D3D12 retail 1.620 package"
        }
        $core = Join-Path $AgilitySdk "build/native/bin/x64/D3D12Core.dll"
        $signature = Get-AuthenticodeSignature -LiteralPath $core
        if ($signature.Status -ne "Valid" -or $signature.SignerCertificate.Subject -notmatch 'O=Microsoft Corporation,') {
            throw "Expected a signed Microsoft D3D12Core.dll"
        }
        $directory = "blender-620"
    }
    $root = Join-Path $metadata.target_directory $directory
    $stage = Join-Path $root "tileink"
    $bin = Join-Path $stage "bin"
    New-Item -ItemType Directory -Force -Path $bin | Out-Null
    $sources = @("blender_manifest.toml", "__init__.py", "scene.py", "poses.py", "worker.py")
    foreach ($file in $sources) {
        Copy-Item -LiteralPath (Join-Path "scripts/blender/tileink" $file) -Destination $stage
    }
    foreach ($backend in "dx12", "vulkan") {
        if ($backend -eq "dx12" -and $AgilitySdk) {
            # Both D3D12 and NGX need to see the same core from process start.
            $runtime = Join-Path $bin "Tileink.D3D12.620"
            New-Item -ItemType Directory -Force -Path $runtime | Out-Null
            Copy-Item -LiteralPath $core -Destination $runtime
            cargo rustc --locked --release --no-default-features --features dx12 --example reference_trace -- `
                '-Clink-arg=/EXPORT:D3D12SDKVersion,DATA' '-Clink-arg=/EXPORT:D3D12SDKPath,DATA'
        } else {
            cargo build --locked --release --no-default-features --features $backend --example reference_trace
        }
        if ($LASTEXITCODE -ne 0) { throw "Failed to build $backend" }
        $exe = Join-Path $metadata.target_directory "release/examples/reference_trace.exe"
        Copy-Item -LiteralPath $exe -Destination (Join-Path $bin "$backend.exe")
    }
    # Refuse to distribute stray files left by previous tests in the staging tree.
    $allowed = @($sources | ForEach-Object { Join-Path $stage $_ }) +
               @("dx12.exe", "vulkan.exe" | ForEach-Object { Join-Path $bin $_ })
    if ($AgilitySdk) { $allowed += (Join-Path $runtime "D3D12Core.dll") }
    foreach ($file in Get-ChildItem -LiteralPath $stage -Force -Recurse -File) {
        if ($file.FullName -notin $allowed) { throw "Unexpected staged file $file" }
    }
    $archive = Join-Path $root "tileink-windows-x64.zip"
    & $Blender --command extension build --source-dir $stage --output-filepath $archive
    if ($LASTEXITCODE -ne 0) { throw "Extension build failed" }
    & $Blender --command extension validate $archive
    if ($LASTEXITCODE -ne 0) { throw "Extension validation failed" }
    Write-Output $archive
} finally {
    Pop-Location
}
