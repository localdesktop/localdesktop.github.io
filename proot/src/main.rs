const HELP: &str = "\
Usage: proot-rs -r ROOTFS [OPTIONS] [COMMAND [ARG]...]

Runs COMMAND (default: /bin/sh) with ROOTFS as its / and as a pretended root.

  -r PATH              The root filesystem, for arm64
  --bind=HOST[:GUEST]  Show a file or folder of the host in there, can be repeated
  -w PATH              The folder to start in (default: /)
  --help, --version    As the first option";

fn main() {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    match args.first().and_then(|it| it.to_str()) {
        Some("--help" | "-h") => return println!("{HELP}"),
        Some("--version" | "-V") => return println!("proot-rs {}", env!("CARGO_PKG_VERSION")),
        _ => {}
    }
    let cfg = match proot_rs::Config::from_args(args) {
        Ok(cfg) => cfg,
        Err(msg) => {
            eprintln!("proot: {msg}");
            std::process::exit(1);
        }
    };
    std::process::exit(proot_rs::run(cfg));
}
