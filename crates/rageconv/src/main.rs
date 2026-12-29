mod package;
#[path = "../../../shared/psin.rs"]
mod psin;
mod preview;
fn main() {
    let args: Vec<_> = std::env::args().skip(1).collect();
    if let [cmd, path] = args.as_slice() {
        if cmd == "gallery" || cmd == "gallery-mods" {
            if std::env::var_os("RAGECONV_CANCEL_PIPE").is_some() {
                std::thread::spawn(|| {
                    use std::io::Read;
                    if std::io::stdin().read(&mut [0]).unwrap_or(0) > 0 {
                        preview::CANCEL.store(true, std::sync::atomic::Ordering::Relaxed);
                        std::thread::sleep(std::time::Duration::from_secs(2));
                        std::process::exit(1)
                    }
                });
            }
        }
        if cmd == "gallery-mods" {
            if let Err(e) = preview::render_mods(std::path::Path::new(path)) {
                eprintln!("rageconv: {e}");
                std::process::exit(1);
            }
            return;
        }
        if cmd == "gallery" {
            if let Err(e) = preview::run(std::path::Path::new(path)) {
                eprintln!("{e}");
                std::process::exit(1)
            }
            return;
        }
    }
    if args.first().map(String::as_str) == Some("workshop") {
        if let Err(e) = package::run(&args[1..]) {
            eprintln!("{e}");
            std::process::exit(1)
        }
    } else {
        std::process::exit(rageconv::convert::pipeline::main_cli(args))
    }
}
