#!/bin/bash
# Build ApkToolKit for Linux (CLI only)

set -e

scripts/fetch-deps.sh

echo "=== Building ApkToolKit (CLI only) ==="
cargo build --release

echo ""
echo "=== Build complete ==="
echo "Binary: target/release/ApkToolKit"
