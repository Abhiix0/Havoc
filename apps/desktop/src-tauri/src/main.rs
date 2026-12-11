#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    let info = havoc_core::app_info(env!("CARGO_PKG_VERSION"));
    tauri::Builder::default()
        .run(tauri::generate_context!())
        .unwrap_or_else(|error| {
            eprintln!("{} could not start: {error}", info.product_name);
            std::process::exit(1);
        });
}
