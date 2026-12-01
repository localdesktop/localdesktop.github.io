fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("android") {
        let lib_path = "./assets/libs/arm64-v8a";
        println!("cargo::rustc-link-search={}", lib_path);
    }
}
