//! Renders the real window off screen, drives it with real input events and
//! saves what it looks like:
//! `cargo run --release -p quand-desktop --example screenshots`
//! Needs a GPU and fetched data. Pictures go to `target/screenshots`.

use gpui_kit::component::{Theme, ThemeMode};
use gpui_kit::*;
use quand_cli::strategies::Allocation;
use quand_desktop::{
    app::{Page, Quand, bind_keys},
    catalog::StrategyId,
};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

struct Shots {
    cx: HeadlessAppContext,
    window: AnyWindowHandle,
    app: Entity<Quand>,
    out: PathBuf,
}

impl Shots {
    fn open(data: &Path, mode: ThemeMode, width: f32, height: f32) -> Self {
        Self::with_studies(data, &root().join("research"), mode, width, height)
    }

    fn with_studies(data: &Path, studies: &Path, mode: ThemeMode, width: f32, height: f32) -> Self {
        let mut cx = HeadlessAppContext::with_platform(
            platform::current_platform(true).text_system(),
            Arc::new(assets::Assets),
            platform::current_headless_renderer,
        );
        cx.update(|cx| {
            init(cx);
            component::set_locale("ko");
            bind_keys(cx);
        });
        let mut app = None;
        let window = cx
            .open_window(size(px(width), px(height)), |window, cx| {
                let view = cx.new(|cx| Quand::new(data.into(), studies.into(), window, cx));
                app = Some(view.clone());
                cx.new(|cx| base::Root::new(view, window, cx))
            })
            .unwrap();
        let out = root().join("target/screenshots");
        std::fs::create_dir_all(&out).unwrap();
        let mut shots = Shots { cx, window: window.into(), app: app.unwrap(), out };
        shots.settle();
        // The window reports a light system, so this has to come after it.
        shots.cx.update(|cx| Theme::change(mode, None, cx));
        shots.settle();
        shots
    }

    fn settle(&mut self) {
        for _ in 0..4 {
            // Lets transitions finish; the clock stands still otherwise.
            self.cx.advance_clock(Duration::from_millis(300));
            self.cx.run_until_parked();
            self.cx.update_window(self.window, |_, window, cx| window.draw(cx).clear(cx)).unwrap();
        }
    }

    fn show(&mut self, id: StrategyId) {
        let app = self.app.clone();
        self.cx
            .update_window(self.window, |_, window, cx| app.update(cx, |a, cx| a.open(id, window, cx)))
            .unwrap();
        self.settle();
    }

    fn go(&mut self, page: Page) {
        let app = self.app.clone();
        self.cx.update_window(self.window, |_, _, cx| app.update(cx, |a, cx| a.go(page, cx))).unwrap();
        self.settle();
    }

    fn send(&mut self, event: PlatformInput) {
        self.cx.update_window(self.window, |_, window, cx| window.dispatch_event(event, cx)).unwrap();
        self.settle();
    }

    fn mouse(&mut self, x: f32, y: f32) {
        self.send(PlatformInput::MouseMove(MouseMoveEvent {
            position: point(px(x), px(y)),
            pressed_button: None,
            modifiers: Modifiers::default(),
        }));
    }

    fn click(&mut self, x: f32, y: f32) {
        let (button, position, modifiers) = (MouseButton::Left, point(px(x), px(y)), Modifiers::default());
        self.mouse(x, y);
        let down = MouseDownEvent { button, position, modifiers, click_count: 1, first_mouse: false };
        self.send(PlatformInput::MouseDown(down));
        self.send(PlatformInput::MouseUp(MouseUpEvent { button, position, modifiers, click_count: 1 }));
    }

    fn drag(&mut self, from: (f32, f32), to: (f32, f32)) {
        let (button, modifiers) = (MouseButton::Left, Modifiers::default());
        let at = |(x, y): (f32, f32)| point(px(x), px(y));
        self.mouse(from.0, from.1);
        let down =
            MouseDownEvent { button, position: at(from), modifiers, click_count: 1, first_mouse: false };
        self.send(PlatformInput::MouseDown(down));
        for step in 1..=4 {
            let t = step as f32 / 4.0;
            let position = at((from.0 + (to.0 - from.0) * t, from.1 + (to.1 - from.1) * t));
            self.send(PlatformInput::MouseMove(MouseMoveEvent {
                position,
                pressed_button: Some(button),
                modifiers,
            }));
        }
        self.send(PlatformInput::MouseUp(MouseUpEvent {
            button,
            position: at(to),
            modifiers,
            click_count: 1,
        }));
    }

    fn scroll(&mut self, x: f32, y: f32, dx: f32, dy: f32) {
        self.mouse(x, y);
        self.send(PlatformInput::Scroll(ScrollEvent {
            position: point(px(x), px(y)),
            delta: ScrollDelta::Pixels(point(px(dx), px(dy))),
            ..Default::default()
        }));
    }

    fn press(&mut self, key: &'static str) {
        let keystroke = Keystroke::parse(key).unwrap();
        self.cx.update_window(self.window, |_, window, cx| window.dispatch_keystroke(keystroke, cx)).unwrap();
        self.settle();
    }

