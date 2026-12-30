// Prevents an additional console window on Windows in release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    if std::env::args().nth(1).as_deref() == Some("--helper-daemon") {
        if let Err(error) = mp_lib::helper::run_daemon() {
            eprintln!("MP helper: {error}");
            std::process::exit(1);
        }
        return;
    }
    mp_lib::run()
}
