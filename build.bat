@echo off
:: Build ApkToolKit for Windows (CLI only)

echo === Building ApkToolKit (CLI only) ===
cargo build --release

echo.
echo === Build complete ===
echo Binary: target\release\ApkToolKit.exe
