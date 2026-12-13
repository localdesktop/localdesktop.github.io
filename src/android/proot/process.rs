use crate::android::utils::application_context::get_application_context;
use crate::core::config;
use std::ffi::CString;
use std::fs;
use std::io::{BufRead, BufReader, Read};
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::{Command, Output, Stdio};
use std::sync::Arc;
use winit::platform::android::activity::AndroidApp;

pub type Log = Arc<dyn Fn(String) + Send + Sync>;

const SUPPORT_CHECK_BINARY: &str = "ld-linux-aarch64.so.1";

/// Runs a shell command inside the Arch Linux PRoot environment.
///
/// - `command`: The shell command to execute (passed to `sh -c`).
/// - `user`: The user to run as. Defaults to `"root"` when `None`.
/// - `log`: Optional stdout line callback. When set, stdout is streamed line-by-line
///   to the callback. When `None`, stdout/stderr are captured.
pub struct ArchProcess {
    pub command: String,
    pub user: Option<String>,
    pub log: Option<Log>,
}

impl ArchProcess {
    fn ensure_support_probe_rootfs(android_app: &AndroidApp) -> Option<()> {
        let context = get_application_context();
        let probe_exec = context.data_dir.join(SUPPORT_CHECK_BINARY);

        let asset_name = CString::new(SUPPORT_CHECK_BINARY).ok()?;
        let mut asset = android_app.asset_manager().open(&asset_name)?;

        let mut bytes = Vec::with_capacity(asset.length());
        asset.read_to_end(&mut bytes).ok()?;
        fs::write(&probe_exec, bytes).ok()?;
        fs::set_permissions(&probe_exec, fs::Permissions::from_mode(0o755)).ok()?;

        Some(())
    }

    fn try_proot_probe(rootfs: &Path, guest_program: &str, args: &[&str]) -> bool {
        let context = get_application_context();
        let proot_loader = context
            .native_library_dir
            .join("liblocaldesktop_proot_loader.so");

        let mut process = Command::new(context.native_library_dir.join("liblocaldesktop_proot.so"));
        process
            .env("PROOT_LOADER", &proot_loader)
            .env("PROOT_TMP_DIR", &context.data_dir);

        process
            .arg("-r")
            .arg(rootfs)
            .arg("-w")
            .arg("/")
            .arg(guest_program)
            .args(args)
            .output()
            .map(|o| {
                log::info!(
                    "try_proot_probe rootfs={}, program={}, status={:?}, stdout: {}, stderr: {}",
                    rootfs.display(),
                    guest_program,
                    o.status.code(),
                    String::from_utf8_lossy(&o.stdout),
                    String::from_utf8_lossy(&o.stderr)
                );
                o.status.success()
            })
            .unwrap_or_else(|e| {
                log::info!(
                    "try_proot_probe rootfs={}, program={} error: {}",
                    rootfs.display(),
                    guest_program,
                    e
                );
                false
            })
    }

    pub fn is_supported(android_app: &AndroidApp) -> bool {
        let context = get_application_context();
        let supported = if Self::ensure_support_probe_rootfs(android_app).is_some() {
            Self::try_proot_probe(
                &context.data_dir,
                &format!("/{}", SUPPORT_CHECK_BINARY),
                &["--help"],
            )
        } else {
            log::info!("Support probe asset missing or could not be extracted");
            false
        };

        if !supported {
            log::error!("⚡️ Device Unsupported");
        }
        supported
    }

