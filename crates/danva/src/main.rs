mod assets;
mod canvas;
mod editor;
mod models;
mod theme;

use std::path::PathBuf;

use gpui::{App, Bounds, WindowBounds, WindowOptions, point, prelude::*, px, size};
use gpui_platform::application;

fn main() {
    application().run(|cx: &mut App| {
        let restore_bounds = Bounds::new(point(px(80.0), px(60.0)), size(px(1280.0), px(800.0)));
        let initial_image = std::env::args_os().nth(1).map(PathBuf::from);

        cx.open_window(
            WindowOptions {
                // A maximized window is the safest default on Windows with
                // display scaling: a fixed logical size can extend past the
                // screen when gpui centers it against physical pixels.
                window_bounds: Some(WindowBounds::Maximized(restore_bounds)),
                window_min_size: Some(size(px(1100.0), px(700.0))),
                focus: true,
                ..Default::default()
            },
            move |window, cx| cx.new(move |cx| editor::Editor::new(window, cx, initial_image)),
        )
        .detach_and_log_err(cx);

        cx.on_window_closed(|cx, _| cx.quit()).detach();
        cx.activate(true);
    });
}
