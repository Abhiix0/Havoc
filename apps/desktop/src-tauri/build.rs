fn main() {
    tauri_build::try_build(tauri_build::Attributes::new().app_manifest(
        tauri_build::AppManifest::new().commands(&[
            "get_app_info",
            "open_project",
            "refresh_project",
            "close_project",
        ]),
    ))
    .expect("failed to configure the HAVOC Tauri build");
}
