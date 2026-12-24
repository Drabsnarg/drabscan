// Opening from an icon must not bring up a terminal.
#![cfg_attr(windows, windows_subsystem = "windows")]

use drabscan::index::Store;
use drabscan_window::{app::App, icon};
use eframe::egui;
use std::path::PathBuf;

fn main() -> eframe::Result {
    // `--data <folder>` keeps the scans somewhere else, as in the terminal.
    let mut args = std::env::args_os().skip(1);
    let mut data = None;
    while let Some(arg) = args.next() {
        if arg == "--data" {
            data = args.next().map(PathBuf::from);
        }
    }
    let Some(folder) = data.or_else(Store::default_folder) else {
        rfd::MessageDialog::new()
            .set_title("drabscan")
            .set_description("There is no home folder to keep scans in.")
            .show();
        return Ok(());
    };
    let size = icon::SIZE;
    let icon = egui::IconData { rgba: icon::pixels(size), width: size, height: size };
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("drabscan")
            // Linux finds the icon and the menu entry by this.
            .with_app_id("io.github.drabsnarg.drabscan")
            .with_inner_size([1200.0, 760.0])
            .with_min_inner_size([900.0, 560.0])
            .with_icon(icon),
        ..Default::default()
    };
    eframe::run_native(
        "drabscan",
        options,
        Box::new(move |cc| Ok(Box::new(App::new(cc.egui_ctx.clone(), Store { folder })))),
    )
}
