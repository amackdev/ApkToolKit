# ApkToolKit

Professional APK modding toolkit: extract, patch, rebuild, and sign APKs without full extraction.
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

### Patch a method (no signing)

```bash
# 1. Dump the method to edit
ApkToolKit view SystemUI.apk com.android.systemui.StatusBar --method onCreate --smali > onCreate.smali

# 2. Edit onCreate.smali in your editor

# 3. Patch + rebuild (unsigned, META-INF stripped)
ApkToolKit patch SystemUI.apk SystemUI_modded.apk \
    com.android.systemui.StatusBar \
    onCreate \
    --smali-file onCreate.smali \
    --no-sign
```

### Patch and restore original signatures (APKEditor-compatible workflow)

```bash
# 1. Extract original signatures
ApkToolKit extract-sig SystemUI.apk ./sig-backup/

# 2. Dump and edit the method
ApkToolKit view SystemUI.apk com.android.systemui.StatusBar --method onCreate --smali > onCreate.smali

# 3. Patch and restore original META-INF
ApkToolKit patch SystemUI.apk SystemUI_modded.apk \
    com.android.systemui.StatusBar \
    onCreate \
    --smali-file onCreate.smali \
    --sig-dir ./sig-backup/
```

### Sign with your own key

```bash
ApkToolKit patch SystemUI.apk SystemUI_signed.apk \
    com.android.systemui.StatusBar \
    onCreate \
    --smali-file onCreate.smali \
    --sign --ks platform.jks --ks-alias platform
```

## Smali Editing

ApkToolKit works directly on smali (DEX bytecode in text form). You never need to fully
decompile/recompile the APK — only the methods/classes you touch are rewritten.

The smali editing lives in the `smali::Smali` library type, which the CLI commands use:

- **view** — export a class or single method as smali
- **patch** — replace one method's body (`--smali-file` or `--smali-body`)
- **multi-patch** — patch several methods in a single rebuild pass
- **replace-text** / **replace-text-class** / **replace-text-global** — scoped sed replacement
- **insert-after** / **insert-before** — insert text at an anchor line
- **remove-lines** — remove lines matching a pattern
- **append-method** — append a new method to a class
- **add-smali** / **add-smali-all** — add new smali classes as DEX entries
- **extract-smali-class** / **extract-smali-all** — dump classes to smali files
- **inject-smali-class** / **inject-smali-all** — inject edited smali back

See the CLI help (`ApkToolKit <command> --help`) for each command's options.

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

## Other commands

- `extract-entry` / `put-entry` — single APK/JAR entry
- `extract-resource` / `extract-resource-all` / `put-resource` / `put-resource-all` — resources (binary XML decoded to text)
- `extract-libs` — native libraries (.so)
- `discover-method` / `discover-text` — find classes/methods/text in DEX
- `extract-sig` / `sig-info` — META-INF signatures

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
