// MyShelf Tauri 2 entry point (Windows).
//
// Требование PROMPT §5: стандартная точка входа main.rs с вызовом
// myshelf_app::run(). Без неё `cargo tauri build` не находит бинарь.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    myshelf_app::run()
}
