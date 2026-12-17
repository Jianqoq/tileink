# Local, opt-in Windows SDK build. No SDK code or runtime is bundled with Tileink.
# Read the licenses linked in docs/native/reference-transport.md before opting in.
[CmdletBinding()]
param(
    [switch]$AcceptNrdLicense,
    [switch]$AcceptDlssLicense,
    [string]$InstallDir
)
$ErrorActionPreference = 'Stop'
if (!$AcceptNrdLicense) { throw 'Review the NVIDIA RTX SDK license before using -AcceptNrdLicense.' }
$root = (Resolve-Path (Join-Path $PSScriptRoot '../..')).Path
$target = Join-Path $root 'target'
$nrd = Join-Path $target 'nrd-sdk'
$dlss = Join-Path $target 'dlss-sdk'
$build = Join-Path $target 'nrd'
$cmake = (Get-Command cmake.exe -ErrorAction SilentlyContinue).Source
if (!$cmake) {
    $vswhere = Join-Path ${env:ProgramFiles(x86)} 'Microsoft Visual Studio\Installer\vswhere.exe'
    $cmake = & $vswhere -latest -products '*' -find 'Common7\IDE\CommonExtensions\Microsoft\CMake\CMake\bin\cmake.exe' | Select-Object -First 1
}
if (!$cmake) { throw 'Install CMake and the Visual Studio 2022 C++ build tools.' }
if (!(Test-Path $nrd)) {
    git clone --branch v4.18.0 --depth 1 https://github.com/NVIDIA-RTX/NRD.git $nrd
    if ($LASTEXITCODE) { throw 'NRD download failed.' }
}
if ((git -C $nrd rev-parse HEAD) -ne '8f12a22fc90e6a3c7f5da4c9c3103633c842963a') { throw 'Unexpected NRD version.' }
$files = @('tileink_nrd.dll')
$targets = @('tileink_nrd')
$dlssPath = ''
if ($AcceptDlssLicense) {
    $rev = '9981c6350dc58c0ce21f024fd65e31e851c31689'
    $tree = (Invoke-RestMethod "https://api.github.com/repos/NVIDIA/DLSS/git/trees/$($rev)?recursive=1").tree
    $sdk = $tree | Where-Object { $_.path -match '^(include/[a-zA-Z0-9_]+\.h|LICENSE.txt|lib/Windows_x86_64/(rel/nvngx_dlssd?\.dll|khr/x64/nvsdk_ngx_khr_d.lib))$' }
    if (!$sdk) { throw 'Missing DLSS SDK file list.' }
    foreach ($entry in $sdk) {
        $path = Join-Path $dlss $entry.path
        New-Item -ItemType Directory -Force -Path (Split-Path $path) | Out-Null
        if (!(Test-Path $path) -or (git hash-object --no-filters $path) -ne $entry.sha) {
            Invoke-WebRequest -Uri "https://raw.githubusercontent.com/NVIDIA/DLSS/$rev/$($entry.path)" -OutFile $path
            if ((git hash-object --no-filters $path) -ne $entry.sha) { throw "Invalid SDK file $path" }
        }
    }
    foreach ($dll in 'nvngx_dlssd.dll','nvngx_dlss.dll') {
        $signature = Get-AuthenticodeSignature (Join-Path $dlss "lib/Windows_x86_64/rel/$dll")
        if ($signature.Status -ne 'Valid' -or $signature.SignerCertificate.Subject -notmatch 'NVIDIA Corporation') {
            throw "DLSS runtime signature failed for $dll"
        }
    }
    $dlssPath = $dlss
    $targets += 'tileink_rr'
    $files += @('tileink_rr.dll','nvngx_dlssd.dll','nvngx_dlss.dll')
}
& $cmake -S (Join-Path $root 'build/nrd') -B $build -G 'Visual Studio 17 2022' -A x64 "-DNRD_SDK=$nrd" "-DDLSS_SDK=$dlssPath"
if ($LASTEXITCODE) { throw 'CMake configuration failed.' }
& $cmake --build $build --config Release --target $targets --parallel 2
if ($LASTEXITCODE) { throw 'Reconstruction build failed.' }
$release = Join-Path $build 'Release'
if ($InstallDir) {
    New-Item -ItemType Directory -Path $InstallDir -Force | Out-Null
    foreach ($file in $files) { Copy-Item -LiteralPath (Join-Path $release $file) -Destination $InstallDir -Force }
}
$env:TILEINK_NRD = Join-Path $release 'tileink_nrd.dll'
if ($AcceptDlssLicense) { $env:TILEINK_DLSS_RR = Join-Path $release 'tileink_rr.dll' }
Write-Output "Reconstruction libraries ready at $release"
