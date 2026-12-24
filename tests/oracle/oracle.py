#!/usr/bin/env python3
"""Differential test: run the same ApkToolKit operations through two binaries and compare everything observable.

    tests/oracle/oracle.py --old <reference binary> --new <binary under test> APK [APK ...]

For each APK a set of read-only and mutating commands is run in two clean sandboxes, one per binary. Compared: exit code,
stdout and stderr (with the sandbox path normalised), and the contents of every file or directory a command produced; an APK
is compared entry by entry (name, compression method, SHA-256 of the data) plus its APK signing block.

The reference binary is any build whose behaviour must be kept, e.g. the one a release shipped. Exit status 1 if anything differs.
"""
import argparse
import hashlib
import os
import re
import shutil
import subprocess
import sys
import tempfile
import zipfile

SMALI_NEW_CLASS = """.class public Lcom/oof/oracle/Hello;
.super Ljava/lang/Object;

.method public constructor <init>()V
    .locals 0
    invoke-direct {p0}, Ljava/lang/Object;-><init>()V
    return-void
.end method

.method public static answer()I
    .locals 1
    const/16 v0, 0x2a
    return v0
.end method
"""


def sha(data):
    return hashlib.sha256(data).hexdigest()[:16]


def signing_block(data):
    """The APK signing block bytes (v2/v3), or b''."""
    i = data.rfind(b"PK\x05\x06")
    if i < 0 or i + 22 > len(data):
        return b""
    cd = int.from_bytes(data[i + 16:i + 20], "little")
    if cd < 24 or data[cd - 16:cd] != b"APK Sig Block 42":
        return b""
    size = int.from_bytes(data[cd - 24:cd - 16], "little")
    return data[cd - size - 8:cd]


def snapshot_apk(path):
    data = open(path, "rb").read()
    out = {"signing_block": sha(signing_block(data))}
    try:
        with zipfile.ZipFile(path) as z:
            for info in z.infolist():
                align = ""
                if info.compress_type == 0:   # where a stored entry's data starts: Android needs it aligned to map it
                    nlen, elen = int.from_bytes(data[info.header_offset + 26:info.header_offset + 28], "little"), int.from_bytes(data[info.header_offset + 28:info.header_offset + 30], "little")
                    at = info.header_offset + 30 + nlen + elen
                    align = " align=" + str(next(a for a in (16384, 4096, 1024, 16, 8, 4, 2, 1) if at % a == 0))
                out["entry " + info.filename] = f"method={info.compress_type}{align} {sha(z.read(info.filename))}"
    except zipfile.BadZipFile:
        out["BAD ZIP"] = sha(data)
    return out


def snapshot_path(root, rel):
    p = os.path.join(root, rel)
    snap = {}
    if os.path.isdir(p):
        for d, _, files in os.walk(p):
            for f in sorted(files):
                fp = os.path.join(d, f)
                snap["file " + os.path.relpath(fp, root)] = sha(open(fp, "rb").read())
    elif os.path.exists(p):
        if zipfile.is_zipfile(p) and p.endswith((".apk", ".jar")):
            for k, v in snapshot_apk(p).items():
                snap[f"{rel}: {k}"] = v
        else:
            snap["file " + rel] = sha(open(p, "rb").read())
    else:
        snap["missing " + rel] = ""
    return snap


class Runner:
    def __init__(self, binary, apk, workdir):
        self.apk, self.work = apk, workdir
        os.makedirs(workdir)
        # both binaries run under the same file name: usage and error text mention it
        os.makedirs(os.path.join(workdir, "bin"))
        self.binary = os.path.join(workdir, "bin", "ApkToolKit")
        shutil.copy(binary, self.binary)
        self.apk_path = os.path.join(workdir, "in.apk")
        shutil.copy(apk, self.apk_path)

    def run(self, args, outputs, stdin=None):
        """args: list with {apk} and {w} placeholders; outputs: relative paths to snapshot afterwards."""
        argv = [self.binary] + [a.format(apk=self.apk_path, w=self.work) for a in args]
        proc = subprocess.run(argv, cwd=self.work, input=stdin, capture_output=True, timeout=300)
        norm = lambda b: b.decode("utf-8", "replace").replace(self.work, "<SB>")
        result = {"rc": proc.returncode, "stdout": norm(proc.stdout), "stderr": norm(proc.stderr)}
        snaps = {}
        for rel in outputs:
            snaps.update(snapshot_path(self.work, rel))
        result["files"] = snaps
        return result


