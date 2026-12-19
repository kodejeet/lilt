mod config;
mod ui;

use std::process::ExitCode;

fn usage() {
    println!(
        "Usage: lilt [--resident]\n  --resident  Start hidden and keep the application index in memory"
    );
}

fn main() -> ExitCode {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let resident = match args.as_slice() {
        [] => false,
        [flag] if flag == "--resident" => true,
        [flag] if flag == "--help" || flag == "-h" => {
            usage();
            return ExitCode::SUCCESS;
        }
        _ => {
            eprintln!("Usage: lilt [--resident]");
            return ExitCode::FAILURE;
        }
    };
    match ui::run(resident, config::row_count()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("Lilt: {error}");
            ExitCode::FAILURE
        }
    }
}
