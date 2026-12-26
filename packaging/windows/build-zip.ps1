# Build the Windows app folder and zip it: fscd.exe and fsc.exe with Qt, the
# C++ runtime, the Vulkan loader and espeak-ng's phoneme data beside them, so
# it runs unzipped anywhere. Then start it once, show the popup and check it
# drew, so a broken bundle fails here and not on someone's PC.
#
#   packaging/windows/build-zip.ps1 <version> <out dir>
#
# Needs a release build (cargo build --release), Qt's windeployqt on PATH,
# an MSVC developer shell (dumpbin, VCToolsRedistDir) and the Vulkan SDK.
param(
    [Parameter(Mandatory)] [string] $Version,
    [Parameter(Mandatory)] [string] $Out
)
$ErrorActionPreference = "Stop"

$root = (Resolve-Path "$PSScriptRoot\..\..").Path
$target = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { "$root\target" }
$release = "$target\release"
$app = "$Out\CustardFish"

if (Test-Path $app) { Remove-Item -Recurse -Force $app }
New-Item -ItemType Directory -Force $app | Out-Null
Copy-Item "$release\fscd.exe", "$release\fsc.exe" $app
# The licence, and the parts' licences (espeak-ng's GPL asks for them).
Copy-Item "$root\LICENSE", "$root\THIRD-PARTY.md" $app

# whisper's CPU code for several kinds of processor, beside fscd, which picks
# one (crates/fsc-audio/src/cpu.rs). From whisper.cpp as the crate has it.
$meta = cargo metadata --locked --format-version 1 --manifest-path "$root\Cargo.toml" | ConvertFrom-Json
if ($LASTEXITCODE -ne 0) { throw "cargo metadata failed" }
$crate = $meta.packages | Where-Object { $_.name -eq "whisper-rs-sys" } | Select-Object -First 1
if (-not $crate) { throw "no whisper-rs-sys in cargo metadata" }
$whisper = (Join-Path (Split-Path $crate.manifest_path) "whisper.cpp") -replace '\\', '/'
$cpu = "$target\cpu-code"
cmake -G Ninja -S "$root\packaging\cpu-code" -B $cpu "-DWHISPER=$whisper" -DCMAKE_BUILD_TYPE=Release
if ($LASTEXITCODE -ne 0) { throw "cmake (CPU code) failed" }
cmake --build $cpu
if ($LASTEXITCODE -ne 0) { throw "building the CPU code failed" }
Copy-Item "$cpu\out\*.dll" $app
foreach ($lib in "base", "cpu-sse42", "cpu-sandybridge", "cpu-haswell", "cpu-alderlake") {
    if (-not (Test-Path "$app\ggml-$lib.dll")) { throw "no ggml-$lib.dll in the CPU code" }
}

# espeak-ng's phoneme data, from its own Windows installer: the same 1.52 as
# the espeak-ng built into fscd (espeak-rs-sys). fscd looks for it beside
# itself (fsc_audio::prepare_env).
$espeakUrl = "https://github.com/espeak-ng/espeak-ng/releases/download/1.52.0/espeak-ng.msi"
$espeakSha = "7f673c709ea5dd579d3b5ebb98688cc575328a6ab7438d2bc405b88cedaeafb9"
$msi = "$Out\espeak-ng.msi"
Invoke-WebRequest -Uri $espeakUrl -OutFile $msi
$got = (Get-FileHash -Algorithm SHA256 $msi).Hash.ToLower()
if ($got -ne $espeakSha) { throw "espeak-ng.msi: sha256 $got, expected $espeakSha" }
$unpacked = "$Out\espeak-ng"
if (Test-Path $unpacked) { Remove-Item -Recurse -Force $unpacked }
# An administrative install only unpacks the files, with their folders.
$p = Start-Process msiexec.exe -ArgumentList "/a", "`"$msi`"", "/qn", "TARGETDIR=`"$unpacked`"" -Wait -PassThru
if ($p.ExitCode -ne 0) { throw "msiexec /a espeak-ng.msi failed: $($p.ExitCode)" }
$phontab = Get-ChildItem $unpacked -Recurse -Filter phontab | Select-Object -First 1
if (-not $phontab) { throw "no espeak-ng-data in espeak-ng.msi" }
Copy-Item -Recurse $phontab.Directory.FullName "$app\espeak-ng-data"

