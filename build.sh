#!/bin/bash
# Build ApkToolKit for Linux (CLI only)

set -e

echo "=== Building ApkToolKit (CLI only) ==="
cargo build --release

echo ""
echo "=== Build complete ==="
echo "Binary: target/release/ApkToolKit"
