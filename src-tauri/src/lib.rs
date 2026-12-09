// vk-local Tauri 版入口。模块按迁移计划逐个接入：
// config / api / outbox / flush / schedule（Task 2–6）。

pub mod api;
pub mod config;
pub mod flush;
pub mod outbox;

pub fn run() {
    tauri::Builder::default()
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
