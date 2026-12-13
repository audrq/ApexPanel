mod cmds;

fn main() {
    if let Err(e) = cmds::run() {
        eprintln!("hata: {e}");
        std::process::exit(1);
    }
}