def parse_classes(text):
    return [l[4:] for l in text.splitlines() if l.startswith("  - ")]


def pick_method(binary, apk, classes, tmp):
    """First class with a void non-abstract method that has a body: (class, method)."""
    for cls in classes[:60]:
        out = subprocess.run([binary, "view", apk, cls], capture_output=True, timeout=120)
        text = out.stdout.decode("utf-8", "replace")
        for m in re.finditer(r"^\.method (?P<mods>[^\n]*?) (?P<name>[<>\w$]+)\((?P<args>[^)]*)\)V\n(?P<body>.*?)^\.end method", text, re.S | re.M):
            mods, body = m.group("mods"), m.group("body")
            if "abstract" in mods or "native" in mods or "return-void" not in body or m.group("name").startswith("<"):
                continue
            return cls, m.group("name"), text
    return None, None, None


def cases(binary, apk, tmp):
    """The list of (name, args, outputs) to run; computed from the reference binary's view of the APK."""
    opened = subprocess.run([binary, "open", apk], capture_output=True, timeout=120).stdout.decode("utf-8", "replace")
    classes = parse_classes(opened)
    cls, meth, cls_text = pick_method(binary, apk, classes, tmp)
    c = []
    c.append(("open", ["open", "{apk}"], []))
    c.append(("sig-info", ["sig-info", "{apk}"], []))
    c.append(("no command", [], []))
    c.append(("unknown command", ["frobnicate"], []))
    c.append(("open missing file", ["open", "{w}/nope.apk"], []))
    c.append(("extract-sig", ["extract-sig", "{apk}", "{w}/sig"], ["sig"]))
    c.append(("extract-entry manifest", ["extract-entry", "{apk}", "AndroidManifest.xml", "{w}/m.bin"], ["m.bin"]))
    c.append(("extract-entry dex", ["extract-entry", "{apk}", "classes.dex", "{w}/c.dex"], ["c.dex"]))
    c.append(("extract-entry missing", ["extract-entry", "{apk}", "no/such/entry", "{w}/x"], ["x"]))
    c.append(("extract-libs", ["extract-libs", "{apk}", "{w}/libs"], ["libs"]))
    c.append(("extract-resource values", ["extract-resource", "{apk}", "values", "{w}/res"], ["res"]))
    c.append(("extract-resource none", ["extract-resource", "{apk}", "zzzzz", "{w}/res2"], ["res2"]))
    c.append(("extract-smali-all", ["extract-smali-all", "{apk}", "{w}/smali"], ["smali"]))
    c.append(("decompile", ["decompile", "{apk}", "{w}/dec"], ["dec"]))
    c.append(("decompile --no-smali", ["decompile", "{apk}", "{w}/dec2", "--no-smali"], ["dec2"]))
    if classes:
        first, last = classes[0], classes[-1]
        for tag, k in (("first", first), ("last", last)):
            c.append((f"view {tag}", ["view", "{apk}", k], []))
            c.append((f"extract-smali-class {tag}", ["extract-smali-class", "{apk}", k, "{w}/cls.smali"], ["cls.smali"]))
        c.append(("view missing class", ["view", "{apk}", "no.such.Clazz"], []))
    if cls:
        c.append(("view method", ["view", "{apk}", cls, "--method", meth], []))
        c.append(("view java", ["view", "{apk}", cls, "--format", "java"], []))
        c.append(("discover-method", ["discover-method", "{apk}", meth], []))
        c.append(("discover-text", ["discover-text", "{apk}", "Landroid"], []))
        c.append(("discover-text none", ["discover-text", "{apk}", "zzz-not-there-zzz"], []))
        body = ".locals 0\nreturn-void"
        for sign in (["--no-sign"], []):
            tag = "nosign" if sign else "default"
            c.append((f"patch method {tag}", ["patch", "{apk}", "{w}/o.apk", "--class", cls, "--method", meth, "--smali-body", body] + sign, ["o.apk"]))
        c.append(("patch replace-text", ["patch", "{apk}", "{w}/o.apk", "-p", "replace-text", "--class", cls, "--method", meth, "--old", "return-void", "--new", "nop\n    return-void", "--no-sign"], ["o.apk"]))
        c.append(("patch insert-after", ["patch", "{apk}", "{w}/o.apk", "-p", "insert-after", "--class", cls, "--method", meth, "--anchor", ".locals", "--text", "    nop", "--no-sign"], ["o.apk"]))
        c.append(("patch insert-before", ["patch", "{apk}", "{w}/o.apk", "-p", "insert-before", "--class", cls, "--method", meth, "--anchor", "return-void", "--text", "    nop", "--no-sign"], ["o.apk"]))
        c.append(("patch remove-lines", ["patch", "{apk}", "{w}/o.apk", "-p", "remove-lines", "--class", cls, "--method", meth, "--pattern", "nop", "--no-sign"], ["o.apk"]))
        c.append(("patch append-method", ["patch", "{apk}", "{w}/o.apk", "-p", "append-method", "--class", cls, "--method-decl", ".method public static oracleAdded()V", "--smali-body", ".locals 0\nreturn-void", "--no-sign"], ["o.apk"]))
        c.append(("patch replace-text-class", ["patch", "{apk}", "{w}/o.apk", "-p", "replace-text-class", "--class", cls, "--old", "return-void", "--new", "return-void", "--no-sign"], ["o.apk"]))
        c.append(("patch replace-text-global", ["patch", "{apk}", "{w}/o.apk", "-p", "replace-text-global", "--old", "nop", "--new", "nop", "--no-sign"], ["o.apk"]))
        c.append(("patch missing class", ["patch", "{apk}", "{w}/o.apk", "--class", "no.such.Clazz", "--method", "m", "--smali-body", body, "--no-sign"], ["o.apk"]))
        c.append(("patch missing method", ["patch", "{apk}", "{w}/o.apk", "--class", cls, "--method", "noSuchMethod", "--smali-body", body, "--no-sign"], ["o.apk"]))
        c.append(("patch needs flags", ["patch", "{apk}", "{w}/o.apk", "--no-sign"], ["o.apk"]))
        c.append(("multi-patch", ["multi-patch", "{apk}", "{w}/o.apk", "--patch-body", f"{cls}#{meth}=.locals 0\nreturn-void", "--no-sign"], ["o.apk"]))
        c.append(("multi-patch typed", ["multi-patch", "{apk}", "{w}/o.apk", "--patch-body", f"{cls}#{meth}:insert-before=return-void|    nop", "--no-sign"], ["o.apk"]))
        c.append(("inject-smali-class", ["extract-smali-class", "{apk}", cls, "{w}/one.smali"], ["one.smali"]))
    c.append(("replace-bytes-global", ["replace-bytes-global", "{apk}", "{w}/o.apk", "Landroid", "Landrold", "--no-sign"], ["o.apk"]))
    c.append(("replace-bytes-global len mismatch", ["replace-bytes-global", "{apk}", "{w}/o.apk", "Landroid", "Land", "--no-sign"], ["o.apk"]))
    c.append(("put-entry", ["put-entry", "{apk}", "{w}/o.apk", "assets/oracle.txt", "{w}/payload.txt", "--no-sign"], ["o.apk"]))
    c.append(("put-entry default sign", ["put-entry", "{apk}", "{w}/o.apk", "assets/oracle.txt", "{w}/payload.txt"], ["o.apk"]))
    c.append(("put-entry with sig-dir", ["extract-sig", "{apk}", "{w}/sigdir"], ["sigdir"]))
    c.append(("put-entry sig-dir restore", ["put-entry", "{apk}", "{w}/o.apk", "assets/oracle.txt", "{w}/payload.txt", "--sig-dir", "{w}/sigdir"], ["o.apk"]))
    c.append(("add-smali", ["add-smali", "{apk}", "{w}/o.apk", "{w}/Hello.smali", "--no-sign"], ["o.apk"]))
    c.append(("add-smali-all dir", ["add-smali-all", "{apk}", "{w}/o.apk", "{w}/smalidir", "--no-sign"], ["o.apk"]))
    c.append(("put-resource-all", ["extract-resource", "{apk}", "values", "{w}/resdir"], ["resdir"]))
    c.append(("put-resource-all apply", ["put-resource-all", "{apk}", "{w}/o.apk", "{w}/resdir", "--no-sign"], ["o.apk"]))
    c.append(("recompile (from decompile)", ["decompile", "{apk}", "{w}/dec"], ["dec"]))
    c.append(("recompile apply", ["recompile", "{w}/dec", "{w}/o.apk", "--no-sign"], ["o.apk"]))
    c.append(("recompile apply default", ["recompile", "{w}/dec", "{w}/o2.apk"], ["o2.apk"]))
    c.append(("json open", ["--json", "open", "{apk}"], []))
    c.append(("quiet open", ["-q", "open", "{apk}"], []))
    return c, cls


