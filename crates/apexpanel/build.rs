fn main() {
    println!("cargo:rerun-if-changed=ui/lang/tr/LC_MESSAGES/apexpanel.po");
    println!("cargo:rerun-if-changed=ui/lang/zh_CN/LC_MESSAGES/apexpanel.po");
    slint_build::compile_with_config(
        "ui/app.slint",
        slint_build::CompilerConfiguration::new()
            .with_style("fluent".into())
            .with_default_translation_context(slint_build::DefaultTranslationContext::None)
            .with_bundled_translations("ui/lang"),
    )
    .expect("Slint UI failed to compile");

    println!("cargo:rerun-if-changed=assets/apexpanel.ico");
    if std::env::var_os("CARGO_CFG_WINDOWS").is_some() {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/apexpanel.ico");
        res.compile().expect("Windows resource failed to compile");
    }
}
