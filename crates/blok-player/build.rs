const COMMANDS: &[&str] = &[
    "blok_storage_write",
    "player_open_dialog",
    "player_prompt_submit",
    "player_grant_submit",
    "player_prompt_cancel",
    "player_access_list",
    "player_access_revoke",
    "player_access_state",
    "player_access_set",
    "player_access_show",
];

fn main() {
    tauri_build::try_build(tauri_build::Attributes::new().app_manifest(tauri_build::AppManifest::new().commands(COMMANDS)))
        .expect("failed to run tauri-build");
}
