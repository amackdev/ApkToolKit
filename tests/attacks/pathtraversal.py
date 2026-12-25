#!/usr/bin/env python3
"""Path-traversal attacks on every command that writes files named by the archive or the DEX.

    tests/attacks/pathtraversal.py BINARY [BASE_APK]

Each attack builds a hostile input (an entry such as `META-INF/../../pwned`, a smali zip, a class named `../../pwned`) and runs the
command with an output directory inside a sandbox. The attack succeeds if any file appears OUTSIDE that output directory.
Prints one line per attack, `SAFE` or `VULNERABLE`, and exits 1 if any attack succeeded.
"""
import os
import shutil
import subprocess
import sys
import tempfile
import zipfile

BASE_APK_DEFAULT = os.path.expanduser(
    "~/porting/prebuilt/firmwares/oplus/common/device_specific/peridot/vendor/app/CACertService/CACertService.apk")


def add_entries(src, dst, entries):
    shutil.copy(src, dst)
    with zipfile.ZipFile(dst, "a") as z:
        for name, data in entries:
            z.writestr(zipfile.ZipInfo(name), data)   # ZipInfo keeps the name exactly as given (no sanitising)


def outside_files(root):
    """Every file under root other than the output directory and the inputs the test put there itself."""
    found = []
    for d, dirs, files in os.walk(root):
        rel = os.path.relpath(d, root)
        if rel == "out" or rel.startswith("out" + os.sep) or rel.startswith("inputs"):
            continue
        for f in files:
            found.append(os.path.normpath(os.path.join(rel, f)))
    return found


def run_attack(binary, name, make_input, args):
    with tempfile.TemporaryDirectory() as tmp:
        root = os.path.join(tmp, "root")
        os.makedirs(os.path.join(root, "inputs"))
        os.makedirs(os.path.join(root, "sub", "deeper"))          # the output dir sits two levels down so '../..' stays in the sandbox
        out = os.path.join(root, "sub", "deeper", "out")
        inp = make_input(os.path.join(root, "inputs"))
        proc = subprocess.run([binary] + [a.format(inp=inp, out=out, root=root) for a in args], capture_output=True, cwd=root, timeout=120)
        escaped = [f for f in outside_files(root) if not f.startswith("sub" + os.sep + "deeper" + os.sep + "out")]
        # files the command may legitimately leave next to its output are not attacks; only the planted payload name counts
        escaped = [f for f in escaped if "pwned" in f]
        return escaped, proc.returncode, (proc.stderr or b"").decode("utf-8", "replace")[:160]


def main():
    binary = os.path.abspath(sys.argv[1])
    base = sys.argv[2] if len(sys.argv) > 2 else BASE_APK_DEFAULT
    attacks = []

    attacks.append(("extract-sig: META-INF/../../pwned",
                    lambda d: _apk(base, d, [("META-INF/../../../pwned_sig", b"x")]),
                    ["extract-sig", "{inp}", "{out}"]))
    attacks.append(("extract-resource: res/../../../pwned",
                    lambda d: _apk(base, d, [("res/../../../../pwned_res.xml", b"<x/>")]),
                    ["extract-resource", "{inp}", "pwned_res", "{out}"]))
    attacks.append(("decompile: raw entry ../../pwned",
                    lambda d: _apk(base, d, [("../../../pwned_raw", b"x")]),
                    ["decompile", "{inp}", "{out}"]))
    attacks.append(("decompile: assets/../../pwned",
                    lambda d: _apk(base, d, [("assets/../../../../pwned_assets", b"x")]),
                    ["decompile", "{inp}", "{out}"]))
    attacks.append(("decompile: res/../../pwned",
                    lambda d: _apk(base, d, [("res/../../../../pwned_res2", b"x")]),
                    ["decompile", "{inp}", "{out}"]))
    attacks.append(("extract-libs: lib/../pwned.so",
                    lambda d: _apk(base, d, [("lib/../pwned.so", b"x"), ("lib/..\\..\\pwned2.so", b"x")]),
                    ["extract-libs", "{inp}", "{out}"]))
    attacks.append(("add-smali-all: zip entry ../../pwned.smali",
                    lambda d: _smali_zip(base, d),
                    ["add-smali-all", base, "{root}/o.apk", "{inp}", "--no-sign"]))

    bad = 0
    for name, make, args in attacks:
        escaped, rc, err = run_attack(binary, name, make, args)
        if escaped:
            bad += 1
            print(f"VULNERABLE  {name}: wrote {escaped}")
        else:
            print(f"SAFE        {name} (exit {rc})")
    print(f"\n{len(attacks)} attacks, {bad} succeeded")
    return 1 if bad else 0


def _apk(base, d, entries):
    p = os.path.join(d, "evil.apk")
    add_entries(base, p, entries)
    return p


def _smali_zip(base, d):
    p = os.path.join(d, "evil.zip")
    with zipfile.ZipFile(p, "w") as z:
        z.writestr(zipfile.ZipInfo("../../../pwned.smali"), ".class public Lpwned/X;\n.super Ljava/lang/Object;\n")
        z.writestr(zipfile.ZipInfo("ok/Fine.smali"), ".class public Lok/Fine;\n.super Ljava/lang/Object;\n")
    return p


if __name__ == "__main__":
    sys.exit(main())
