#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[tauri::command]
fn get_app_info() -> havoc_core::AppInfo<'static> {
    havoc_core::app_info(env!("CARGO_PKG_VERSION"))
}

fn main() {
    if let Err(error) = tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![get_app_info])
        .run(tauri::generate_context!())
    {
        eprintln!("HAVOC could not start: {error}");
        std::process::exit(1);
    }
}
