//! CLI definitions using clap.

use clap::{Parser, ValueEnum};

/// Global output options.
#[allow(dead_code)]
pub struct GlobalOpts {
    pub json: bool,
    pub quiet: bool,
    pub output: Option<String>,
}

#[derive(Parser, Debug)]
#[command(
    name = "ApkToolKit",
    about = "APK modding toolkit: extract, patch, rebuild, sign — no extraction required",
    long_about = "ApkToolKit modifies APKs in place. Patch individual smali methods without extracting the whole APK."
)]
pub struct Cli {
    #[command(subcommand)]
    pub command: Option<Commands>,

    /// Emit JSON where supported.
    #[arg(long, global = true)]
    pub json: bool,

    /// Suppress progress lines on stderr.
    #[arg(short = 'q', long, global = true)]
    pub quiet: bool,

    /// Write output to file instead of stdout.
    #[arg(short = 'o', long = "output", id = "global_output", global = true)]
    pub output: Option<String>,

    /// Print version.
    #[arg(short = 'V', long = "version")]
    pub version: bool,
}

#[derive(clap::Subcommand, Debug)]
pub enum Commands {
    /// Decompile an APK/JAR to a directory: smali/ classes per DEX file
    /// (smali/, smali2/, smali3/ …), decoded resources under res/ and
    /// AndroidManifest.xml, raw entries under original/.
    #[command(name = "decompile")]
    Decompile {
        /// Input APK or JAR file.
        input: String,

        /// Output directory for the decompiled APK.
        output_dir: String,

        /// Skip smali extraction, only dump raw resources and entries.
        #[arg(long)]
        no_smali: bool,

        /// Overwrite output directory if it exists.
        #[arg(long)]
        force: bool,
    },

    /// Recompile a decompiled directory back into an APK/JAR.
    #[command(name = "recompile")]
    Recompile {
        /// Input decompiled directory.
        input_dir: String,

        /// Output APK or JAR file.
        output: String,

        /// Restore signatures from this directory instead of signing.
        #[arg(long)]
        sig_dir: Option<String>,

        /// Do not sign (output will be unsigned).
        #[arg(long)]
        no_sign: bool,
    },

    /// Inspect an APK: package, classes, signatures, META-INF info.
    #[command(name = "open")]
    Open {
        /// APK file to inspect.
        apk: String,
    },

    /// View a class or method as smali or Java.
    #[command(name = "view")]
    View {
        /// APK file.
        apk: String,

        /// Class name (e.g. com.android.systemui.StatusBar).
        class: String,

        /// Optional method name (e.g. onCreate).
        #[arg(long)]
        method: Option<String>,

        /// Output format: smali (default) or java.
        #[arg(long, default_value = "smali")]
        format: String,
    },

    /// Patch smali code in an APK/JAR. Use `-p`/`--patch-type` to pick the
    /// modification (method, replace-text, insert-after, ...).
    #[command(name = "patch")]
    Patch {
        /// Input APK or JAR file.
        input: String,

        /// Output APK or JAR file.
        output: String,

        /// Type of patch to apply.
        #[arg(short = 'p', long = "patch-type", value_enum, default_value = "method")]
        patch_type: PatchType,

        /// Class name (e.g. com.android.systemui.StatusBar).
        #[arg(long)]
        class: Option<String>,

        /// Method name (e.g. onCreate).
        #[arg(long)]
        method: Option<String>,

        /// Path to the new smali method body file. Use "-" to read from stdin.
        #[arg(long)]
        smali_file: Option<String>,

        /// Inline smali method body (alternative to --smali-file).
        #[arg(long)]
        smali_body: Option<String>,

        /// Text to replace.
        #[arg(long)]
        old: Option<String>,

        /// Replacement text.
        #[arg(long)]
        new: Option<String>,

        /// Anchor line (text to search for; text is inserted after it).
        #[arg(long)]
        anchor: Option<String>,

        /// Text to insert.
        #[arg(long)]
        text: Option<String>,

        /// Pattern to match (lines containing this are removed).
        #[arg(long)]
        pattern: Option<String>,

        /// Full `.method ...` declaration line for the new method.
        #[arg(long)]
        method_decl: Option<String>,

        /// Restore signatures from this directory instead of signing.
        #[arg(long)]
        sig_dir: Option<String>,

        /// Do not sign (output will be unsigned).
        #[arg(long)]
        no_sign: bool,
    },

    /// Extract META-INF signatures from an APK to a directory.
    #[command(name = "extract-sig")]
    ExtractSig {
        /// APK file.
        apk: String,

        /// Output directory for signatures.
        output_dir: String,
    },

