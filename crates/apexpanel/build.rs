fn main() {
    // Ayar penceresinin Slint arayüzü; Fluent stili sistem açık/koyu temasını izler.
    slint_build::compile_with_config(
        "ui/app.slint",
        slint_build::CompilerConfiguration::new().with_style("fluent".into()),
    )
    .expect("Slint arayüzü derlenemedi");
}
