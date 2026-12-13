fn main() {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let cfg = match ldproot::Config::from_args(args) {
        Ok(cfg) => cfg,
        Err(msg) => {
            eprintln!("proot: {msg}");
            std::process::exit(1);
        }
    };
    ldproot::log::set_level(cfg.verbose);
    std::process::exit(ldproot::supervisor::run(cfg));
}
