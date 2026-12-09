// 防止 release 下弹出控制台窗口；debug 保留控制台便于排障
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    vk_local_lib::run()
}
