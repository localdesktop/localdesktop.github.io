use crate::{task, BuildEnv, Format, Opt};
use anyhow::{Context, Result};
use apk::Target;
use std::path::{Path, PathBuf};
use std::process::Command;

// Android SDK license hashes required by AGP on first build.
//
// These are SHA-1 hashes of the license texts that `sdkmanager --licenses` writes
// automatically in GUI environments. On Termux (ARM64) the official sdkmanager binary
// is x86_64-only, so we write the files directly instead.
//
// Source: https://developer.android.com/studio/intro/update#download-with-gradle
// To refresh: run `sdkmanager --licenses` on a PC and copy the contents of
// $ANDROID_HOME/licenses/android-sdk-license and android-sdk-preview-license,
// or override via the ANDROID_SDK_LICENSE / ANDROID_SDK_PREVIEW_LICENSE env vars.
static ANDROID_SDK_LICENSE: &str =
    "24333f8a63b6825ea9c5514f83c2829b004d1fee\n\
     8933bad161af4178b1185d1a37fbf41ea5269c55\n\
     d56f5187479451eabf01fb78af6dfcb131a6481e\n";

static ANDROID_SDK_PREVIEW_LICENSE: &str = "84831b9409646a918e30573bab4c9c91346d8abd\n";

static BUILD_GRADLE: &[u8] = include_bytes!("./build.gradle");
static GRADLE_PROPERTIES: &[u8] = include_bytes!("./gradle.properties");
static SETTINGS_GRADLE: &[u8] = include_bytes!("./settings.gradle");
static IC_LAUNCHER: &[u8] = include_bytes!("./ic_launcher.xml");


fn copy_dir_contents(src: &Path, dst: &Path) -> Result<()> {
    if !src.exists() {
        return Ok(());
    }

    std::fs::create_dir_all(dst)?;
    for entry in std::fs::read_dir(src)? {
        let entry = entry?;
        let src_path = entry.path();
        let dst_path = dst.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_dir_contents(&src_path, &dst_path)?;
        } else {
            if let Some(parent) = dst_path.parent() {
                std::fs::create_dir_all(parent)?;
            }
            std::fs::copy(&src_path, &dst_path)?;
        }
    }

    Ok(())
}

fn android_source_path(package_root: &Path, rel: &str, legacy: &str) -> PathBuf {
    let canonical = package_root.join("src").join("android").join(rel);
    if canonical.exists() {
        return canonical;
    }

    let legacy = package_root.join(legacy);
    if legacy.exists() {
        legacy
    } else {
        canonical
    }
}

fn has_android_source(package_root: &Path, rel: &str, legacy: &str) -> bool {
    android_source_path(package_root, rel, legacy).exists()
}

pub fn prepare(env: &BuildEnv) -> Result<()> {
    let config = env.config().android();
    if config.wry {
        let package = config.manifest.package.as_ref().unwrap();
        let wry = env.platform_dir().join("wry");
        std::fs::create_dir_all(&wry)?;
        if !has_android_source(env.cargo().package_root(), "kotlin", "kotlin") {
            let main_activity = format!(
                r#"
                    package {}
                    class MainActivity : TauriActivity()
                "#,
                package,
            );
            std::fs::write(wry.join("MainActivity.kt"), main_activity)?;
        }
        let (package, name) = package.rsplit_once('.').unwrap();
        std::env::set_var("WRY_ANDROID_REVERSED_DOMAIN", package);
        std::env::set_var("WRY_ANDROID_APP_NAME_SNAKE_CASE", name);
        std::env::set_var("WRY_ANDROID_KOTLIN_FILES_OUT_DIR", wry);
    }
    Ok(())
}

