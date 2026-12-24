//! End-to-end tests of the built binary on a small APK made here (no fixtures needed).

use assert_cmd::Command;
use std::io::Write;
use std::path::Path;

/// A minimal valid DEX (header only is enough for the checksum logic) is not installable, but is a fine payload for these tests.
fn make_apk(path: &Path) {
    // reuse the library's own assembler so classes.dex is a real DEX
    let dex = apktoolkit::smali::assemble(&[".class public Lt/A;\n.super Ljava/lang/Object;\n"], *b"035").unwrap();
    let mut w = zip::ZipWriter::new(std::fs::File::create(path).unwrap());
    let stored = zip::write::FileOptions::default().compression_method(zip::CompressionMethod::Stored);
    for (n, d) in [("classes.dex", &dex[..]), ("assets/hello.txt", b"hello world, hello world, hello world")] {
        w.start_file(n, stored).unwrap();
        w.write_all(d).unwrap();
    }
    w.finish().unwrap();
}

fn atk(home: &Path) -> Command {
    let mut c = Command::cargo_bin("ApkToolKit").unwrap();
    c.env("HOME", home).env_remove("APPDATA").env_remove("XDG_CONFIG_HOME");
    c
}

#[test]
fn sign_then_verify_then_tamper() {
    let dir = tempfile::tempdir().unwrap();
    let (apk, signed, tampered) = (dir.path().join("a.apk"), dir.path().join("s.apk"), dir.path().join("t.apk"));
    make_apk(&apk);
    atk(dir.path()).args(["sign", apk.to_str().unwrap(), signed.to_str().unwrap()]).assert().success();
    let out = atk(dir.path()).args(["verify", signed.to_str().unwrap()]).assert().success().get_output().stdout.clone();
    let text = String::from_utf8(out).unwrap();
    assert!(text.contains("v2: verified") && text.contains("v3: verified"), "{text}");

    let mut bytes = std::fs::read(&signed).unwrap();
    let at = bytes.windows(11).position(|w| w == b"hello world").unwrap();
    bytes[at] ^= 1; // content changed after signing
    std::fs::write(&tampered, bytes).unwrap();
    atk(dir.path()).args(["verify", tampered.to_str().unwrap()]).assert().failure();
}

#[test]
fn align_drops_signatures_and_verify_json_is_json() {
    let dir = tempfile::tempdir().unwrap();
    let (apk, signed, aligned) = (dir.path().join("a.apk"), dir.path().join("s.apk"), dir.path().join("al.apk"));
    make_apk(&apk);
    atk(dir.path()).args(["sign", apk.to_str().unwrap(), signed.to_str().unwrap()]).assert().success();
    atk(dir.path()).args(["align", signed.to_str().unwrap(), aligned.to_str().unwrap()]).assert().success();
    let out = atk(dir.path()).args(["--json", "verify", aligned.to_str().unwrap()]).assert().success().get_output().stdout.clone();
    let text = String::from_utf8(out).unwrap();
    assert!(text.starts_with("{\"apk\":") && text.contains("\"ok\":true") && text.contains("none (unsigned)"), "{text}");
}

#[test]
fn malformed_input_is_an_error_not_a_crash() {
    let dir = tempfile::tempdir().unwrap();
    let junk = dir.path().join("junk.apk");
    std::fs::write(&junk, b"definitely not a zip").unwrap();
    let outdir = dir.path().join("o");
    for cmd in [vec!["verify"], vec!["sig-info"], vec!["open"], vec!["extract-libs"]] {
        let mut a = cmd.clone();
        a.push(junk.to_str().unwrap());
        if cmd[0] == "extract-libs" {
            a.push(outdir.to_str().unwrap());
        }
        let out = atk(dir.path()).args(&a).assert().failure().get_output().clone();
        assert_eq!(out.status.code(), Some(1), "{cmd:?} must exit 1 (not abort/segfault): {:?}", out.status);
        assert!(String::from_utf8_lossy(&out.stderr).contains("error"), "{cmd:?}");
    }
}

#[test]
fn replace_bytes_global_refuses_an_empty_pattern_and_fixes_the_header() {
    let dir = tempfile::tempdir().unwrap();
    let (apk, out) = (dir.path().join("a.apk"), dir.path().join("o.apk"));
    make_apk(&apk);
    atk(dir.path()).args(["replace-bytes-global", apk.to_str().unwrap(), out.to_str().unwrap(), "", ""]).assert().failure();
    atk(dir.path()).args(["replace-bytes-global", apk.to_str().unwrap(), out.to_str().unwrap(), "Lt/A;", "Lt/B;", "--no-sign"]).assert().success();
    atk(dir.path()).args(["verify", out.to_str().unwrap()]).assert().success();
}