    /// Rewrite an APK with stored entries aligned like zipalign (4 bytes; native libraries 4096). Signatures are dropped: `sign` next.
    Align {
        /// Input APK.
        input: String,
        /// Output APK.
        output: String,
    },

    /// Sign an APK with v2 + v3 (and with --v1, v1) signatures. Key: --key/--cert (PKCS#8 + X.509), or --keystore (JKS/PKCS#12), or
    /// with neither, a default key created once in your config directory. Passwords: text, `env:NAME`, `file:PATH`.
    Sign {
        /// Input APK (existing signatures are replaced).
        input: String,
        /// Output APK.
        output: String,
        /// PKCS#8 private key (PEM or DER); needs --cert.
        #[arg(long)]
        key: Option<String>,
        /// X.509 certificate (PEM or DER); needs --key.
        #[arg(long)]
        cert: Option<String>,
        /// JKS or PKCS#12 keystore.
        #[arg(long)]
        keystore: Option<String>,
        /// Keystore password (text, env:NAME or file:PATH).
        #[arg(long = "ks-pass")]
        ks_pass: Option<String>,
        /// Key password if different from the keystore's.
        #[arg(long = "key-pass")]
        key_pass: Option<String>,
        /// Key alias (default: the only key).
        #[arg(long)]
        alias: Option<String>,
        /// Also write a v1 (JAR) signature, for Android 5-6.
        #[arg(long)]
        v1: bool,
    },

    /// Convert one module of an Android App Bundle (.aab) into an APK: the manifest, every compiled XML and the resource table are
    /// converted from protobuf to the binary formats Android installs; dex, assets, lib and root files are laid out as in an APK.
    /// The result is unsigned (run `sign`). Only the one module is converted: the base by default.
    #[command(name = "aab-to-apk")]
    AabToApk {
        /// The .aab file.
        input: String,
        /// Output APK.
        output: String,
        /// Module to convert.
        #[arg(long, default_value = "base")]
        module: String,
    },

    /// Merge a split APK set (.apks/.xapk/.apkm/.zip bundle, or a directory of .apk files) into one APK: config splits' native
    /// libraries, assets and resources are folded into the base, feature splits' code is appended, and the split-required flags are
    /// removed from the manifest. The result is unsigned; use `verify` on it, then sign.
    #[command(name = "merge-splits")]
    MergeSplits {
        /// Bundle file or directory holding the base APK and its splits.
        input: String,
        /// Output APK.
        output: String,
    },

    /// Check an APK is structurally sound: ZIP CRCs, DEX checksums, DEX/native-library alignment, signature schemes.
    /// Exits non-zero if any check fails; use the global --json for machine-readable output.
    Verify {
        /// APK file.
        apk: String,
    },

    /// Show META-INF signature info.
    #[command(name = "sig-info")]
    SigInfo {
        /// APK file.
        apk: String,
    },

    /// Patch multiple methods/classes at once (multi-smali editing).
    /// Spec format: Class#method[:TYPE]=payload
    ///   TYPE: method (default), replace-text, insert-after, insert-before,
    ///   remove-lines, append-method, replace-text-class, replace-text-global
    ///   For replace-text-global, omit class/method: :replace-text-global=old=new
    ///   Two-payload types use '|': old|new, anchor|text, decl|body
    #[command(name = "multi-patch")]
    MultiPatch {
        /// Input APK or JAR file.
        input: String,

        /// Output APK or JAR file.
        output: String,

        /// Patch specification: Class#method=smali_file (repeatable).
        #[arg(long, num_args(1))]
        patch: Vec<String>,

        /// Inline patch: Class#method=smali_body (repeatable).
        #[arg(long, num_args(1))]
        patch_body: Vec<String>,

        /// Restore signatures from this directory.
        #[arg(long)]
        sig_dir: Option<String>,

        /// Do not sign (output will be unsigned).
        #[arg(long)]
        no_sign: bool,
    },

    /// Discover which class contains a given method name in an APK/JAR.
    #[command(name = "discover-method")]
    DiscoverMethod {
        /// Input APK or JAR file.
        input: String,

        /// Method name to search for (e.g. isBuildConsistent).
        method: String,
    },

    /// Discover which classes contain a given text string in an APK/JAR.
    /// Searches raw DEX bytes without full smali parse — fast for large JARs.
    #[command(name = "discover-text")]
    DiscoverText {
        /// Input APK or JAR file.
        input: String,

        /// Text to search for (e.g. 0x1fa265a).
        text: String,
    },

