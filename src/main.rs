//! SnazzyShell - a retro desktop shell for Windows 10 and 11.
//!
//! It runs on top of Windows: the native taskbar is hidden and a bar drawn in
//! the style of a mid-90s desktop takes its place. Nothing in Windows itself
//! is patched, and closing SnazzyShell puts the native taskbar back.

// Release builds have no console window; debug builds keep one for messages.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod bar;
mod dock;
mod files;
mod frames;
mod games;
mod native_bar;
mod settings;
mod start_menu;
mod tasks;
mod theme;
mod tray;
mod util;

fn main() {
    match std::env::args().nth(1).as_deref() {
        None => {}
        // Puts the native taskbar back after a crash or a killed process.
        Some("--restore") => return native_bar::restore(),
        Some("--quit") => return bar::ask_running_instance_to_quit(),
        // A game runs in a process of its own, next to the shell.
        Some("--game") => {
            let name = std::env::args().nth(2).unwrap_or_default();
            if !games::run(&name) {
                let names: Vec<&str> = games::LIST.iter().map(|(name, _)| *name).collect();
                eprintln!("Unknown game {name:?}. Games: {}", names.join(", "));
            }
            return;
        }
        // So does the file browser.
        Some("--files") => return files::run(std::env::args().nth(2)),
        Some(other) => {
            eprintln!("Unknown option {other}. Options: --quit, --restore, --game <name>, --files [folder]");
            return;
        }
    }
    if !util::claim_single_instance() {
        return;
    }
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        native_bar::restore();
        default_hook(info);
    }));
    bar::run();
}
