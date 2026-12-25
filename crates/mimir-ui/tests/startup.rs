//! What is decided before the window opens: the arguments, the settings
//! file, and whether the GPU or the CPU draws.

use std::fs;
use std::path::{Path, PathBuf};

use mimir_core::instance::Instance;
use mimir_ui::install_files::Task;
#[cfg(feature = "test-mode")]
use mimir_ui::layout::Fixed;
use mimir_ui::startup::{
    choose_render_path, data_path, parse_arguments, settings_path, tmux_socket, vault_path,
    Command, Graphics, Options, Persistence, RenderPath, Rendering, Settings, SettingsError,
};

#[path = "startup/command_line.rs"]
mod command_line;
#[path = "startup/rendering_driver.rs"]
mod rendering_driver;
#[path = "startup/settings_and_places.rs"]
mod settings_and_places;
#[path = "startup/size_of_the_text.rs"]
mod size_of_the_text;

fn arguments(list: &[&str]) -> Result<Command, String> {
    parse_arguments(list.iter().map(|argument| argument.to_string()))
}

fn settings_file(content: &str) -> (tempfile::TempDir, PathBuf) {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("settings.json");
    fs::write(&path, content).unwrap();
    (directory, path)
}

// The text size (docs/SPEC.md, "Schriftgröße").

use std::os::unix::fs::PermissionsExt;

use mimir_ui::theme::TextSize;

fn size(pixels: u32) -> TextSize {
    TextSize::from_pixels(pixels).expect("a step")
}
