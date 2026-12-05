fn main() {
    println!("cargo:rustc-check-cfg=cfg(bundled_hongguo)");
    println!("cargo:rerun-if-changed=bundled");
    if std::path::Path::new("bundled/hongguo.zip").is_file() {
        println!("cargo:rustc-cfg=bundled_hongguo");
    }
}
