mod config;
mod theme;
mod ui;

use std::process::ExitCode;

fn usage() {
    println!(
        "Usage: lilt [--resident] [--version]\n  --resident  Start hidden and keep the application index in memory\n  --version   Print the version and exit"
    );
}

fn main() -> ExitCode {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let resident = match args.as_slice() {
        [] => false,
        // Private renderer entry point. Never connect to the display, load
        // the app catalog, or activate an existing resident here.
        [flag, size, path] if flag == "--render-svg" => {
            return if ui::render_svg_child(size, path).is_some() {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            };
        }
        [flag] if flag == "--resident" => true,
        [flag] if flag == "--help" || flag == "-h" => {
            usage();
            return ExitCode::SUCCESS;
        }
        [flag] if flag == "--version" || flag == "-V" => {
            println!("lilt-ui {}", env!("CARGO_PKG_VERSION"));
            return ExitCode::SUCCESS;
        }
        _ => {
            eprintln!("Usage: lilt [--resident] [--version]");
            return ExitCode::FAILURE;
        }
    };
    match ui::run(resident) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("Lilt: {error}");
            ExitCode::FAILURE
        }
    }
}
