//! `cargo apk`: builds the Local Desktop APK (or AAB) with nothing but cargo, the NDK and this
//! crate. Run `cargo apk --help`.

mod config;
mod dex;
mod native;
mod pack;
mod res;
mod sdk;

use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{bail, Context, Result};

use config::Project;
use pack::{Data, Entry, KeySource, SigningKey};

const USAGE: &str = "\
Build the Android app.

Usage: cargo apk [build|run] [OPTIONS]
       cargo apk dex
       cargo apk gen-framework <aapt2-dump.txt>

Commands:
  build          Build the APK (default)
  run            Build, install with adb and start the app
  dex            Recompile the Java sources into the committed classes.dex
  gen-framework  Regenerate the framework resource table from `aapt2 dump resources android.jar`

Options:
  -r, --release            Build with the release profile
      --[no-]debuggable    Mark the app debuggable (run-as, lldb); default: on unless --release
      --aab                Build an Android App Bundle instead of an APK
      --features <F>       Cargo features of the app
      --keystore <PATH>    Sign with this PKCS#12 or JKS keystore (passwords from
                           ANDROID_KEYSTORE_PASSWORD, ANDROID_KEY_PASSWORD, alias from
                           ANDROID_KEY_ALIAS)
      --pem <PATH>         Sign with a PEM private key and certificate
  -o, --out <PATH>         Where to write the package
  -h, --help               Print this help

Without --keystore or --pem the package is signed with ~/.android/debug.keystore, or with the
public debug key when there is none.";

#[derive(Default)]
struct Args {
    command: String,
    release: bool,
    debuggable: Option<bool>,
    aab: bool,
    features: Option<String>,
    keystore: Option<PathBuf>,
    pem: Option<PathBuf>,
    out: Option<PathBuf>,
    positional: Vec<String>,
}

fn parse_args() -> Result<Args> {
    let mut a = Args { command: "build".into(), ..Default::default() };
    let mut it = std::env::args().skip(1).peekable();
    if let Some(c) = it.next_if(|c| !c.starts_with('-')) {
        a.command = c;
    }
    while let Some(arg) = it.next() {
        let (flag, inline) = match arg.split_once('=') {
            Some((f, v)) if f.starts_with("--") => (f.to_string(), Some(v.to_string())),
            _ => (arg.clone(), None),
        };
        let mut value = || inline.clone().or_else(|| it.next()).with_context(|| format!("{flag} needs a value"));
        match flag.as_str() {
            "-r" | "--release" => a.release = true,
            "--aab" => a.aab = true,
            "--debuggable" => a.debuggable = Some(true),
            "--no-debuggable" => a.debuggable = Some(false),
            "--features" | "-F" => a.features = Some(value()?),
            "--keystore" => a.keystore = Some(value()?.into()),
            "--pem" => a.pem = Some(value()?.into()),
            "-o" | "--out" => a.out = Some(value()?.into()),
            "-h" | "--help" => {
                println!("{USAGE}");
                std::process::exit(0);
            }
            f if f.starts_with('-') => bail!("unknown option {f}\n\n{USAGE}"),
            _ => a.positional.push(arg),
        }
    }
    Ok(a)
}

fn main() {
    if let Err(e) = run() {
        eprintln!("error: {e:#}");
        std::process::exit(1);
    }
}

fn run() -> Result<()> {
    let args = parse_args()?;
    match args.command.as_str() {
        "build" => {
            build(&args)?;
        }
        "run" => {
            let project = Project::load()?;
            let out = build(&args)?;
            install_and_start(&project, &out)?;
        }
        "dex" => {
            let project = Project::load()?;
            dex::compile(&project)?;
        }
        "gen-framework" => {
            let [dump] = args.positional.as_slice() else { bail!("usage: cargo apk gen-framework <aapt2-dump.txt>") };
            let text = std::fs::read_to_string(dump).with_context(|| format!("reading {dump}"))?;
            let out = config::root().join("apk/src/res/framework.txt");
            std::fs::write(&out, res::gen_framework(&text)?)?;
            println!("wrote {}", out.display());
        }
        c => bail!("unknown command {c}\n\n{USAGE}"),
    }
    Ok(())
}

fn step(what: &str) {
    eprintln!("\x1b[1;32m{what:>12}\x1b[0m");
}

