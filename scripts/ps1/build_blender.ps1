# Build a local Windows extension. Proprietary SDK libraries stay on the host.
param([string]$Blender = "blender.exe")
$ErrorActionPreference = "Stop"
Push-Location (Join-Path $PSScriptRoot "../..")
try {
    $metadata = cargo metadata --format-version 1 --no-deps | ConvertFrom-Json
    if ($LASTEXITCODE -ne 0) { throw "Cargo metadata failed" }
    $root = Join-Path $metadata.target_directory "blender"
    $stage = Join-Path $root "tileink"
    $bin = Join-Path $stage "bin"
    New-Item -ItemType Directory -Force -Path $bin | Out-Null
    $sources = @("blender_manifest.toml", "__init__.py", "scene.py", "worker.py")
    foreach ($file in $sources) {
        Copy-Item -LiteralPath (Join-Path "scripts/blender/tileink" $file) -Destination $stage
    }
    foreach ($backend in "dx12", "vulkan") {
        cargo build --locked --release --no-default-features --features $backend --example reference_trace
        if ($LASTEXITCODE -ne 0) { throw "Failed to build $backend" }
        $exe = Join-Path $metadata.target_directory "release/examples/reference_trace.exe"
        Copy-Item -LiteralPath $exe -Destination (Join-Path $bin "$backend.exe")
    }
    # Refuse to distribute stray files left by previous tests in the staging tree.
    $allowed = @($sources | ForEach-Object { Join-Path $stage $_ }) +
               @("dx12.exe", "vulkan.exe" | ForEach-Object { Join-Path $bin $_ })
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
