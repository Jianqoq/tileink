# Build only the adapter. Third-party SDKs and binaries remain outside the source tree.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$NrcSdk,
    [Parameter(Mandatory)][string]$SharcSdk,
    [string]$VulkanHeaders = "$env:VULKAN_SDK\Include",
    [string]$VulkanLoader = "$env:VULKAN_SDK\Lib\vulkan-1.lib",
    [string]$Dxc = "$env:VULKAN_SDK\Bin\dxc.exe",
    [string]$Cmake = 'cmake.exe'
)
$ErrorActionPreference = 'Stop'
$root = (Resolve-Path (Join-Path $PSScriptRoot '../..')).Path
$build = Join-Path $root 'target/radiance-cache'
$flags = @(
    "-DNRC_SDK=$((Resolve-Path -LiteralPath $NrcSdk).Path)"
    "-DSHARC_SDK=$((Resolve-Path -LiteralPath $SharcSdk).Path)"
    "-DVULKAN_HEADERS=$((Resolve-Path -LiteralPath $VulkanHeaders).Path)"
    "-DVULKAN_LOADER=$((Resolve-Path -LiteralPath $VulkanLoader).Path)"
    "-DDXC=$((Resolve-Path -LiteralPath $Dxc).Path)"
)
& $Cmake -S (Join-Path $root 'build/radiance') -B $build -G 'Visual Studio 17 2022' -A x64 @flags
if ($LASTEXITCODE) { throw 'Radiance cache configuration failed.' }
& $Cmake --build $build --config Release --parallel 2
if ($LASTEXITCODE) { throw 'Radiance cache build failed.' }
$release = Join-Path $build 'Release'
$env:TILEINK_CACHE = Join-Path $release 'tileink_cache.dll'
$env:Path = "$release;$env:Path"
Write-Output "Radiance cache bridge ready at $release"
