# Changed copy of egui-winit 0.29.1

This is egui-winit 0.29.1 from crates.io (MIT OR Apache-2.0, see its Cargo.toml),
with one change in `src/lib.rs`, where the paste shortcut is handled.

**Why:** upstream turns Cmd/Ctrl+V into a text paste and drops the key press. When the
clipboard holds a screenshot or copied files there is no text, so the application
never learns that a paste was requested. With this change the key press is passed on
as a normal key event in that case, which lets MairiePilot paste pictures and files.

Pasting text behaves exactly as before.

**Used through** `[patch.crates-io]` in the root `Cargo.toml`. It can be dropped once
upstream offers a way to see paste requests that carry no text.
