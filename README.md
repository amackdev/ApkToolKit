# ApkToolKit

Professional APK modding toolkit: extract, patch, rebuild, decompile, recompile, and sign APKs without full extraction.
Built in Rust on top of [apkscope-core](https://github.com/suffixing/apkscope), providing native
Windows/Linux binaries with a CLI and a reusable library.

## Design

ApkToolKit is **library-first**. The `apktoolkit` library exposes the modding primitives as a
public API, and the `ApkToolKit` binary is a thin CLI on top of it. There is no GUI.

## Library (`apktoolkit`)

The library is the stable surface. Key modules:

- **`apk::Apk`** — an open APK/JAR handle for in-place editing: `open`, `classes`, `dex`,
  `put_entry`/`read`, `files`/`file`/`put` (resources), `package_name`, `rebuild`. Edits live in
  memory until `rebuild` writes them out — no full extraction required.
- **`smali::Smali`** — method-granularity smali editing. Export a class from an APK, patch it,
  inject it back:
  - `Smali::export(&mut apk, class)` — round-trip a DEX class to smali text
  - `patch_method`, `replace_text`, `insert_after`, `insert_before`, `remove_lines`,
    `append_method`, `replace_text_all`, `extract_method`, `has_method`
  - `inject_into` / `inject_into_dex` — write edited smali back into the APK
  - `list_classes`, `assemble`, `export_class` helpers
- **`signature`** — META-INF signature extract/restore and APK signing block (v2/v3) handling.

Example:

```rust,no_run
use apktoolkit::{apk::Apk, smali::Smali, error::Result};

fn patch(apk_path: &str, out: &str) -> Result<()> {
    let mut apk = Apk::open(apk_path)?;
    let mut smali = Smali::export(&mut apk, "com.android.systemui.StatusBar")?;
    smali.patch_method("onCreate", "const/4 v0, 0x1\nreturn v0")?;
    smali.inject_into(&mut apk, "com.android.systemui.StatusBar")?;
    let mut out = std::fs::File::create(out)?;
    apk.rebuild(&mut out)?;
    Ok(())
}
```

## Install

```bash
cd ApkToolKit
cargo build --release
# Binary: target/release/ApkToolKit
```

CLI-only. There is no GUI feature; `cargo build --release` builds the binary directly.

## CLI Usage

### Inspect an APK

```bash
ApkToolKit open SystemUI.apk
```

Shows package name, class count, and META-INF signature info.

### View a class or method as smali

```bash
# Whole class as smali
ApkToolKit view SystemUI.apk com.android.systemui.StatusBar --smali

# One method as smali
ApkToolKit view SystemUI.apk com.android.systemui.StatusBar --method onCreate --smali
```

### Patch a method (signatures auto-restored by default)

```bash
# 1. Dump the method to edit
ApkToolKit view SystemUI.apk com.android.systemui.StatusBar --method onCreate --smali > onCreate.smali

# 2. Edit onCreate.smali in your editor

# 3. Patch + rebuild (signatures auto-restored)
ApkToolKit patch SystemUI.apk SystemUI_modded.apk \
    -p method --class com.android.systemui.StatusBar \
    --method onCreate --smali-file onCreate.smali
```

Signatures (META-INF + v2/v3 signing block) are **auto-extracted before patching and re-applied after**.
Use `--no-sign` for unsigned output.

### Patch and preserve signatures explicitly (APKEditor-compatible workflow)

```bash
# 1. Extract original signatures
ApkToolKit extract-sig SystemUI.apk ./sig-backup/

# 2. Dump and edit the method
ApkToolKit view SystemUI.apk com.android.systemui.StatusBar --method onCreate --smali > onCreate.smali

# 3. Patch and restore original META-INF from backup
ApkToolKit patch SystemUI.apk SystemUI_modded.apk \
    -p method --class com.android.systemui.StatusBar \
    --method onCreate --smali-file onCreate.smali \
    --sig-dir ./sig-backup/
```

### Sign with your own key

Editing commands write an unsigned APK (or restore saved signatures with `--sig-dir`). To sign the result, use `sign`:

```bash
ApkToolKit sign SystemUI_modded.apk SystemUI_signed.apk \
    --keystore platform.jks --ks-pass env:KS_PASS --alias platform
# or a PKCS#8 key and certificate:
ApkToolKit sign in.apk out.apk --key platform.pk8 --cert platform.x509.pem
# add --v1 for a JAR signature (Android 5-6)
ApkToolKit verify SystemUI_signed.apk
```

Passwords may be given as text, `env:NAME` or `file:PATH` (the last two keep them out of the process list). With no key options a key is created once in your config directory and reused.

### Patch types (`-p` / `--patch-type`)

| Type | Description |
|------|-------------|
| `method` (default) | Replace a method's body (`--smali-file` or `--smali-body`) |
| `replace-text` | Replace text inside a method body (scoped sed) |
| `insert-after` | Insert text after an anchor line in a method |
| `insert-before` | Insert text before an anchor line in a method |
| `remove-lines` | Remove lines matching a pattern in a method |
| `append-method` | Append a new method to a class |
| `replace-text-class` | Replace text in all methods of a class |
| `replace-text-global` | Replace text in all methods (global scoped sed) |

Each type requires its own set of flags (e.g. `--old`/`--new` for `replace-text`,
`--anchor`/`--text` for `insert-after`, `--pattern` for `remove-lines`,
`--method-decl`/`--smali-body` for `append-method`). See `ApkToolKit patch --help`.

### Decompile (full extraction)

```bash
ApkToolKit decompile SystemUI.apk ./out/
```

Extracts every DEX file one-by-one into `smali/`, `smali2/`, `smali3/`… directories,
with multithreading within each DEX across its classes. Also extracts:
- `original/` — raw entries (classes*.dex, resources.arsc, META-INF, lib, assets…)
- `AndroidManifest.xml` — decoded manifest (binary XML → text)
- `res/` — decoded resources (binary XML → text)
- `original/signatures/` — auto-extracted META-INF + v2/v3 signing block

### Recompile (full rebuild)

```bash
ApkToolKit recompile ./out/ SystemUI_modded.apk
```

Rebuilds an APK from a decompiled directory:
- Reassembles each `smaliN/` directory into `classesN.dex`
- Puts decoded resources back through `Apk::put` (text XML → binary XML)
- Raw entries from `original/` preserved as-is
- **Signatures restored by default** from `original/signatures/` (--no-sign to skip)

### Multi-patch (patch multiple methods at once)

```bash
ApkToolKit multi-patch SystemUI.apk SystemUI_modded.apk \
    --patch-body "Class#method=body" \
    --patch-body "Class2#method2=file.smali"
```

### Other commands

- `extract-entry` / `put-entry` — single APK/JAR entry
- `extract-resource` / `put-resource` / `put-resource-all` — resources (binary XML decoded to text)
- `extract-libs` — native libraries (.so)
- `discover-method` / `discover-text` — find classes/methods/text in DEX
- `extract-sig` / `sig-info` — META-INF signatures
- `merge-splits` — fold a split APK set (`.apks`/`.xapk`/`.apkm`/`.zip` bundle or a directory of `.apk` files) into one APK: config splits' libs, assets and resources are merged into the base, feature splits' code is appended, and the manifest's split-required flags are removed. Output is unsigned; run `verify`, then sign. Resource values that cannot be moved safely (styled text, resources the base does not define) are skipped and counted in the report.
- `verify` — checks an APK: ZIP CRCs, DEX checksum/SHA-1, stored DEX 4-byte aligned, native libs 4096-aligned, and the v1/v2/v3 signatures against the content; exits non-zero on failure, `--json` for machine-readable output
- `aab-to-apk` — convert one module of an Android App Bundle (`.aab`, default `base`; `--module NAME`) into an APK: manifest, every compiled XML and the resource table are converted from protobuf to the binary formats Android installs, `dex/` and `root/` are laid out as in an APK. Unsigned: `sign` it. The conversion is checked against `aapt2 convert` (`tests/aab/compare.sh BUNDLE MODULE`), which it matches on resource tables, XML and every other file. Only one module is converted; feature modules are separate APKs.
- `sign` / `align` — sign an APK (v2 + v3, `--v1` optional) with a key or keystore; rewrite with zipalign-style alignment

Global flags (before the command): `--json` (verify, merge-splits), `-q` (hide progress lines; warnings stay), `-o FILE` (write the command's stdout to FILE).
- `add-smali` / `add-smali-all` — add new smali classes as DEX entries
- `extract-smali-class` / `extract-smali-all` — dump classes to smali files
- `inject-smali-class` / `inject-smali-all` — inject edited smali back
- `replace-bytes-global` — raw byte find/replace across all DEX entries

See the CLI help (`ApkToolKit <command> --help`) for each command's options.

## Smali Editing

ApkToolKit works directly on smali (DEX bytecode in text form). You never need to fully
decompile/recompile the APK — only the methods/classes you touch are rewritten.

The smali editing lives in the `smali::Smali` library type, which the CLI commands use:

- **view** — export a class or single method as smali
- **patch -p method** — replace one method's body (`--smali-file` or `--smali-body`)
- **multi-patch** — patch several methods in a single rebuild pass
- **patch -p replace-text-class / replace-text-global** — scoped sed replacement
- **patch -p insert-after / insert-before** — insert text at an anchor line
- **patch -p remove-lines** — remove lines matching a pattern
- **patch -p append-method** — append a new method to a class
- **add-smali** / **add-smali-all** — add new smali classes as DEX entries
- **extract-smali-class** / **extract-smali-all** — dump classes to smali files
- **inject-smali-class** / **inject-smali-all** — inject edited smali back

### Smali quick reference

- **Registers**: local variables are `v0`, `v1`, … (wide types like `double`/`long` take two registers).
- **Method signature**: `Lcom/android/systemui/StatusBar;->onCreate(Landroid/os/Bundle;)V`
  - `L<class>;-><method>(<args>)<return>`
  - `V` = void, `Z` = boolean, `B` = byte, `S` = short, `C` = char, `I` = int, `J` = long, `F` = float, `D` = double, `[` = array, `L<class>;` = object.
- **Body wrapper**: a smali method body passed to `--smali-body`/`--smali-file` should contain the instructions between `.method` and `.end method` (those wrapper lines are added automatically for inline bodies).
- **Labels**: branch targets use `:`-prefixed labels (e.g. `:cond_0`).
- **String constants**: `const-string v0, "hello world"`.
- **Field access**: `sget`/`sput` (static), `iget`/`iput` (instance), `sget-object`/`iput-object`, etc.
- **Method invocation**: `invoke-virtual`, `invoke-static`, `invoke-direct`, `invoke-super`, `invoke-interface`, `invoke-virtual/range`, etc.

## Signature Handling

Signatures are auto-restored on every mutating command (`patch`, `multi-patch`,
`replace-text-global`, `replace-bytes-global`, `put-entry`, `add-smali`,
`inject-smali-class`, `inject-smali-all`, `put-resource`, `put-resource-all`,
`recompile`) unless `--no-sign` is passed.

- Default: auto-extracts META-INF + v2/v3 signing block to a temp dir, restores after rebuild
- `--sig-dir <dir>`: restore signatures from an explicit directory (e.g. from `extract-sig`)
- `--no-sign`: output unsigned (no META-INF, no signing block)
- `--keep-sig`: explicit flag for the default auto-restore behavior

## Testing

Test APKs can be placed in the parent directory. `SystemUI.apk` is present at
`/home/amackpro/testing/ANDROIDAPK/SystemUI.apk`.

## Architecture

```
ApkToolKit/
├── Cargo.toml            # Package manifest (lib "apktoolkit" + bin "ApkToolKit")
├── Cargo.lock
├── build.sh              # Linux build script (CLI only)
├── build.bat             # Windows build script (CLI only)
├── .gitignore
├── src/
│   ├── lib.rs            # Library root: apk, cli, commands, error, signature, smali
│   ├── main.rs           # Binary entry point (thin CLI dispatch)
│   ├── cli.rs            # Clap CLI definition + print_version / print_usage
│   ├── error.rs          # Error types
│   ├── apk/              # APK handle for in-place editing
│   ├── smali/            # Built-in smali editing library (Smali + patcher)
│   ├── signature.rs      # META-INF signature extract/restore
│   └── commands/         # Command handlers (one file per CLI command)
├── apkscope-core/        # Sibling crate: DEX, smali, resources, rebuild, signing
```

## License

Apache-2.0