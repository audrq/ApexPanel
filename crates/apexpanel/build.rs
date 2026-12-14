fn main() {
    // Ayar penceresinin Slint arayüzü; Fluent stili sistem açık/koyu temasını izler.
    slint_build::compile_with_config(
        "ui/app.slint",
        slint_build::CompilerConfiguration::new().with_style("fluent".into()),
    )
    .expect("Slint arayüzü derlenemedi");

    // Exe simgesi: pencere, tepsi ve Başlat menüsü kısayolu bu kaynağı kullanır.
    println!("cargo:rerun-if-changed=assets/apexpanel.ico");
    if std::env::var_os("CARGO_CFG_WINDOWS").is_some() {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/apexpanel.ico");
        res.compile().expect("Windows kaynağı derlenemedi");
    }
}