#[test]
fn output_flag_writes_stdout_to_a_file_and_quiet_keeps_warnings() {
    let dir = tempfile::tempdir().unwrap();
    let apk = dir.path().join("a.apk");
    make_apk(&apk);
    let file = dir.path().join("report.txt");
    atk(dir.path()).args(["-o", file.to_str().unwrap(), "sig-info", apk.to_str().unwrap()]).assert().success().stdout("");
    assert!(std::fs::read_to_string(&file).unwrap().contains("v2/v3 signature"));
    // an unwritable output path is an error, not a silent no-op
    atk(dir.path()).args(["-o", "/nonexistent-dir/x.txt", "sig-info", apk.to_str().unwrap()]).assert().failure();
    // -q does not hide the result "nothing matched"
    let out = atk(dir.path()).args(["-q", "extract-resource", apk.to_str().unwrap(), "nothing", dir.path().join("r").to_str().unwrap()]).assert().success().get_output().clone();
    assert!(String::from_utf8_lossy(&out.stderr).contains("no entries matching"));
}

#[test]
fn a_commands_own_output_argument_is_not_the_global_output_flag() {
    // the global -o shares its name with commands' positional `output`; the two must not be confused (it once truncated the output file)
    let dir = tempfile::tempdir().unwrap();
    let apk = dir.path().join("a.apk");
    make_apk(&apk);
    let out = dir.path().join("hello.txt");
    atk(dir.path())
        .args(["extract-entry", apk.to_str().unwrap(), "assets/hello.txt", out.to_str().unwrap()])
        .assert()
        .success()
        .stdout(predicates::str::contains("Extracted"));
    assert_eq!(std::fs::read(&out).unwrap(), b"hello world, hello world, hello world");
}

// ---- aab-to-apk: a tiny bundle built by hand (protobuf encoded) ----

fn pb_varint(mut v: u64, out: &mut Vec<u8>) {
    loop {
        let b = (v & 0x7f) as u8;
        v >>= 7;
        if v == 0 {
            out.push(b);
            return;
        }
        out.push(b | 0x80);
    }
}
fn pb_bytes(n: u32, b: &[u8], out: &mut Vec<u8>) {
    pb_varint(u64::from(n) << 3 | 2, out);
    pb_varint(b.len() as u64, out);
    out.extend_from_slice(b);
}
fn pb_int(n: u32, v: u64, out: &mut Vec<u8>) {
    pb_varint(u64::from(n) << 3, out);
    pb_varint(v, out);
}
fn pb_msg(parts: &[(u32, Vec<u8>)]) -> Vec<u8> {
    let mut o = Vec::new();
    for (n, b) in parts {
        pb_bytes(*n, b, &mut o);
    }
    o
}

fn proto_xml(name: &str, attrs: &[(&str, &str, &str)]) -> Vec<u8> {
    let mut el = Vec::new();
    pb_bytes(3, name.as_bytes(), &mut el);
    for (uri, n, v) in attrs {
        let mut a = Vec::new();
        pb_bytes(1, uri.as_bytes(), &mut a);
        pb_bytes(2, n.as_bytes(), &mut a);
        pb_bytes(3, v.as_bytes(), &mut a);
        pb_bytes(4, &a, &mut el);
    }
    pb_msg(&[(1, el)])
}

