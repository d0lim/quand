use clap::Parser;
use gpui_kit::component::{Theme, TitleBar};
use gpui_kit::*;
use quand_desktop::app::{self, Quand, Quit};
use std::path::PathBuf;

#[derive(Parser)]
#[command(name = "quand-desktop", version, about = "Browse strategies, their code and their backtests")]
struct Args {
    /// Folder with synthetic-daily.csv and the us/ folder written by `quand fetch`
    #[arg(long, default_value = concat!(env!("CARGO_MANIFEST_DIR"), "/../../data"))]
    data: PathBuf,
    /// Folder with parameter studies, one folder each
    #[arg(long, default_value = concat!(env!("CARGO_MANIFEST_DIR"), "/../../research"))]
    research: PathBuf,
}

fn main() {
    let Args { data, research } = Args::parse();
    gpui_kit::application().with_assets(gpui_kit::assets::Assets).run(move |cx| {
        gpui_kit::init(cx);
        gpui_kit::component::set_locale("ko");
        Theme::sync_system_appearance(None, cx);
        app::bind_keys(cx);
        cx.on_action(|_: &Quit, cx| cx.quit());
        cx.set_menus([Menu::new("quand").items([MenuItem::action("quand 종료", Quit)])]);
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();

        let bounds = Bounds::centered(None, size(px(1440.0), px(900.0)), cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            window_min_size: Some(size(px(1080.0), px(680.0))),
            ..TitleBar::window_options()
        };
        gpui_kit::open_window(options, cx, |window, cx| cx.new(|cx| Quand::new(data, research, window, cx)))
            .detach_and_log_err(cx);
        cx.activate(true);
    });
}
