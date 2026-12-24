fn main() {
    // Static, no libc, not PIE, linked far from where guest programs land (arch::LOADER_ADDRESS).
    // GNU ld (2.41 and later) and lld both take --image-base for ELF. 64 KiB segment alignment
    // works on 4 KiB and 16 KiB page kernels.
    let mut args = vec![
        "-nostartfiles",
        "-nostdlib",
        "-static",
        "-Wl,--image-base=0x2000000000",
        "-Wl,-z,max-page-size=65536",
        "-Wl,-z,noexecstack",
        "-Wl,-e,_start",
        "-Wl,--build-id=none",
    ];
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("android") {
        // The NDK clang warns that -static makes rustc's -pie unused.
        args.push("-Wno-unused-command-line-argument");
    }
    for arg in args {
        println!("cargo:rustc-link-arg-bin=proot-rs-loader={arg}");
    }
    println!("cargo:rerun-if-changed=build.rs");
}