# Qt's libraries, plugins and the QML modules the popup imports.
# --no-compiler-runtime: not Microsoft's runtime installer; its DLLs go in below.
windeployqt --release --qmldir "$root\crates\fsc-app\qml" --no-translations --no-system-d3d-compiler --no-compiler-runtime "$app\fscd.exe"
if ($LASTEXITCODE -ne 0) { throw "windeployqt failed" }

# The C++ runtime, beside the programs (no installer needed).
$crt = Get-ChildItem "$env:VCToolsRedistDir\x64" -Directory -Filter "Microsoft.VC*.CRT" | Select-Object -First 1
if (-not $crt) { throw "no C++ runtime under VCToolsRedistDir ($env:VCToolsRedistDir)" }
Copy-Item "$($crt.FullName)\*.dll" $app

# The Vulkan loader. whisper.cpp links it, so without it fscd won't start
# at all; GPU drivers install one, but with this a PC whose driver has no
# Vulkan still runs fscd, with whisper on the CPU.
$vulkan = Get-ChildItem C:\VulkanSDK -Recurse -Filter vulkan-1.dll | Where-Object { $_.FullName -match '\\(Bin|x64)\\' } | Select-Object -First 1
if (-not $vulkan) { throw "no vulkan-1.dll in the Vulkan SDK" }
Copy-Item $vulkan.FullName $app