    /// Raw byte find/replace across all DEX entries (fast, no smali parsing).
    /// Accepts `0x`-prefixed hex constants (e.g. "0x1fa265a"), raw hex, or UTF-8 text.
    /// Old and new must decode to the same byte length.
    #[command(name = "replace-bytes-global")]
    ReplaceBytesGlobal {
        /// Input APK or JAR file.
        input: String,

        /// Output APK or JAR file.
        output: String,

        /// Old byte sequence (0x-hex, raw hex, or UTF-8 text, e.g. "0x1fa265a").
        old_hex: String,

        /// New byte sequence (same byte length as old_hex).
        new_hex: String,

        /// Restore signatures from this directory instead of signing.
        #[arg(long)]
        sig_dir: Option<String>,

        /// Do not sign (output will be unsigned).
        #[arg(long)]
        no_sign: bool,
    },

    /// Extract a single entry from an APK/JAR to a file.
    #[command(name = "extract-entry")]
    ExtractEntry {
        /// Input APK or JAR file.
        input: String,

        /// Entry name inside the archive (e.g. resources.arsc).
        entry: String,

        /// Output file path.
        output: String,
    },

    /// Put/replace a single entry in an APK/JAR from a file.
    #[command(name = "put-entry")]
    PutEntry {
        /// Input APK or JAR file.
        input: String,

        /// Output APK or JAR file.
        output: String,

        /// Entry name inside the archive (e.g. resources.arsc).
        entry: String,

        /// Input file path.
        input_file: String,

        /// Restore signatures from this directory instead of signing.
        #[arg(long)]
        sig_dir: Option<String>,

        /// Do not sign (output will be unsigned).
        #[arg(long)]
        no_sign: bool,
    },

    /// Add a smali class source file as a new DEX class in the APK/JAR.
    #[command(name = "add-smali")]
    AddSmali {
        /// Input APK or JAR file.
        input: String,

        /// Output APK or JAR file.
        output: String,

        /// Path to the smali source file.
        smali_file: String,

        /// Restore signatures from this directory instead of signing.
        #[arg(long)]
        sig_dir: Option<String>,

        /// Do not sign (output will be unsigned).
        #[arg(long)]
        no_sign: bool,
    },

    /// Add all smali files from a directory or zip as new DEX classes in one pass.
    #[command(name = "add-smali-all")]
    AddSmaliAll {
        /// Input APK or JAR file.
        input: String,

        /// Output APK or JAR file.
        output: String,

        /// Directory or .zip file containing .smali files (searched recursively).
        smali_path: String,

        /// Restore signatures from this directory instead of signing.
        #[arg(long)]
        sig_dir: Option<String>,

        /// Do not sign (output will be unsigned).
        #[arg(long)]
        no_sign: bool,
    },

    /// Extract all classes from an APK/JAR as smali files into a directory.
    #[command(name = "extract-smali-all")]
    ExtractSmaliAll {
        /// Input APK or JAR file.
        input: String,

        /// Output directory for smali files.
        output_dir: String,
    },

    /// Inject all smali files from a directory back into an APK/JAR.
    #[command(name = "inject-smali-all")]
    InjectSmaliAll {
        /// Input APK or JAR file.
        input: String,

        /// Output APK or JAR file.
        output: String,

        /// Directory containing smali files to inject.
        smali_dir: String,

        /// Restore signatures from this directory instead of signing.
        #[arg(long)]
        sig_dir: Option<String>,

        /// Do not sign (output will be unsigned).
        #[arg(long)]
        no_sign: bool,
    },

    /// Extract one class as smali from an APK/JAR.
    #[command(name = "extract-smali-class")]
    ExtractSmaliClass {
        /// Input APK or JAR file.
        input: String,

        /// Class name (e.g. android.security.KeyStore2).
        class: String,

        /// Output smali file path.
        output: String,
    },

    /// Inject one modified smali class back into an APK/JAR.
    #[command(name = "inject-smali-class")]
    InjectSmaliClass {
        /// Input APK or JAR file.
        input: String,

        /// Output APK or JAR file.
        output: String,

        /// Class name (e.g. android.security.KeyStore2).
        class: String,

        /// Input smali file path.
        smali_file: String,

        /// Restore signatures from this directory instead of signing.
        #[arg(long)]
        sig_dir: Option<String>,

        /// Do not sign (output will be unsigned).
        #[arg(long)]
        no_sign: bool,
    },