fn build(args: &Args) -> Result<PathBuf> {
    let project = Project::load()?;
    let profile = if args.release { "release" } else { "debug" };
    let abi = native::Abi::ARM64;

    dex::ensure_fresh(&project)?;

    step("Compiling");
    let toolchain = native::Toolchain::find(&project)?;
    let app_lib = toolchain.build_app(&project, abi, args.release, args.features.as_deref())?;
    let mut libs = vec![(format!("lib{}.so", project.lib_name), app_lib)];
    for (name, path) in toolchain.build_bins(&project, abi)? {
        libs.push((name, path));
    }
    for path in project.prebuilt_libs(abi)? {
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        if libs.iter().any(|(n, _)| *n == name) {
            bail!("{} would replace a library the build produces", path.display());
        }
        libs.push((name, path));
    }

    step("Packaging");
    let compiled = res::compile(
        &std::fs::read_to_string(&project.manifest).with_context(|| format!("reading {}", project.manifest.display()))?,
        &project.res,
        &res::ManifestInfo {
            version_code: project.version_code()?,
            version_name: project.version.clone(),
            debuggable: args.debuggable.unwrap_or(!args.release),
        },
    )?;
    let key = SigningKey::load(&key_source(args))?;
    let out = args.out.clone().unwrap_or_else(|| {
        project.target_dir.join("apk").join(profile).join(format!("{}.{}", project.name, if args.aab { "aab" } else { "apk" }))
    });
    std::fs::create_dir_all(out.parent().unwrap())?;

    let prefix = if args.aab { "base/" } else { "" };
    let mut entries = Vec::new();
    let mut add = |name: String, data: Data, compress: bool, align: u16| {
        entries.push(Entry { name: format!("{prefix}{name}"), data, compress, align })
    };
    if args.aab {
        add("manifest/AndroidManifest.xml".into(), Data::Bytes(compiled.manifest_pb), true, 0);
        add("resources.pb".into(), Data::Bytes(compiled.resources_pb), true, 0);
        add("dex/classes.dex".into(), Data::File(project.dex.clone()), true, 0);
        for (name, data) in compiled.files_pb {
            add(name, Data::Bytes(data), true, 0);
        }
    } else {
        add("AndroidManifest.xml".into(), Data::Bytes(compiled.manifest), true, 0);
        add("classes.dex".into(), Data::File(project.dex.clone()), true, 0);
        add("resources.arsc".into(), Data::Bytes(compiled.arsc), false, 4);
        for (name, data) in compiled.files {
            add(name, Data::Bytes(data), true, 0);
        }
    }
    for (name, path) in project.assets()? {
        let compress = !config::is_compressed(&name);
        add(format!("assets/{name}"), Data::File(path), compress, if compress { 0 } else { 4 });
    }
    for (name, path) in libs {
        add(format!("lib/{}/{name}", abi.name), Data::File(path), true, 0);
    }
    if args.aab {
        add("native.pb".into(), Data::Bytes(res::native_pb(&[abi.name])), true, 0);
        entries.push(Entry { name: "BundleConfig.pb".into(), data: Data::Bytes(res::bundle_config_pb()), compress: true, align: 0 });
        pack::write_aab(&out, entries, Some(&key))?;
    } else {
        pack::write_apk(&out, entries, &key)?;
    }
    step("Finished");
    println!("{}", out.display());
    Ok(out)
}

fn key_source(args: &Args) -> KeySource {
    let env = |k: &str| std::env::var(k).ok().filter(|v| !v.is_empty());
    if let Some(path) = &args.keystore {
        KeySource::Keystore {
            path: path.clone(),
            store_password: env("ANDROID_KEYSTORE_PASSWORD").unwrap_or_default(),
            alias: env("ANDROID_KEY_ALIAS"),
            key_password: env("ANDROID_KEY_PASSWORD"),
        }
    } else if let Some(path) = &args.pem {
        KeySource::Pem(path.clone())
    } else {
        KeySource::Debug
    }
}

fn install_and_start(project: &Project, apk: &Path) -> Result<()> {
    if apk.extension().is_some_and(|e| e == "aab") {
        bail!("`cargo apk run` installs APKs; drop --aab");
    }
    let adb = sdk::tool("platform-tools", "adb");
    step("Installing");
    let out = Command::new(&adb).arg("install").arg("-r").arg(apk).output().with_context(|| format!("running {}", adb.display()))?;
    let text = String::from_utf8_lossy(&out.stdout).into_owned() + &String::from_utf8_lossy(&out.stderr);
    if !out.status.success() || text.contains("Failure") {
        if text.contains("INSTALL_FAILED_UPDATE_INCOMPATIBLE") {
            bail!(
                "the installed app is signed with a different key. Uninstalling it would delete its Linux \
                 system, so sign with the key it was installed with (--keystore or --pem) instead.\n{text}"
            );
        }
        bail!("adb install failed:\n{text}");
    }
    step("Starting");
    let status = Command::new(&adb)
        .args(["shell", "am", "start", "-n"])
        .arg(format!("{}/android.app.NativeActivity", project.package))
        .status()?;
    if !status.success() {
        bail!("adb shell am start failed");
    }
    Ok(())
}
