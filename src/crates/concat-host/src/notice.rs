// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah and Concat contributors

//! A word to the person when they are in another window or room.

/// Shows `text` under `title` as the system's own notification. One that
/// cannot be shown is only logged: the window says the same.
pub fn show(title: &str, text: &str) {
    #[cfg(target_os = "macos")]
    let started = std::process::Command::new("osascript")
        .args([
            "-e",
            "on run argv",
            "-e",
            "display notification (item 2 of argv) with title (item 1 of argv) sound name \"Glass\"",
            "-e",
            "end run",
            "--",
            title,
            text,
        ])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn();
    #[cfg(all(unix, not(target_os = "macos")))]
    let started = std::process::Command::new("notify-send")
        .args(["--", title, text])
        .spawn();
    #[cfg(unix)]
    match started {
        // Waited for off this thread, so that it does not stay behind.
        Ok(mut child) => drop(std::thread::spawn(move || child.wait())),
        Err(error) => log::info!("notice: not shown: {error}"),
    }
    #[cfg(not(unix))]
    log::info!("notice: {title}: {text}");
}