fn make_aab(path: &Path) {
    let dex = apktoolkit::smali::assemble(&[".class public Lt/A;\n.super Ljava/lang/Object;\n"], *b"035").unwrap();
    // resources.pb: one string "greeting" = "hi", public, plus a layout that is a proto XML file
    let item_str = pb_msg(&[(2, pb_msg(&[(1, b"hi".to_vec())]))]);
    let value = pb_msg(&[(4, item_str)]);
    let cv = pb_msg(&[(1, vec![]), (2, value)]);
    let mut vis = Vec::new();
    pb_int(1, 2, &mut vis);
    let mut e = Vec::new();
    let mut eid = Vec::new();
    pb_int(1, 0, &mut eid);
    pb_bytes(1, &eid, &mut e);
    pb_bytes(2, b"greeting", &mut e);
    pb_bytes(3, &vis, &mut e);
    pb_bytes(6, &cv, &mut e);
    let mut t = Vec::new();
    let mut tid = Vec::new();
    pb_int(1, 1, &mut tid);
    pb_bytes(1, &tid, &mut t);
    pb_bytes(2, b"string", &mut t);
    pb_bytes(3, &e, &mut t);
    let mut p = Vec::new();
    let mut pid = Vec::new();
    pb_int(1, 0x7f, &mut pid);
    pb_bytes(1, &pid, &mut p);
    pb_bytes(2, b"com.example", &mut p);
    pb_bytes(3, &t, &mut p);
    // a layout entry whose value is a file reference of kind PROTO_XML (3)
    let mut file = Vec::new();
    pb_bytes(1, b"res/layout/main.xml", &mut file);
    pb_int(2, 3, &mut file);
    let lv = pb_msg(&[(4, pb_msg(&[(5, file)]))]);
    let lcv = pb_msg(&[(1, vec![]), (2, lv)]);
    let mut le = Vec::new();
    let mut leid = Vec::new();
    pb_int(1, 0, &mut leid);
    pb_bytes(1, &leid, &mut le);
    pb_bytes(2, b"main", &mut le);
    pb_bytes(6, &lcv, &mut le);
    let mut lt = Vec::new();
    let mut ltid = Vec::new();
    pb_int(1, 2, &mut ltid);
    pb_bytes(1, &ltid, &mut lt);
    pb_bytes(2, b"layout", &mut lt);
    pb_bytes(3, &le, &mut lt);
    pb_bytes(3, &lt, &mut p);
    let mut table = Vec::new();
    pb_bytes(2, &p, &mut table);

    let mut w = zip::ZipWriter::new(std::fs::File::create(path).unwrap());
    let o = zip::write::FileOptions::default();
    for (n, d) in [
        ("BundleConfig.pb", vec![]),
        ("base/manifest/AndroidManifest.xml", proto_xml("manifest", &[("", "package", "com.example")])),
        ("base/resources.pb", table),
        ("base/dex/classes.dex", dex),
        ("base/assets/a.txt", b"asset".to_vec()),
        ("base/root/META-INF/services/x", b"svc".to_vec()),
        ("base/res/layout/main.xml", proto_xml("LinearLayout", &[])),
    ] {
        w.start_file(n, o).unwrap();
        w.write_all(&d).unwrap();
    }
    w.finish().unwrap();
}

#[test]
fn aab_to_apk_converts_a_module() {
    let dir = tempfile::tempdir().unwrap();
    let (aab, out) = (dir.path().join("a.aab"), dir.path().join("o.apk"));
    make_aab(&aab);
    atk(dir.path()).args(["aab-to-apk", aab.to_str().unwrap(), out.to_str().unwrap()]).assert().success().stdout(predicates::str::contains("Converted module \"base\""));
    let mut z = zip::ZipArchive::new(std::fs::File::open(&out).unwrap()).unwrap();
    let mut names: Vec<String> = z.file_names().map(str::to_owned).collect();
    names.sort();
    assert_eq!(names, ["AndroidManifest.xml", "META-INF/services/x", "assets/a.txt", "classes.dex", "res/layout/main.xml", "resources.arsc"]);
    // the manifest and the table are binary now: binary XML starts 03 00 08 00, a resource table 02 00 0c 00
    let mut head = [0u8; 4];
    std::io::Read::read_exact(&mut z.by_name("AndroidManifest.xml").unwrap(), &mut head).unwrap();
    assert_eq!(head, [3, 0, 8, 0]);
    std::io::Read::read_exact(&mut z.by_name("res/layout/main.xml").unwrap(), &mut head).unwrap();
    assert_eq!(head, [3, 0, 8, 0], "a layout the table calls proto XML is converted");
    std::io::Read::read_exact(&mut z.by_name("resources.arsc").unwrap(), &mut head).unwrap();
    assert_eq!(head, [2, 0, 12, 0]);
    drop(z);
    atk(dir.path()).args(["verify", out.to_str().unwrap()]).assert().success();
}

#[test]
fn aab_to_apk_names_the_modules_when_asked_for_a_missing_one() {
    let dir = tempfile::tempdir().unwrap();
    let (aab, out) = (dir.path().join("a.aab"), dir.path().join("o.apk"));
    make_aab(&aab);
    let r = atk(dir.path()).args(["aab-to-apk", aab.to_str().unwrap(), out.to_str().unwrap(), "--module", "nope"]).assert().failure();
    assert!(String::from_utf8_lossy(&r.get_output().stderr).contains("base"), "the error lists the modules that exist");
    assert!(!out.exists());
    // a plain APK is not a bundle
    let apk = dir.path().join("a.apk");
    make_apk(&apk);
    atk(dir.path()).args(["aab-to-apk", apk.to_str().unwrap(), out.to_str().unwrap()]).assert().failure();
}