# Every DLL anything here loads at start must be here or part of Windows.
$missing = @()
foreach ($file in Get-ChildItem $app -Recurse -Include *.exe, *.dll) {
    $deps = dumpbin /nologo /dependents $file.FullName | Where-Object { $_ -match '^\s+\S+\.dll\s*$' } | ForEach-Object { $_.Trim() }
    foreach ($dll in $deps) {
        $here = Test-Path (Join-Path $file.DirectoryName $dll)
        $top = Test-Path (Join-Path $app $dll)
        $windows = Test-Path (Join-Path "$env:SystemRoot\System32" $dll)
        $apiSet = $dll -match '^(api|ext)-ms-'
        if (-not ($here -or $top -or $windows -or $apiSet)) { $missing += "$($file.Name) -> $dll" }
    }
}
if ($missing) { throw "DLLs not in the app or Windows:`n$($missing -join "`n")" }

# Run it: start fscd, show the popup, wait for FSC_SHOT's picture of it.
$shot = "$Out\popup.png"
Remove-Item -ErrorAction SilentlyContinue $shot
$env:FSC_SHOT = $shot
$fscd = Start-Process "$app\fscd.exe" -PassThru
$fsc = "$app\fsc.exe"
try {
    $up = $false
    foreach ($i in 1..60) {
        if ($fscd.HasExited) { throw "fscd exited at start: $('0x{0:X8}' -f $fscd.ExitCode)" }
        & $fsc status *> $null
        if ($LASTEXITCODE -eq 0) { $up = $true; break }
        Start-Sleep -Milliseconds 500
    }
    if (-not $up) { throw "fscd never answered fsc status" }
    & $fsc show
    foreach ($i in 1..40) {
        if (Test-Path $shot) { break }
        Start-Sleep -Milliseconds 500
    }
    if (-not (Test-Path $shot)) { throw "the popup was never drawn (no $shot)" }
    Write-Output "popup drawn: $((Get-Item $shot).Length) bytes"
} finally {
    & $fsc quit *> $null
    # fscd 0.16.7/0.16.8 said they quit and stayed running, so updates
    # never installed: a stuck fscd fails the build now.
    $stuck = -not $fscd.WaitForExit(20000)
    if ($stuck) { Stop-Process -Force $fscd }
    Remove-Item Env:\FSC_SHOT
    $log = "$env:LOCALAPPDATA\fsc\state\fscd.log"
    if (Test-Path $log) {
        Write-Output "--- $log"
        Get-Content $log
    } else {
        Write-Output "no log at $log"
    }
}
if (-not (Test-Path "$env:LOCALAPPDATA\fsc\state\fscd.log")) { throw "fscd wrote no log" }
if ($stuck) { throw "fscd was still running 20 s after fsc quit" }
if (Select-String -Quiet -SimpleMatch "ending it now" "$env:LOCALAPPDATA\fsc\state\fscd.log") {
    throw "fscd only stopped because its quit watchdog ended it"
}

# The runner has no GPU, so whisper is on the CPU: with its code for this
# processor (they all have AVX2), or it's about five times slower.
if (-not (Select-String -Quiet "its CPU code uses .*AVX2" "$env:LOCALAPPDATA\fsc\state\fscd.log")) {
    throw "whisper isn't using the CPU code for this processor"
}

# Restart: another fscd takes this one's place, and says it's there.
$first = Start-Process "$app\fscd.exe" -PassThru
$next = $null
try {
    foreach ($i in 1..60) {
        & $fsc status *> $null
        if ($LASTEXITCODE -eq 0) { break }
        Start-Sleep -Milliseconds 500
    }
    & $fsc restart
    if ($LASTEXITCODE -ne 0) { throw "fsc restart failed" }
    if (-not $first.WaitForExit(20000)) { throw "fscd was still running 20 s after fsc restart" }
    foreach ($i in 1..60) {
        & $fsc status *> $null
        if ($LASTEXITCODE -eq 0) { break }
        Start-Sleep -Milliseconds 500
    }
    if ($LASTEXITCODE -ne 0) { throw "fscd didn't come back after fsc restart" }
    $next = Get-Process fscd | Where-Object { $_.Id -ne $first.Id }
    if (@($next).Count -ne 1) { throw "$(@($next).Count) fscd running after fsc restart, not one" }
    Write-Output "restarted: $($first.Id) -> $($next.Id)"
} finally {
    & $fsc quit *> $null
    foreach ($p in @($first) + @($next)) {
        if ($p -and -not $p.WaitForExit(20000)) { Stop-Process -Force $p }
    }
    Get-Content "$env:LOCALAPPDATA\fsc\state\fscd.log"
}

$zip = "$Out\CustardFish-$Version-windows-x64.zip"
Remove-Item -ErrorAction SilentlyContinue $zip
Compress-Archive -Path $app -DestinationPath $zip
$hash = (Get-FileHash -Algorithm SHA256 $zip).Hash.ToLower()
"$hash  $(Split-Path -Leaf $zip)" | Tee-Object -FilePath "$zip.sha256"

# The same by the name it had up to 0.31, zip and folder: that's what those
# versions look for when they update themselves.
$oldApp = "$Out\old-name\FishsticksAndCustard"
if (Test-Path $oldApp) { Remove-Item -Recurse -Force $oldApp }
New-Item -ItemType Directory -Force (Split-Path $oldApp) | Out-Null
Copy-Item -Recurse $app $oldApp
$oldZip = "$Out\FishsticksAndCustard-$Version-windows-x64.zip"
Remove-Item -ErrorAction SilentlyContinue $oldZip
Compress-Archive -Path $oldApp -DestinationPath $oldZip
Remove-Item -Recurse -Force (Split-Path $oldApp)
$hash = (Get-FileHash -Algorithm SHA256 $oldZip).Hash.ToLower()
"$hash  $(Split-Path -Leaf $oldZip)" | Tee-Object -FilePath "$oldZip.sha256"
