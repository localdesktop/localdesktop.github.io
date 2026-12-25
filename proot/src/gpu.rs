//! The GPU of Snapdragon phones, for Mesa's drivers of Linux's `msm` driver.
//!
//! A bind of `/dev/kgsl-3d0` to somewhere in `/dev/dri` makes it a DRM device: [`crate::fast::msm`]
//! answers what Mesa asks it. To find it, libdrm looks up the number the device has, which differs
//! between phones, in `/sys/dev/char`, and its name in `/dev/dri`. As its minor is 0, that has to
//! be `renderD0`.

use std::fs::{create_dir_all, metadata, write};
use std::io::Result;
use std::os::unix::fs::{symlink, MetadataExt};
use std::path::Path;

use crate::config::{Bind, Config};
use crate::error;

const DEVICE: &str = "/dev/kgsl-3d0";
const NODES: &str = "/dev/dri";

fn is_gpu(bind: &Bind) -> bool {
    bind.host == Path::new(DEVICE) && bind.guest.starts_with(NODES)
}

/// Whether the guest has it.
pub fn is_bound(cfg: &Config) -> bool {
    cfg.binds.iter().any(is_gpu)
}

/// Binds all that belongs to it, if it is bound.
pub fn init(cfg: &mut Config) {
    let Some(bind) = cfg.binds.iter_mut().rfind(|it| is_gpu(it)) else {
        return;
    };
    let name = std::mem::replace(&mut bind.guest, Path::new(NODES).join("renderD0"));
    match describe(&cfg.tmp_dir.join("gpu"), &name) {
        Ok(folders) => cfg.binds.extend(folders),
        Err(e) => error!("can't describe the GPU: {e}"),
    }
}

fn describe(folder: &Path, name: &Path) -> Result<[Bind; 2]> {
    let device = metadata(DEVICE)?.rdev();
    let (major, minor) = (libc::major(device), libc::minor(device));
    let nodes = folder.join("dri");
    let about = folder.join("device");
    create_dir_all(&nodes)?;
    create_dir_all(about.join("device/drm/renderD0"))?;
    write(nodes.join("renderD0"), "")?;
    if let Some(name) = name.file_name().filter(|name| *name != "renderD0") {
        let _ = symlink("renderD0", nodes.join(name));
    }
    let _ = symlink("/sys/bus/platform", about.join("device/subsystem"));
    write(
        about.join("uevent"),
        format!("MAJOR={major}\nMINOR={minor}\nDEVNAME=dri/renderD0\nDEVTYPE=drm_minor\n"),
    )?;
    write(
        about.join("device/uevent"),
        "DRIVER=msm\nOF_NAME=gpu\nOF_FULLNAME=/soc/gpu\nOF_COMPATIBLE_0=qcom,adreno\nOF_COMPATIBLE_N=1\n",
    )?;
    Ok([
        Bind {
            host: nodes.canonicalize()?,
            guest: NODES.into(),
            ..Default::default()
        },
        Bind {
            host: about.canonicalize()?,
            guest: format!("/sys/dev/char/{major}:{minor}").into(),
            ..Default::default()
        },
    ])
}
