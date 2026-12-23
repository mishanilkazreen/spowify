pub mod error;
pub mod model;
pub mod player;
pub mod spotify;

pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .run(tauri::generate_context!())
        .expect("failed to start Undertone");
}