    /// CPU time to lay out and paint one frame, median of 60.
    fn time(&mut self, what: &str) {
        let mut times: Vec<f64> = (0..60)
            .map(|_| {
                let start = Instant::now();
                let draw = |_, window: &mut Window, cx: &mut App| {
                    window.refresh();
                    window.draw(cx).clear(cx);
                };
                self.cx.update_window(self.window, draw).unwrap();
                start.elapsed().as_secs_f64() * 1e3
            })
            .collect();
        times.sort_by(f64::total_cmp);
        println!("{what}: {:.2} ms", times[30]);
    }

    fn save(&mut self, name: &str) {
        let path = self.out.join(format!("{name}.png"));
        self.cx.capture_screenshot(self.window).unwrap().save(path).unwrap();
    }
}

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// Studies to look at that nobody should mistake for real research.
fn sample_studies(data: &Path) -> PathBuf {
    let dir = root().join("target/screenshots/studies");
    let _ = std::fs::remove_dir_all(&dir);
    let write = |name: &str, text: &str| {
        std::fs::create_dir_all(dir.join(name)).unwrap();
        std::fs::write(dir.join(name).join("study.toml"), text).unwrap();
    };
    write(
        "baa-three-parameters",
        "strategy = \"baa-aggressive\"\nholdout = 2020-01-01\nrank_by = \"cagr\"\n[params]\n\
         average_months = [3, 6, 9, 12]\noffensive_count = [1, 2, 3]\ndefensive_count = [1, 2, 3, 4, 5]\n",
    );
    write("broken", "strategy = \"adm\"\nholdout = 2020-01-01\n[params]\nlookback = [1]\n");
    write(
        "opened",
        "strategy = \"vaa-aggressive\"\nholdout = 2020-01-01\n[params]\nmax_falling = [0, 1, 2, 3]\n",
    );
    quand_cli::study::run(&dir.join("opened"), &data.join("us"), Some(2)).unwrap();
    dir
}

fn main() {
    let data = root().join("data");
    let baa = StrategyId::Etf(Allocation::BaaAggressive);

    let mut s = Shots::open(&data, ThemeMode::Light, 1440.0, 900.0);
    s.save("gallery-light");
    s.time("gallery");
    s.click(1190.0, 76.0);
    s.save("gallery-sorted");
    s.show(baa);
    s.mouse(500.0, 400.0);
    s.save("detail-light");
    s.time("detail, returns");
    s.click(1013.0, 72.0);
    s.save("code-light");
    s.click(1068.0, 72.0);
    s.save("trades-light");
    s.click(100.0, 255.0);
    s.save("price-etf");
    s.time("detail, price");
    s.scroll(500.0, 400.0, 0.0, 400.0);
    s.save("price-zoomed");
    s.drag((400.0, 400.0), (700.0, 400.0));
    s.save("price-dragged");
    // The + button of the fee field.
    s.click(1227.0, 22.0);
    s.click(48.0, 255.0);
    s.save("fee-raised");

    let mut s = Shots::open(&data, ThemeMode::Light, 1440.0, 900.0);
    s.click(120.0, 110.0);
    s.save("period-open");
    // The second preset leaves DGA out.
    s.click(110.0, 180.0);
    s.save("period-longer");
    // Clear it, then pick two days of the month the calendar still shows.
    s.click(219.0, 112.0);
    s.save("period-cleared");
    s.click(120.0, 112.0);
    s.click(273.0, 245.0);
    s.click(273.0, 329.0);
    s.save("period-by-hand");
    s.click(219.0, 112.0);
    s.click(120.0, 110.0);
    s.click(110.0, 190.0);
    s.show(StrategyId::Etf(Allocation::Dga));
    s.save("period-too-young");
    s.show(baa);
    s.save("period-detail");

    let mut s = Shots::open(&data, ThemeMode::Dark, 1440.0, 900.0);
    s.click(200.0, 250.0);
    s.save("detail-dark");
    s.click(1013.0, 72.0);
    s.save("code-dark");
    s.press("escape");
    s.save("gallery-dark");

    let mut s = Shots::open(&data, ThemeMode::Light, 1440.0, 900.0);
    s.go(Page::Research);
    s.save("research-light");
    s.time("research");
    s.click(1000.0, 300.0);
    s.mouse(500.0, 450.0);
    s.save("research-picked");
    s.scroll(500.0, 450.0, 0.0, -3000.0);
    s.save("research-bottom");

    let studies = sample_studies(&data);
    let mut s = Shots::with_studies(&data, &studies, ThemeMode::Dark, 1440.0, 900.0);
    s.go(Page::Research);
    s.save("research-dark");
    s.time("research, 60 variants");
    s.scroll(500.0, 450.0, 0.0, -3000.0);
    s.save("research-dark-bottom");
    s.click(100.0, 98.0);
    s.save("research-broken");
    s.click(100.0, 126.0);
    s.scroll(500.0, 450.0, 0.0, -3000.0);
    s.save("research-opened");

    let mut s = Shots::with_studies(&data, Path::new("/nonexistent"), ThemeMode::Light, 1080.0, 680.0);
    s.go(Page::Research);
    s.save("research-empty");

    let mut s = Shots::open(&data, ThemeMode::Light, 1080.0, 680.0);
    s.go(Page::Research);
    s.save("small-research");
    s.go(Page::Gallery);
    s.save("small-gallery");
    s.show(baa);
    s.save("small-detail");

    let mut s = Shots::open(Path::new("/nonexistent"), ThemeMode::Light, 1440.0, 900.0);
    s.save("no-data-gallery");
    s.show(baa);
    s.save("no-data-detail");
}
