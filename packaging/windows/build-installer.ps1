# Builds the EZVIZ Live installer for 64-bit Windows with libmpv bundled.
# Needs Rust with the MSVC build tools, 7-Zip and Inno Setup 6.3 or newer.
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue' # the progress bar slows downloads down a lot
Set-Location "$PSScriptRoot\..\.."

function Find-Tool($name, $directories) {
    $found = Get-Command $name -ErrorAction SilentlyContinue | Select-Object -First 1
    if ($found) { return $found.Source }
    foreach ($directory in $directories) {
        if (Test-Path "$directory\$name") { return "$directory\$name" }
    }
    throw "Missing: $name"
}

function Assert-Success($what) {
    if ($LASTEXITCODE -ne 0) { throw "$what failed with exit code $LASTEXITCODE" }
}

function Get-VerifiedFile($url, $sha256, $path) {
    Invoke-WebRequest $url -OutFile $path -UseBasicParsing
    $actual = (Get-FileHash $path -Algorithm SHA256).Hash
    if ($actual -ne $sha256) { throw "SHA-256 mismatch for ${url}: $actual" }
}

$cargo = Find-Tool 'cargo.exe' @("$env:USERPROFILE\.cargo\bin")
$sevenZip = Find-Tool '7z.exe' @("$env:ProgramFiles\7-Zip")
$iscc = Find-Tool 'ISCC.exe' @(
    "${env:ProgramFiles(x86)}\Inno Setup 6", "$env:ProgramFiles\Inno Setup 6",
    "$env:LOCALAPPDATA\Programs\Inno Setup 6")

$version = (Select-String -Path Cargo.toml -Pattern '^version = "(.*)"').Matches[0].Groups[1].Value
$target = 'x86_64-pc-windows-msvc'
$out = "$PWD\target\windows"
$stage = "$out\stage"
$downloads = "$out\downloads"

# Static C runtime: a clean Windows has no VC++ runtime.
$env:CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUSTFLAGS = '-C target-feature=+crt-static'
& $cargo build --release --locked --target $target
Assert-Success 'cargo build'

if (Test-Path $out) { Remove-Item $out -Recurse -Force }
New-Item -ItemType Directory "$stage\licenses", $downloads | Out-Null
Copy-Item "target\$target\release\ezviz-live.exe" $stage
Copy-Item assets\fonts\OFL.txt "$stage\licenses\Roboto-OFL.txt"

# The newest LGPL build of libmpv. It cannot be pinned: the project deletes
# releases after 30 days. The hash GitHub reports only guards the download.
$headers = @{}
if ($env:GH_TOKEN) { $headers.Authorization = "Bearer $env:GH_TOKEN" }
$release = Invoke-RestMethod https://api.github.com/repos/zhongfly/mpv-winbuild/releases/latest -Headers $headers
$asset = $release.assets | Where-Object name -Match '^mpv-dev-lgpl-x86_64-\d+-.*\.7z$' | Select-Object -First 1
if (-not $asset) { throw "Release $($release.tag_name) has no LGPL libmpv build" }
Write-Host "Bundling $($asset.name)"
Get-VerifiedFile $asset.browser_download_url ($asset.digest -replace '^sha256:') "$downloads\libmpv.7z"
& $sevenZip e -y "-o$stage" "$downloads\libmpv.7z" libmpv-2.dll | Out-Null
Assert-Success '7z'

# libmpv links to the Vulkan loader, which only GPU drivers install. Without it
# libmpv does not load at all, for example in a virtual machine.
$vulkan = '1.4.370.0'
Get-VerifiedFile "https://sdk.lunarg.com/sdk/download/$vulkan/windows/vulkan-runtime-components.zip" `
    'c6da9e9a9cd77302e93fa4d1c5e1bbe7587abad80108d5dbebebe0d9ee9dd82f' "$downloads\vulkan.zip"
Expand-Archive "$downloads\vulkan.zip" "$downloads\vulkan"
$components = "$downloads\vulkan\VulkanRT-X64-$vulkan-Components"
Copy-Item "$components\x64\vulkan-1.dll" $stage
Copy-Item "$components\VulkanRT-License.txt" "$stage\licenses"

# License texts of libmpv and the FFmpeg inside it.
$raw = 'https://raw.githubusercontent.com'
Invoke-WebRequest "$raw/mpv-player/mpv/master/LICENSE.LGPL" -OutFile "$stage\licenses\mpv-LGPLv2.1.txt" -UseBasicParsing
Invoke-WebRequest "$raw/FFmpeg/FFmpeg/master/COPYING.LGPLv3" -OutFile "$stage\licenses\FFmpeg-LGPLv3.txt" -UseBasicParsing
Invoke-WebRequest "$raw/FFmpeg/FFmpeg/master/COPYING.GPLv3" -OutFile "$stage\licenses\FFmpeg-GPLv3.txt" -UseBasicParsing
@"
libmpv-2.dll is $($asset.name), unmodified, from
$($release.html_url)
It contains mpv (LGPL 2.1 or later) and FFmpeg (LGPL 3, which extends the
GPL 3 text). Sources and build scripts: https://github.com/zhongfly/mpv-winbuild
You may replace libmpv-2.dll with your own build.
"@ | Set-Content "$stage\licenses\libmpv.txt" -Encoding ASCII

& $iscc /Qp "/DAppVersion=$version" "/DStageDir=$stage" "/O$out" packaging\windows\ezviz-live.iss
Assert-Success 'ISCC'

Write-Host "Built $out\EZVIZ-Live-$version-x64-setup.exe"
