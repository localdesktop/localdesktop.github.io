//! Command line. Accepts the subset of PRoot's options Local Desktop uses, so the binary can
//! replace `libproot.so` without touching the caller:
//!
//! ```text
//! localdesktop-proot -r ROOTFS [-b HOST[:GUEST]]... [-w CWD] [-v N] [compat flags] COMMAND [ARG]...
//! ```
//!
//! Fake root with persistent owners (`--root-id`), hard links as symlinks (`--link2symlink`),
//! System V IPC (`--sysvipc`), kill on exit, hidden meta files (`-H`) and symlink sizes (`-L`) are
//! always on; their flags are accepted and ignored. `--bind=X` and `-b X` are both accepted.

use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::OsStrExt;
use std::path::{Component, Path, PathBuf};

use crate::log;

/// `HOST` seen at `GUEST` inside the rootfs. Both absolute and normalised (no `.`, `..`, `//`,
/// trailing `/`), `host` canonicalised on the host when the bind is created.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Bind {
    pub host: PathBuf,
    pub guest: PathBuf,
}

#[derive(Clone, Debug)]
pub struct Config {
    /// Host path of the guest `/`, canonical.
    pub rootfs: PathBuf,
    /// In command-line order. Later binds win when two cover the same guest path.
    pub binds: Vec<Bind>,
    /// Guest working directory of the first process. Default `/`.
    pub cwd: PathBuf,
    /// Host path of `localdesktop-proot-loader`. Default: `libproot_loader.so`-style sibling of
    /// this executable named in [`LOADER_NAMES`], or `$PROOT_LOADER`.
    pub loader: PathBuf,
    /// Writable host directory for the tracer's own files. `$PROOT_TMP_DIR`, else `/tmp`.
    pub tmp_dir: PathBuf,
    pub verbose: u8,
    /// Guest program and its arguments.
    pub command: Vec<OsString>,
}

/// File names the loader is looked up under, next to the tracer executable.
pub const LOADER_NAMES: &[&str] = &[
    "liblocaldesktop_proot_loader.so",
    "localdesktop-proot-loader",
    "libproot_loader.so",
];

/// Flags of the C PRoot whose behaviour is always on here.
const IGNORED_FLAGS: &[&str] = &[
    "-L",
    "-H",
    "-l",
    "-0",
    "--link2symlink",
    "--sysvipc",
    "--kill-on-exit",
    "--root-id",
    "--fix-low-ports",
];

/// Options that take a value, as `-o VALUE`, `--opt VALUE` or `--opt=VALUE`.
const VALUE_OPTIONS: &[(&str, &[&str])] = &[
    ("-r", &["-r", "--rootfs"]),
    ("-b", &["-b", "-m", "--bind", "--mount"]),
    ("-w", &["-w", "--pwd", "--cwd"]),
    ("-v", &["-v", "--verbose"]),
];

