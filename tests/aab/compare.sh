#!/bin/bash
# Compare ApkToolKit's AAB conversion with aapt2's own (`aapt2 convert`) for one module of a bundle.
#   tests/aab/compare.sh BUNDLE.aab MODULE [path/to/ApkToolKit]
# Needs aapt2 and python3. Prints, for the module: resource-table dump differences, XML files that differ, other files that differ.
# A faithful conversion shows 0 for all three.
set -euo pipefail
AAB=$1; MOD=$2; ATK=${3:-target/release/ApkToolKit}; HERE=$(cd "$(dirname "$0")" && pwd)
T=$(mktemp -d); trap 'rm -rf "$T"' EXIT
python3 - "$AAB" "$MOD" "$T/proto.apk" <<'PY'
import zipfile,sys
aab,mod,out=sys.argv[1:4]
z=zipfile.ZipFile(aab); o=zipfile.ZipFile(out,'w',zipfile.ZIP_STORED)
for n in z.namelist():
    if not n.startswith(mod+'/') or n.endswith('/'): continue
    r=n[len(mod)+1:]
    if r=='manifest/AndroidManifest.xml': t='AndroidManifest.xml'
    elif r.startswith('dex/'): t=r[4:]
    elif r.startswith('root/'): t=r[5:]
    elif r=='resources.pb' or r.startswith(('res/','assets/','lib/')): t=r
    else: continue
    o.writestr(t,z.read(n))
o.close()
PY
aapt2 convert --output-format binary -o "$T/ref.apk" "$T/proto.apk"
"$ATK" aab-to-apk "$AAB" "$T/mine.apk" --module "$MOD" >/dev/null
aapt2 dump resources "$T/mine.apk" >"$T/mine.txt" 2>&1; aapt2 dump resources "$T/ref.apk" >"$T/ref.txt" 2>&1
echo "resource table: $(wc -l <"$T/ref.txt") lines, $(diff "$T/mine.txt" "$T/ref.txt" | grep -c '^[<>]' || true) differing"
python3 "$HERE/xmlcmp.py" "$T/mine.apk" "$T/ref.apk" | head -1
python3 "$HERE/filecmp.py" "$T/mine.apk" "$T/ref.apk"
