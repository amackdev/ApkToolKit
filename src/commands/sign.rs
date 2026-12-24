//! `ApkToolKit sign` — sign an APK with v2 + v3 (and optionally v1) signatures.
//!
//! The key is one of: a PKCS#8 key and certificate (`--key` + `--cert`), a JKS/PKCS#12 keystore (`--keystore`), or, when none is
//! given, a key created on first use in the user's config directory (the same one every run, so updates of an app keep working).

use crate::apk::Apk;
use crate::error::{Error, Result};
use crate::fsutil::{sibling_temp, TempFile};
use apkscope_core::apksign;
use std::fs::OpenOptions;
use std::path::Path;

pub struct SignArgs<'a> {
    pub key: Option<&'a str>,
    pub cert: Option<&'a str>,
    pub keystore: Option<&'a str>,
    pub ks_pass: Option<&'a str>,
    pub key_pass: Option<&'a str>,
    pub alias: Option<&'a str>,
    pub v1: bool,
}

/// A password given as `pass:TEXT`, `env:NAME`, `file:PATH` (first line), or plain text. Passing it on the command line shows it to
/// every user of the machine in the process list; `env:` and `file:` avoid that.
pub fn resolve_password(spec: &str) -> Result<String> {
    if let Some(name) = spec.strip_prefix("env:") {
        return std::env::var(name).map_err(|_| Error::Other(format!("environment variable {name} is not set")));
    }
    if let Some(path) = spec.strip_prefix("file:") {
        let text = std::fs::read_to_string(path).map_err(Error::Io)?;
        return Ok(text.lines().next().unwrap_or("").to_string());
    }
    Ok(spec.strip_prefix("pass:").unwrap_or(spec).to_string())
}

fn load_key(a: &SignArgs) -> Result<(apksign::Key, String)> {
    let sign_err = |e: apkscope_core::Error| Error::Other(format!("key: {}", crate::output::error_chain(&e)));
    match (a.key, a.cert, a.keystore) {
        (Some(k), Some(c), None) => Ok((apksign::load(Path::new(k), Path::new(c)).map_err(sign_err)?, format!("key {k}"))),
        (None, None, Some(ks)) => {
            let pass = resolve_password(a.ks_pass.ok_or_else(|| Error::Other("--keystore needs --ks-pass".into()))?)?;
            let key_pass = a.key_pass.map(resolve_password).transpose()?;
            Ok((apksign::load_keystore(Path::new(ks), &pass, key_pass.as_deref(), a.alias).map_err(sign_err)?, format!("keystore {ks}")))
        }
        (None, None, None) => {
            let (key, dir) = apksign::default_key().map_err(sign_err)?;
            Ok((key, format!("default key in {}", dir.display())))
        }
        (Some(_), None, _) | (None, Some(_), _) => Err(Error::Other("--key and --cert go together".into())),
        _ => Err(Error::Other("give either --key/--cert or --keystore, not both".into())),
    }
}

pub fn run(input: &str, output: &str, a: &SignArgs) -> Result<()> {
    let (key, source) = load_key(a)?;
    let mut apk = Apk::open(input)?;
    apk.edits()?;

    // signing wants an APK without a signing block: build one next to the output, sign it where it is, move it into place
    let out_path = Path::new(output);
    let tmp = sibling_temp(out_path, "sign");
    let guard = TempFile(tmp.clone());
    let tmp_str = tmp.to_str().ok_or_else(|| Error::Other("output path is not valid UTF-8".into()))?;
    crate::output::write_apk(&mut apk, tmp_str, None)?;
    {
        let mut f = OpenOptions::new().read(true).write(true).open(&tmp).map_err(Error::Io)?;
        apksign::sign_with(&mut f, &key, a.v1).map_err(|e| Error::Other(format!("signing failed: {}", crate::output::error_chain(&e))))?;
    }
    std::fs::rename(&tmp, out_path).map_err(Error::Io)?;
    std::mem::forget(guard);
    println!("Signed {input} with {source} (v2 + v3{}).", if a.v1 { " + v1" } else { "" });
    println!("Output: {output}");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn passwords_come_from_text_env_or_file() {
        assert_eq!(resolve_password("secret").unwrap(), "secret");
        assert_eq!(resolve_password("pass:env:x").unwrap(), "env:x", "an explicit pass: prefix is literal");
        std::env::set_var("ATK_TEST_PW", "from-env");
        assert_eq!(resolve_password("env:ATK_TEST_PW").unwrap(), "from-env");
        assert!(resolve_password("env:ATK_DEFINITELY_NOT_SET_42").is_err());
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("pw");
        std::fs::write(&f, "first line\nsecond\n").unwrap();
        assert_eq!(resolve_password(&format!("file:{}", f.display())).unwrap(), "first line");
        assert!(resolve_password("file:/nonexistent/pw").is_err());
    }

    #[test]
    fn inconsistent_key_options_are_refused() {
        let base = SignArgs { key: None, cert: None, keystore: None, ks_pass: None, key_pass: None, alias: None, v1: false };
        assert!(load_key(&SignArgs { key: Some("k"), ..base }).is_err());
        let both = SignArgs { key: Some("k"), cert: Some("c"), keystore: Some("s"), ks_pass: None, key_pass: None, alias: None, v1: false };
        assert!(load_key(&both).is_err());
        let nopass = SignArgs { keystore: Some("s"), key: None, cert: None, ks_pass: None, key_pass: None, alias: None, v1: false };
        assert!(load_key(&nopass).err().unwrap().to_string().contains("--ks-pass"));
    }
}