    /// Extract all resources matching a pattern from an APK/JAR.
    /// Example: `extract-resource SystemUI.apk bools ./out/`
    /// extracts res/values/bools.xml, res/values-night/bools.xml, etc.
    #[command(name = "extract-resource", alias = "extract-resource-all")]
    ExtractResource {
        /// Input APK or JAR file.
        input: String,

        /// Pattern to match in resource paths (e.g. "bools" matches
        /// res/values/bools.xml, res/values-night/bools.xml, etc.).
        pattern: String,

        /// Output directory for extracted resources.
        output_dir: String,
    },

    /// Put/replace a resource file (e.g. res/values/bools.xml) in an APK/JAR.
    #[command(name = "put-resource")]
    PutResource {
        /// Input APK or JAR file.
        input: String,

        /// Output APK or JAR file.
        output: String,

        /// Resource path inside the APK (e.g. res/values/bools.xml).
        resource: String,

        /// Input file path.
        input_file: String,

        /// Restore signatures from this directory instead of signing.
        #[arg(long)]
        sig_dir: Option<String>,

        /// Do not sign (output will be unsigned).
        #[arg(long)]
        no_sign: bool,
    },

    /// Put all resources from a directory back into an APK/JAR.
    /// Does a single rebuild for all resources (efficient for bulk operations).
    #[command(name = "put-resource-all")]
    PutResourceAll {
        /// Input APK or JAR file.
        input: String,

        /// Output APK or JAR file.
        output: String,

        /// Directory containing resources to put back.
        input_dir: String,

        /// Restore signatures from this directory instead of signing.
        #[arg(long)]
        sig_dir: Option<String>,

        /// Do not sign (output will be unsigned).
        #[arg(long)]
        no_sign: bool,
    },

    /// Extract native libraries (.so) from an APK/JAR to a directory.
    /// Maps arch dirs: arm64-v8a→arm64, armeabi-v7a→arm, x86_64→x64, x86→x86.
    #[command(name = "extract-libs")]
    ExtractLibs {
        /// Input APK or JAR file.
        input: String,

        /// Output directory for extracted libraries.
        output_dir: String,
    },

}

/// The kind of smali modification to apply with `patch -p <TYPE>`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub enum PatchType {
    /// Replace a method's body (default).
    Method,
    /// Replace text inside a method body (scoped sed).
    ReplaceText,
    /// Insert text after an anchor line in a method.
    InsertAfter,
    /// Insert text before an anchor line in a method.
    InsertBefore,
    /// Remove all lines matching a pattern inside a method.
    RemoveLines,
    /// Append a new method to a class.
    AppendMethod,
    /// Replace text in all methods of a specific class.
    ReplaceTextClass,
    /// Replace text in all methods of all classes (global scoped sed).
    ReplaceTextGlobal,
}

pub fn print_version() {
    println!("ApkToolKit 1.0.0");
}

pub fn print_usage() {
    println!("ApkToolKit 1.0.0 - APK modding toolkit");
    println!("Usage: ApkToolKit <command> [options]");
    println!();
    println!("Commands:");
    println!("  decompile      Decompile an APK/JAR to a directory (smaliN/ per DEX + resources)");
    println!("                 Auto-extracts signatures (META-INF + v2/v3 block) to original/signatures/");
    println!("  recompile      Recompile a decompiled directory back into an APK/JAR");
    println!("                 Restores signatures by default (--no-sign to skip)");
    println!("  open           Inspect an APK");
    println!("  view           View a class or method as smali/Java");
    println!("  patch          Patch smali code (use -p/--patch-type to pick type)");
    println!("  multi-patch    Patch many methods at once (Class#method[:TYPE]=payload)");
    println!("  replace-bytes-global  Raw byte find/replace across all DEX entries");
    println!("  extract-entry  Extract a single entry from an APK/JAR");
    println!("  put-entry      Put/replace a single entry in an APK/JAR");
    println!("  add-smali      Add a smali class source as a new DEX class");
    println!("  extract-smali-all  Extract all classes as smali files to a directory");
    println!("  inject-smali-all  Inject smali files from a directory back into APK/JAR");
    println!("  extract-smali-class  Extract one class as smali from APK/JAR");
    println!("  inject-smali-class  Inject one modified smali class back into APK/JAR");
    println!("  extract-resource     Extract all resources matching a pattern to a directory");
    println!("  put-resource         Put/replace a resource file (e.g. res/values/bools.xml)");
    println!("  put-resource-all     Put all resources from a directory back into APK/JAR");
    println!("  discover-method  Find which class contains a method");
    println!("  extract-sig    Extract META-INF signatures");
    println!("  sig-info       Show signature info");
}
