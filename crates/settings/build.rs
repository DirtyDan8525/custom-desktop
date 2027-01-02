fn main() {
    let style = slint_build::CompilerConfiguration::new().with_style("fluent".into());
    slint_build::compile_with_config("ui/window.slint", style).expect("the window has a mistake");

    println!("cargo::rerun-if-changed=ui/icon.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut details = winresource::WindowsResource::new();
        details.set_icon("ui/icon.ico");
        details.set("ProductName", "Custom Desktop").set("FileDescription", "Custom Desktop settings");
        details.compile().expect("could not add the icon");
    }
}