def run_case_sequence(binary, apk, workdir, case_list, cls):
    """Run every case in the same sandbox (so cases that need an earlier case's files can have them)."""
    r = Runner(binary, apk, workdir)
    open(os.path.join(workdir, "payload.txt"), "wb").write(b"oracle payload\n")
    open(os.path.join(workdir, "Hello.smali"), "w").write(SMALI_NEW_CLASS)
    os.makedirs(os.path.join(workdir, "smalidir"))
    open(os.path.join(workdir, "smalidir", "Hello.smali"), "w").write(SMALI_NEW_CLASS)
    results = []
    for name, args, outputs in case_list:
        # a mutating case must not see the previous case's output file
        for stale in ("o.apk", "o2.apk"):
            p = os.path.join(workdir, stale)
            if os.path.exists(p) and any(a.endswith(stale) for a in args):
                os.remove(p)
        results.append((name, r.run(args, outputs)))
    # second stage: re-inject the extracted class, and put a resource back
    one = os.path.join(workdir, "one.smali")
    if cls and os.path.exists(one):
        results.append(("inject-smali-class apply", r.run(["inject-smali-class", "{apk}", "{w}/o.apk", cls, "{w}/one.smali", "--no-sign"], ["o.apk"])))
    return results


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--old", required=True)
    ap.add_argument("--new", required=True)
    ap.add_argument("--verbose", action="store_true")
    ap.add_argument("apks", nargs="+")
    a = ap.parse_args()
    total = bad = 0
    for apk in a.apks:
        with tempfile.TemporaryDirectory() as tmp:
            case_list, cls = cases(a.old, apk, tmp)
            old = run_case_sequence(a.old, apk, os.path.join(tmp, "old"), case_list, cls)
            new = run_case_sequence(a.new, apk, os.path.join(tmp, "new"), case_list, cls)
        print(f"== {os.path.basename(apk)}: {len(old)} cases")
        for (name, ro), (_, rn) in zip(old, new):
            total += 1
            diffs = [k for k in ("rc", "stdout", "stderr", "files") if ro[k] != rn[k]]
            if diffs:
                bad += 1
                print(f"  DIFFERENT  {name}: {', '.join(diffs)}")
                if "files" in diffs:
                    for k in sorted(set(ro["files"]) | set(rn["files"])):
                        if ro["files"].get(k) != rn["files"].get(k):
                            print(f"      {k}: old={ro['files'].get(k)} new={rn['files'].get(k)}")
                for k in ("stdout", "stderr"):
                    if k in diffs:
                        print(f"      {k} old: {ro[k][:200]!r}\n      {k} new: {rn[k][:200]!r}")
                if "rc" in diffs:
                    print(f"      rc old={ro['rc']} new={rn['rc']}")
            elif a.verbose:
                print(f"  same       {name} (rc={ro['rc']})")
    print(f"\n{total} cases, {bad} differ")
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main())
