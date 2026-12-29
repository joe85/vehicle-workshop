//! Offline check: cargo run --release -p rageconv --example window_clearance -- path/to/car_hi.yft
use rageconv::{
    convert::fixed_glass,
    gta5::read_yft,
    gta6::window_tracks::{Windows, PANES},
};
use std::{env, path::Path, process::ExitCode};
fn main() -> Result<ExitCode, Box<dyn std::error::Error>> {
    let mut status = ExitCode::SUCCESS;
    let mut args = env::args_os().skip(1).peekable();
    if args.peek().is_none() {
        return Err("Supply one or more vehicle YFT files".into());
    }
    for arg in args {
        let path = Path::new(&arg);
        let name = path
            .file_stem()
            .ok_or("Missing vehicle name")?
            .to_string_lossy();
        let base = name.strip_suffix("_hi").unwrap_or(&name);
        let mut d = read_yft(path)?.fragment.drawable;
        let split = fixed_glass::split_windows(base, &mut d);
        let windows = Windows::measure(&d, split.front_vents);
        println!("{base}");
        for (pane, track) in PANES.iter().zip(windows.0) {
            match track {
                None => println!("  {pane}  no track"),
                Some(t) => match t.clearance_mm {
                    Some(mm) if mm < 0. => {
                        status = ExitCode::FAILURE;
                        println!("  {pane}  possible overlap {:.2} mm", -mm);
                    }
                    Some(mm) => println!("  {pane}  sampled clearance {mm:.2} mm"),
                    None => println!("  {pane}  no measurable door cavity"),
                },
            }
        }
    }
    Ok(status)
}
