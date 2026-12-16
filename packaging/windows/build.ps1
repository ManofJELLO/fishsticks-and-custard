# Build fscd and fsc for release, as CI and the release do.
#
# whisper.cpp's shader tool now and then loses a few shaders without saying
# so, and the program then doesn't link ("unresolved external symbol ...
# set_rows_f16_i32_rte_data"; the Linux builds have the same trouble). Only
# for that: build whisper.cpp again from clean, one shader at a time.
$PSNativeCommandUseErrorActionPreference = $false
$log = Join-Path ([IO.Path]::GetTempPath()) "fsc-build.log"
cargo build --release --workspace --locked 2>&1 | ForEach-Object { "$_" } | Tee-Object -FilePath $log
if ($LASTEXITCODE -eq 0) { exit 0 }
if (-not (Select-String -Path $log -Pattern 'LNK2019.*_(data|len)"' -Quiet)) {
    Write-Output "::error::build failed (not the missing-shader flake, so no retry)"
    exit 1
}
Write-Output "::warning::whisper.cpp shaders went missing; building it again from clean"
cargo clean --release -p whisper-rs-sys
$env:CMAKE_BUILD_PARALLEL_LEVEL = "1"
cargo build --release --workspace --locked
exit $LASTEXITCODE
