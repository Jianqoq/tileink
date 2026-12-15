# Install the MIT-licensed AMD FidelityFX SDK 1.1.4 runtimes beside the
# application. Never use a directory in PATH as an implicit plugin source.
[CmdletBinding()]
param([Parameter(Mandatory)][string]$InstallDir)
$ErrorActionPreference = 'Stop'
$base = 'https://raw.githubusercontent.com/GPUOpen-LibrariesAndSDKs/FidelityFX-SDK/c6efa6bf7f2027b3ec94f28578bb5965eabb9e55'
$files = [ordered]@{
    'LICENSE.txt' = '3712e34adea415aa00dab08625ce7224b27f1706'
    'PrebuiltSignedDLL/amd_fidelityfx_dx12.dll' = '9bd0fbbf687888cceafd8ffb4ec3c91d66939a26'
}
New-Item -ItemType Directory -Force -Path $InstallDir | Out-Null
foreach ($source in $files.Keys) {
    $name = if ($source -eq 'LICENSE.txt') {'LICENSE-FidelityFX.txt'} else {Split-Path $source -Leaf}
    $path = Join-Path $InstallDir $name
    if ((Test-Path -LiteralPath $path) -and (git hash-object --no-filters $path) -eq $files[$source]) {continue}
    $tmp = Join-Path $InstallDir ("download-" + [guid]::NewGuid() + [IO.Path]::GetExtension($name))
    try {
        Invoke-WebRequest -Uri "$base/$source" -OutFile $tmp
        if ((git hash-object --no-filters $tmp) -ne $files[$source]) {throw "Invalid SDK file $source"}
        if ($name.EndsWith('.dll')) {
            $sig = Get-AuthenticodeSignature -LiteralPath $tmp
            if ($sig.Status -ne 'Valid' -or $sig.SignerCertificate.Subject -notmatch 'Advanced Micro Devices') {
                throw "Invalid signature on $name"
            }
        }
        Move-Item -LiteralPath $tmp -Destination $path -Force
    } finally {
        if (Test-Path -LiteralPath $tmp) {Remove-Item -LiteralPath $tmp}
    }
}

# The v1.1.4 GLSL image declaration for the upscaler's luminance
# history is rgba8, but its two actual textures are RGBA16F. Recompile
# that source with the matching storage format (Vulkan typed stores).
$root=(Resolve-Path "$PSScriptRoot/../..").Path
$sdk=Join-Path $root 'target/ffx-sdk'
if (!(Test-Path -LiteralPath $sdk)) {
    git clone --depth 1 --branch v1.1.4 --filter=blob:none --sparse https://github.com/GPUOpen-LibrariesAndSDKs/FidelityFX-SDK.git $sdk
    if ($LASTEXITCODE) {throw 'SDK checkout failed'}
    git -C $sdk sparse-checkout set sdk/include sdk/src sdk/tools/binary_store ffx-api
    if ($LASTEXITCODE) {throw 'SDK sources missing'}
}
if ((git -C $sdk rev-parse HEAD) -ne 'c6efa6bf7f2027b3ec94f28578bb5965eabb9e55') {throw 'Unexpected SDK revision'}
$header=Join-Path $sdk 'sdk/include/FidelityFX/gpu/fsr3upscaler/ffx_fsr3upscaler_callbacks_glsl.h'
$src=[IO.File]::ReadAllText($header).Replace('FSR3UPSCALER_BIND_UAV_LUMA_HISTORY, rgba8)', 'FSR3UPSCALER_BIND_UAV_LUMA_HISTORY, rgba16f)')
if (!$src.Contains('FSR3UPSCALER_BIND_UAV_LUMA_HISTORY, rgba16f)')) {throw 'Unknown FSR format'}
[IO.File]::WriteAllText($header,$src)
$vswhere=Join-Path ${env:ProgramFiles(x86)} 'Microsoft Visual Studio/Installer/vswhere.exe'
$vs=& $vswhere -latest -products '*' -property installationPath
$cmake=Join-Path $vs 'Common7/IDE/CommonExtensions/Microsoft/CMake/CMake/bin/cmake.exe'
$build=Join-Path $root 'target/ffx-build'
$opts=@()
if (!$env:VULKAN_SDK) {
    # Use the headers already supplied with the NRD build. Recreate the
    # loader import library from the installed system Vulkan loader.
    $headers=Join-Path $root 'target/nrd/_deps/vulkan_headers-src/include'
    if (!(Test-Path "$headers/vulkan/vulkan.h")) {throw 'Install Vulkan SDK 1.3.250 or newer.'}
    $vc=(Get-ChildItem "$vs/VC/Tools/MSVC" -Directory | Sort-Object Name -Descending | Select-Object -First 1).FullName
    New-Item -ItemType Directory -Force -Path $build|Out-Null
    $symbols=& "$vc/bin/Hostx64/x64/dumpbin.exe" /exports "$env:SystemRoot/System32/vulkan-1.dll"
    $names=foreach($line in $symbols){if($line -match '^\s*\d+\s+\w+\s+\w+\s+(vk\w+)'){$Matches[1]}}
    if (!$names){throw 'Vulkan loader exports unavailable'}
    @('LIBRARY vulkan-1.dll','EXPORTS')+$names | Set-Content -Encoding ASCII "$build/vulkan.def"
    & "$vc/bin/Hostx64/x64/lib.exe" /nologo /machine:x64 "/def:$build/vulkan.def" "/out:$build/vulkan-1.lib"
    if($LASTEXITCODE){throw 'Vulkan import library generation failed'}
    $opts=@("-DVulkan_INCLUDE_DIR=$headers","-DVulkan_LIBRARY=$build/vulkan-1.lib")
}
& $cmake -S "$sdk/ffx-api" -B $build -G 'Visual Studio 17 2022' -A x64 -DFFX_API_BACKEND=VK_X64 @opts
if($LASTEXITCODE){throw 'FSR configure failed'}
& $cmake --build $build --config Release --target amd_fidelityfx_vk --parallel 1
if($LASTEXITCODE){throw 'FSR build failed'}
Copy-Item "$sdk/ffx-api/bin/amd_fidelityfx_vk.dll" (Join-Path $InstallDir 'tileink_fsr_vk.dll') -Force