pub fn build(env: &BuildEnv, libraries: Vec<(Target, PathBuf)>, out: &Path) -> Result<()> {
    let platform_dir = env.platform_dir();
    let gradle = platform_dir.join("gradle");
    let app = gradle.join("app");
    let main = app.join("src").join("main");
    let java = main.join("java");
    let kotlin = main.join("kotlin");
    let jnilibs = main.join("jniLibs");
    let res = main.join("res");
    let assets = main.join("assets");

    std::fs::create_dir_all(&java)?;
    std::fs::create_dir_all(&kotlin)?;
    if assets.exists() {
        std::fs::remove_dir_all(&assets)?;
    }
    std::fs::create_dir_all(&assets)?;
    std::fs::write(gradle.join("build.gradle"), BUILD_GRADLE)?;
    // On Android hosts (e.g. Termux), AGP bundles an x86_64 Linux aapt2 that cannot
    // run on ARM64. If a native aapt2 is available in PATH, override the bundled one.
    let mut gradle_props = GRADLE_PROPERTIES.to_vec();
    if cfg!(target_os = "android") {
        if let Ok(aapt2_path) = which::which("aapt2") {
            let override_line = format!(
                "\n# Termux: use native ARM64 aapt2 instead of the x86_64 binary bundled in AGP\nandroid.aapt2FromMavenOverride={}\n",
                aapt2_path.display()
            );
            gradle_props.extend_from_slice(override_line.as_bytes());
        }
        // Disable AGP's SDK component validation: the official sdkmanager is x86_64-only
        // on Android, so SDK components are pre-downloaded via android_sdkmanager instead.
        gradle_props.extend_from_slice(b"\n# Termux: skip SDK license/component validation\nandroid.sdk.channel=0\n");
        // Write local.properties with sdk.dir so Gradle can locate the Android SDK.
        // Gradle does not read ANDROID_HOME directly; it requires sdk.dir in this file.
        if let Ok(sdk_dir) = std::env::var("ANDROID_HOME") {
            std::fs::write(
                gradle.join("local.properties"),
                format!("sdk.dir={}\n", sdk_dir),
            )?;
            let licenses_dir = std::path::Path::new(&sdk_dir).join("licenses");
            let _ = std::fs::create_dir_all(&licenses_dir);
            let sdk_license = std::env::var("ANDROID_SDK_LICENSE")
                .unwrap_or_else(|_| ANDROID_SDK_LICENSE.to_string());
            let sdk_preview_license = std::env::var("ANDROID_SDK_PREVIEW_LICENSE")
                .unwrap_or_else(|_| ANDROID_SDK_PREVIEW_LICENSE.to_string());
            let _ = std::fs::write(licenses_dir.join("android-sdk-license"), sdk_license);
            let _ = std::fs::write(licenses_dir.join("android-sdk-preview-license"), sdk_preview_license);
        }
    }
    std::fs::write(gradle.join("gradle.properties"), &gradle_props)?;
    std::fs::write(gradle.join("settings.gradle"), SETTINGS_GRADLE)?;

    let config = env.config().android();
    let mut manifest = config.manifest.clone();

    let package = manifest.package.take().unwrap_or_default();
    let target_sdk = manifest.sdk.target_sdk_version.take().unwrap();
    let min_sdk = manifest.sdk.min_sdk_version.take().unwrap();
    let version_code = manifest.version_code.take().unwrap();
    let version_name = manifest.version_name.take().unwrap();

    manifest.compile_sdk_version = None;
    manifest.compile_sdk_version_codename = None;
    manifest.platform_build_version_code = None;
    manifest.platform_build_version_name = None;
    manifest.application.debuggable = None;
    if !manifest.application.services.is_empty()
        || has_android_source(env.cargo().package_root(), "java", "java")
        || has_android_source(env.cargo().package_root(), "kotlin", "kotlin")
    {
        manifest.application.has_code = Some(true);
    }

    let mut dependencies = String::new();
    for dep in &config.dependencies {
        dependencies.push_str(&format!("implementation '{}'\n", dep));
    }

    let app_build_gradle = format!(
        r#"
            plugins {{
                id 'com.android.application'
                id 'org.jetbrains.kotlin.android'
            }}
            android {{
                namespace '{package}'
                compileSdk {target_sdk}
                defaultConfig {{
                    applicationId '{package}'
                    minSdk {min_sdk}
                    targetSdk {target_sdk}
                    versionCode {version_code}
                    versionName '{version_name}'
                }}
                packagingOptions {{
                    jniLibs {{
                        useLegacyPackaging true
                    }}
                }}
                def keystoreFile = file("release-key.jks")
                if (keystoreFile.exists()) {{
                    signingConfigs {{
                        release {{
                            storeFile keystoreFile
                            storePassword System.getenv("ANDROID_KEYSTORE_PASSWORD")
                            keyAlias System.getenv("ANDROID_KEY_ALIAS")
                            keyPassword System.getenv("ANDROID_KEY_PASSWORD")
                        }}
                    }}
                }}
                buildTypes {{
                    release {{
                        if (keystoreFile.exists()) {{
                            signingConfig signingConfigs.release
                        }}
                        minifyEnabled true
                        proguardFiles getDefaultProguardFile('proguard-android-optimize.txt'), 'proguard-rules.pro'
                    }}
                }}
            }}
            dependencies {{
                {dependencies}
            }}
        "#,
        package = package,
        target_sdk = target_sdk,
        min_sdk = min_sdk,
        version_code = version_code,
        version_name = version_name,
        dependencies = dependencies,
    );

    if let Some(icon_path) = env.icon.as_ref() {
        let mut scaler = xcommon::Scaler::open(icon_path)?;
        scaler.optimize();
        let monochrome = match env.icon_monochrome.as_ref() {
            Some(path) => {
                let mut scaler = xcommon::Scaler::open(path)?;
                scaler.optimize();
                Some(scaler)
            }
            None => None,
        };
        let background = env.icon_background.as_deref().unwrap_or("#FFFFFF");
        let background_rgba = parse_hex_color(background)?;
        let anydpi = res.join("mipmap-anydpi-v26");
        std::fs::create_dir_all(&anydpi)?;
        let adaptive = std::str::from_utf8(IC_LAUNCHER)?.replace("#FFFFFF", background);
        std::fs::write(anydpi.join("ic_launcher.xml"), adaptive)?;
        let dpis = [
            ("m", 48),
            ("h", 72),
            ("xh", 96),
            ("xxh", 144),
            ("xxxh", 192),
        ];
        for (name, size) in dpis {
            let dir_name = format!("mipmap-{}dpi", name);
            let dir = res.join(dir_name);
            std::fs::create_dir_all(&dir)?;
            // Pre-API 26 devices cannot use adaptive icons (mipmap-anydpi-v26), so they get the
            // foreground flattened onto the background.
            {
                let opts = xcommon::ScalerOptsBuilder::new(size, size).build();
                let mut icon = std::fs::File::create(dir.join("ic_launcher.png"))?;
                scaler.write_on(&mut icon, opts, background_rgba)?;
            }
            // The adaptive layers are 108dp, not 48dp: rendering them at the legacy size would
            // leave Android to stretch them.
            let layer_size = size * 108 / 48;
            let opts = xcommon::ScalerOptsBuilder::new(layer_size, layer_size).build();
            {
                let mut icon = std::fs::File::create(dir.join("ic_launcher_foreground.png"))?;
                scaler.write(&mut icon, opts)?;
            }
            {
                let mut icon = std::fs::File::create(dir.join("ic_launcher_monochrome.png"))?;
                monochrome.as_ref().unwrap_or(&scaler).write(&mut icon, opts)?;
            }
        }
        manifest.application.icon = Some("@mipmap/ic_launcher".into());
    }

    std::fs::write(app.join("build.gradle"), app_build_gradle)?;
    let proguard_rules = env
        .cargo()
        .package_root()
        .join("src")
        .join("android")
        .join("proguard-rules.pro");
    if proguard_rules.exists() {
        std::fs::copy(&proguard_rules, app.join("proguard-rules.pro"))?;
    }
    std::fs::write(
        main.join("AndroidManifest.xml"),
        quick_xml::se::to_string(&manifest)?,
    )?;

    copy_dir_contents(
        &android_source_path(env.cargo().package_root(), "java", "java"),
        &java,
    )?;

    let kotlin_srcs = [
        android_source_path(env.cargo().package_root(), "kotlin", "kotlin"),
        env.platform_dir().join("wry"),
    ];
    for src in kotlin_srcs {
        copy_dir_contents(&src, &kotlin)?;
    }

    copy_dir_contents(
        &android_source_path(env.cargo().package_root(), "res", "android-res"),
        &res,
    )?;

    for (target, lib) in libraries {
        let name = lib.file_name().context("invalid path")?;
        let lib_dir = jnilibs.join(target.as_str());
        std::fs::create_dir_all(&lib_dir)?;
        std::fs::copy(&lib, lib_dir.join(name))?;
    }

    // Handle assets
    for asset in &config.assets {
        let source_path = env.cargo().package_root().join(asset.path());
        if !asset.optional() || source_path.exists() {
            let file_name = asset
                .path()
                .file_name()
                .context("Asset must have file_name component")?;
            let dest_path = assets.join(file_name);
            if let Some(parent) = dest_path.parent() {
                std::fs::create_dir_all(parent)?;
            }
            std::fs::copy(&source_path, &dest_path)?;
        }
    }

    let opt = env.target().opt();
    let format = env.target().format();
    let mut cmd = Command::new("gradle");
    cmd.current_dir(&gradle);
    cmd.arg(match format {
        Format::Aab => "bundle",
        Format::Apk => "assemble",
        _ => unreachable!(),
    });
    println!("cmd: {:?}", cmd);
    task::run(cmd, true)?;
    let output = gradle
        .join("app")
        .join("build")
        .join("outputs")
        .join(match format {
            Format::Aab => "bundle",
            Format::Apk => "apk",
            _ => unreachable!(),
        })
        .join(opt.to_string())
        .join(match (format, opt) {
            (Format::Apk, Opt::Debug) => "app-debug.apk",
            (Format::Apk, Opt::Release) => {
                if gradle.join("app").join("release-key.jks").exists() {
                    "app-release.apk"
                } else {
                    "app-release-unsigned.apk"
                }
            }
            (Format::Aab, Opt::Debug) => "app-debug.aab",
            (Format::Aab, Opt::Release) => "app-release.aab",
            _ => unreachable!(),
        });
    std::fs::copy(output, out)?;
    Ok(())
}

/// `#RRGGBB` to opaque RGBA.
fn parse_hex_color(color: &str) -> Result<[u8; 4]> {
    let hex = color.trim_start_matches('#');
    anyhow::ensure!(hex.len() == 6, "expected an icon_background like #3DDC84, got `{color}`");
    let channel = |i: usize| u8::from_str_radix(&hex[i..i + 2], 16);
    Ok([channel(0)?, channel(2)?, channel(4)?, 255])
}
