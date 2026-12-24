#!/usr/bin/env bash
# Fetch the one dependency that is not on crates.io, apkscope-core, at a pinned revision, and apply the patch ApkToolKit needs.
#
# ApkToolKit uses three things the published apkscope-core does not have (see third_party/apkscope-core.patch):
#   * Apk::put_entry       write an archive entry byte for byte (signature files, DEX, native libraries)
#   * Classes::set_text_in put a smali class into one specific DEX file
#   * classes*.dex are always written stored (uncompressed), which Android needs to map them
# The script is idempotent: run it again and it checks the pin and the patch and changes nothing.
set -euo pipefail
cd "$(dirname "$0")/.."

REPO=https://github.com/suffixing/apkscope.git
PIN=1fdf0cba64afa80f5b279d0011c14fe4fd7343ed      # apkscope 0.13.0, 2026-11-25
DIR=third_party/apkscope
PATCH=third_party/apkscope-core.patch

if [[ ! -d $DIR/.git ]]; then
	echo "Cloning apkscope into $DIR ..."
	git clone --quiet "$REPO" "$DIR"
fi
cd "$DIR"
if [[ "$(git rev-parse HEAD)" != "$PIN" ]]; then
	if [[ -n "$(git status --porcelain)" ]]; then
		echo "error: $DIR has local changes and is not at the pinned revision; remove $DIR and run this again" >&2
		exit 1
	fi
	git fetch --quiet origin "$PIN" 2>/dev/null || git fetch --quiet origin
	git checkout --quiet "$PIN"
fi
cd - > /dev/null

if git -C "$DIR" apply --reverse --check "../../$PATCH" 2>/dev/null; then
	echo "apkscope-core: pinned revision ${PIN:0:7}, patch already applied"
elif git -C "$DIR" apply --check "../../$PATCH" 2>/dev/null; then
	git -C "$DIR" apply "../../$PATCH"
	echo "apkscope-core: pinned revision ${PIN:0:7}, patch applied"
else
	echo "error: $PATCH does not apply to $DIR (is it modified?)" >&2
	exit 1
fi
