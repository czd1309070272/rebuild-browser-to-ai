//! AIB launcher: a window to start, stop and configure aib sessions, connect aib to Claude, and
//! look at what it did. It drives the `aib` command line (so it never differs from it) and reads
//! the files aib leaves (sessions, logs, the evidence trail).

#![cfg_attr(windows, windows_subsystem = "windows")]

mod app;
mod config;
mod files;
#[path = "../../src/pace_config.rs"]
mod pace_config;
mod speed;
#[path = "../../src/domains.rs"]
mod domains;
mod allowlist;
mod kit;
mod run;
mod plugins;
mod theme;

fn main() -> eframe::Result {
    // development aid: AIB_LAUNCHER_SIZE=900x600 opens the window at that size (to look at the layout when it is small)
    let size = std::env::var("AIB_LAUNCHER_SIZE").ok().and_then(|v| v.split_once('x').and_then(|(w, h)| Some([w.parse::<f32>().ok()?, h.parse::<f32>().ok()?]))).unwrap_or([1000.0, 680.0]);
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title("AIB 启动器")
            .with_inner_size(size)
            .with_min_inner_size([820.0, 560.0]),
        centered: true,
        ..Default::default()
    };
    eframe::run_native("AIB 启动器", options, Box::new(|cc| {
        theme::apply(&cc.egui_ctx);
        Ok(Box::new(app::App::new(cc.egui_ctx.clone())))
    }))
}
