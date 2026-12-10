//! AIB launcher: a window to start, stop and configure aib sessions, connect aib to Claude, and
//! look at what it did. It drives the `aib` command line (so it never differs from it) and reads
//! the files aib leaves (sessions, logs, the evidence trail).

#![cfg_attr(windows, windows_subsystem = "windows")]

mod app;
mod config;
mod files;
mod kit;
mod run;
mod theme;

fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title("AIB 启动器")
            .with_inner_size([900.0, 600.0])
            .with_min_inner_size([720.0, 480.0]),
        centered: true,
        ..Default::default()
    };
    eframe::run_native("AIB 启动器", options, Box::new(|cc| {
        theme::apply(&cc.egui_ctx);
        Ok(Box::new(app::App::new(cc.egui_ctx.clone())))
    }))
}