    pub fn run(self) -> Output {
        let context = get_application_context();
        let user = self.user.as_deref().unwrap_or("root");

        let mut process = Command::new(context.native_library_dir.join("liblocaldesktop_proot.so"));
        process
            .env(
                "PROOT_LOADER",
                context
                    .native_library_dir
                    .join("liblocaldesktop_proot_loader.so"),
            )
            .env("PROOT_TMP_DIR", context.data_dir);

        process
            .arg("-r")
            .arg(config::arch_fs_root())
            .arg("-L")
            .arg("--link2symlink")
            .arg("--sysvipc")
            .arg("--kill-on-exit")
            .arg("--root-id")
            // --root-id keeps fake owners and modes in `.proot-meta-file.*` files next to each
            // file. -H hides them from directory listings, or makepkg packs them and fails.
            .arg("-H")
            .arg("--bind=/dev")
            .arg("--bind=/proc")
            .arg("--bind=/sys")
            .arg(format!("--bind={}/tmp:/dev/shm", config::arch_fs_root()))
            // /dev/pts and /dev/ptmx are already covered by --bind=/dev above.
            // The explicit sub-binds added in commit 61d9079 were redundant and caused
            // proot to double-translate PTY ioctls (TIOCGPTN/TIOCSPTLCK/TIOCSWINSZ),
            // breaking terminal initialisation and keyboard arrow keys inside QTerminal.
            // We only need /dev/tty explicitly for processes that open it by path.
            .arg("--bind=/dev/tty:/dev/tty");

        if context.permission_all_files_access {
            process
                .arg("--bind=/sdcard:/android")
                .arg("--bind=/sdcard:/root/Android");
        }

        process
            .arg("--bind=/dev/urandom:/dev/random")
            .arg("--bind=/proc/self/fd:/dev/fd")
            .arg("--bind=/proc/self/fd/0:/dev/stdin")
            .arg("--bind=/proc/self/fd/1:/dev/stdout")
            .arg("--bind=/proc/self/fd/2:/dev/stderr")
            .arg(format!("--bind={}/proc/.loadavg:/proc/loadavg", config::arch_fs_root()))
            .arg(format!("--bind={}/proc/.stat:/proc/stat", config::arch_fs_root()))
            .arg(format!("--bind={}/proc/.uptime:/proc/uptime", config::arch_fs_root()))
            .arg(format!("--bind={}/proc/.version:/proc/version", config::arch_fs_root()))
            .arg(format!("--bind={}/proc/.vmstat:/proc/vmstat", config::arch_fs_root()))
            .arg(format!("--bind={}/proc/.pci_devices:/proc/bus/pci/devices", config::arch_fs_root()))
            .arg(format!("--bind={}/proc/.sysctl_entry_cap_last_cap:/proc/sys/kernel/cap_last_cap", config::arch_fs_root()))
            .arg(format!("--bind={}/proc/.sysctl_inotify_max_user_watches:/proc/sys/fs/inotify/max_user_watches", config::arch_fs_root()))
            .arg(format!("--bind={}/sys/.empty:/sys/fs/selinux", config::arch_fs_root()));

        // env vars
        process.arg("/usr/bin/env").arg("-i");
        if user == "root" {
            process.arg("HOME=/root");
        } else {
            process.arg(format!("HOME=/home/{}", user));
        }
        process
            .arg("LANG=C.UTF-8")
            .arg("TERM=xterm-256color")
            .arg("PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin:/usr/local/games:/usr/games:/system/bin:/system/xbin")
            .arg("TMPDIR=/tmp")
            .arg(format!("USER={}", user))
            .arg(format!("LOGNAME={}", user))
            // Android SELinux blocks open("/proc/self/fd/N", O_RDONLY) on memfd, so Firefox's
            // parent falls back to /dev/shm while content processes skip that probe and check
            // memfd seals (F_GET_SEALS), crashing every tab since Mozilla Bug 2045119.
            .arg("MOZ_SHM_NO_SEALS=1");

        // user shell
        if user == "root" {
            process.arg("sh");
        } else {
            process
                .arg("runuser")
                .arg("--pty")
                .arg("-u")
                .arg(user)
                .arg("--")
                .arg("sh");
        }

        process.arg("-c").arg(&self.command);

        if let Some(log) = self.log {
            let mut child = process
                .stdout(Stdio::piped())
                .stderr(Stdio::inherit())
                .spawn()
                .expect("Failed to run command");

            let reader = BufReader::new(child.stdout.take().unwrap());
            for line in reader.split(b'\n') {
                let Ok(line) = line else { break };
                log(String::from_utf8_lossy(&line).trim_end_matches('\r').to_string());
            }

            child
                .wait_with_output()
                .expect("Failed to wait for command")
        } else {
            process.output().expect("Failed to run command")
        }
    }
}