impl Config {
    /// Parses `std::env::args_os()` minus the program name. Errors are user-facing messages.
    pub fn from_args(args: Vec<OsString>) -> Result<Config, String> {
        let mut rootfs = None;
        let mut binds = Vec::new();
        let mut cwd = PathBuf::from("/");
        let mut verbose = std::env::var("LDPROOT_VERBOSE")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(0);
        let mut args = args.into_iter();
        let mut command = Vec::new();

        while let Some(arg) = args.next() {
            let Some(text) = arg.to_str().filter(|a| a.starts_with('-') && a.len() > 1) else {
                command.push(arg);
                break;
            };
            if text == "--" {
                break;
            }
            if IGNORED_FLAGS.contains(&text) {
                continue;
            }
            let (name, inline) = match text.split_once('=') {
                Some((n, v)) if n.starts_with("--") => (n, Some(OsString::from(v))),
                _ => (text, None),
            };
            let Some(&(option, _)) = VALUE_OPTIONS
                .iter()
                .find(|(_, names)| names.contains(&name))
            else {
                return Err(format!("unknown option '{text}'"));
            };
            let value = match inline.or_else(|| args.next()) {
                Some(v) => v,
                None => return Err(format!("option '{name}' expects a value")),
            };
            match option {
                "-r" => rootfs = Some(PathBuf::from(value)),
                "-b" => binds.push(value),
                "-w" => cwd = normalize(Path::new("/"), Path::new(&value)),
                _ => {
                    verbose = value
                        .to_str()
                        .and_then(|v| v.parse::<i32>().ok())
                        .map(|v| v.clamp(0, u8::MAX as i32) as u8)
                        .ok_or_else(|| format!("option '{name}' expects an integer"))?;
                }
            }
        }
        command.extend(args);
        if command.is_empty() {
            command.push(OsString::from("/bin/sh"));
        }

        let rootfs = rootfs.ok_or("no rootfs given (-r)")?;
        let rootfs = rootfs
            .canonicalize()
            .map_err(|e| format!("rootfs '{}': {e}", rootfs.display()))?;
        log::set_level(verbose);
        let binds = binds.iter().filter_map(|b| parse_bind(b)).collect();

        Ok(Config {
            rootfs,
            binds,
            cwd,
            loader: find_loader()?,
            tmp_dir: std::env::var_os("PROOT_TMP_DIR")
                .filter(|v| !v.is_empty())
                .map_or("/tmp".into(), PathBuf::from),
            verbose,
            command,
        })
    }
}

/// `HOST[:GUEST]`, or `None` (with a warning, like PRoot) when the host path doesn't exist.
fn parse_bind(spec: &OsStr) -> Option<Bind> {
    let bytes = spec.as_bytes();
    let (host, guest) = match bytes.iter().position(|&c| c == b':') {
        Some(i) => (
            OsStr::from_bytes(&bytes[..i]),
            OsStr::from_bytes(&bytes[i + 1..]),
        ),
        None => (spec, spec),
    };
    let host = match canonical_host(Path::new(host)) {
        Ok(h) => h,
        Err(e) => {
            log!(
                1,
                "warning: can't sanitize binding \"{}\": {e}",
                Path::new(host).display()
            );
            return None;
        }
    };
    let base = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("/"));
    Some(Bind {
        host,
        guest: normalize(&base, Path::new(guest)),
    })
}

/// The host side of a bind. `/proc/self` and `/proc/thread-self` stay unresolved: the kernel
/// resolves them in the tracee that opens the path, which is the process they must name.
fn canonical_host(host: &Path) -> std::io::Result<PathBuf> {
    let base = std::env::current_dir()?;
    let lexical = normalize(&base, host);
    let mut parts = lexical.components().skip(1);
    if parts.next() == Some(Component::Normal(OsStr::new("proc")))
        && matches!(parts.next(), Some(Component::Normal(c)) if c == "self" || c == "thread-self")
    {
        std::fs::symlink_metadata(&lexical)?;
        return Ok(lexical);
    }
    lexical.canonicalize()
}

/// `path` made absolute against `base`, with `.`, `..` and repeated or trailing `/` removed.
fn normalize(base: &Path, path: &Path) -> PathBuf {
    let mut out = PathBuf::from("/");
    let joined = base.join(path);
    for c in joined.components() {
        match c {
            Component::Normal(name) => out.push(name),
            Component::ParentDir => {
                out.pop();
            }
            Component::RootDir | Component::CurDir | Component::Prefix(_) => {}
        }
    }
    out
}

/// `$PROOT_LOADER`, else the first of [`LOADER_NAMES`] found next to this executable.
fn find_loader() -> Result<PathBuf, String> {
    if let Some(path) = std::env::var_os("PROOT_LOADER").filter(|v| !v.is_empty()) {
        return Ok(PathBuf::from(path));
    }
    let exe = std::fs::read_link("/proc/self/exe")
        .map_err(|e| format!("can't find own executable: {e}"))?;
    let dir = exe.parent().unwrap_or(Path::new("/"));
    LOADER_NAMES
        .iter()
        .map(|name| dir.join(name))
        .find(|p| p.is_file())
        .ok_or_else(|| {
            format!(
                "no loader found next to {} (set PROOT_LOADER)",
                exe.display()
            )
        })
}
