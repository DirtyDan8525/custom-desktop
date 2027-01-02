//! Windows only lets a program have layered child windows if it says that it knows Windows 8 or
//! newer. The pretend wallpaper in `examples` needs one.

fn main() {
    println!("cargo:rerun-if-changed=examples/windows10.manifest");
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        let folder = std::env::var("CARGO_MANIFEST_DIR").unwrap();
        println!("cargo:rustc-link-arg-examples=/MANIFEST:EMBED");
        println!("cargo:rustc-link-arg-examples=/MANIFESTINPUT:{folder}/examples/windows10.manifest");
    }
}
