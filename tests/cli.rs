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
