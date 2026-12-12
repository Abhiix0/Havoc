fn main() {
    tauri_build::try_build(tauri_build::Attributes::new().app_manifest(
        tauri_build::AppManifest::new().commands(&[
            "get_app_info",
            "open_project",
            "refresh_project",
            "close_project",
            "list_lab_fixtures",
            "start_lab_fixture",
            "get_lab_run",
            "cancel_lab_run",
            "isolation_status",
            "recover_isolation",
            "prepare_isolation",
            "authorize_isolation",
            "start_isolation",
            "cancel_isolation",
        ]),
    ))
    .expect("failed to configure the HAVOC Tauri build");
}
