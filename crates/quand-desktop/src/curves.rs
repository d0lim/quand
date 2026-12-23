//! Growth of every variant of a study: one picked out, the rest as backdrop.

use crate::chart::{AXIS_WIDTH, DATE_AXIS_HEIGHT, Painter, keyed, line_key, percent};
use crate::colors::Palette;
use crate::plot::{self, Scale, Viewport};
use chrono::NaiveDate;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::*;
use quand_cli::compare;
use quand_cli::study::{Outcome, Results};
use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

/// More lines would only make the backdrop solid, and slow.
const BACKDROP: usize = 60;

pub struct Curves {
    data: Arc<Data>,
    /// Rank of the picked variant, from 0.
    picked: usize,
    mouse: Option<Point<Pixels>>,
    /// Where the plot is, axis excluded; known after a paint.
    plot: Rc<Cell<Bounds<Pixels>>>,
}

struct Data {
    dates: Vec<NaiveDate>,
    variants: Vec<Vec<f64>>,
    published: Vec<f64>,
    benchmark: Vec<f64>,
    benchmark_name: String,
    /// First bar of every fold but the first.
    folds: Vec<usize>,
    range: (f64, f64),
}

impl Curves {
    pub fn new(r: &Results) -> Self {
        let growth = |o: &Outcome| -> Vec<f64> { o.equity.iter().map(|e| e.1 / o.equity[0].1).collect() };
        let dates: Vec<_> = r.benchmark.equity.iter().map(|e| compare::day(e.0)).collect();
        let variants: Vec<_> = r.variants.iter().map(growth).collect();
        let (published, benchmark) = (growth(&r.published), growth(&r.benchmark));
        let all = variants.iter().chain([&published, &benchmark]).flatten().copied();
        let data = Data {
            range: plot::extent(all).unwrap_or((0.9, 1.1)),
            folds: r.folds[1..].iter().map(|f| dates.partition_point(|d| *d < f.from)).collect(),
            benchmark_name: r.benchmark_name.to_uppercase(),
            dates,
            variants,
            published,
            benchmark,
        };
        Curves { data: Arc::new(data), picked: 0, mouse: None, plot: Rc::default() }
    }

    pub fn pick(&mut self, rank: usize, cx: &mut Context<Self>) {
        self.picked = rank.min(self.data.variants.len() - 1);
        cx.notify();
    }

    fn view(&self) -> Viewport {
        Viewport::all(self.data.dates.len())
    }

    fn hovered(&self) -> Option<usize> {
        let plot = self.plot.get();
        let across = |m: Point<Pixels>| (m.x - plot.left()).as_f32() / plot.size.width.as_f32().max(1.0);
        self.mouse.and_then(|m| self.view().bar_at(across(m).into()))
    }

    fn canvas(&self, draw: impl FnOnce(&Painter, &mut Window, &mut App) + 'static) -> impl IntoElement {
        let (view, plot, mouse, hovered) = (self.view(), self.plot.clone(), self.mouse, self.hovered());
        canvas(
            |_, _, _| (),
            move |bounds, _, window, cx| {
                let width = (bounds.size.width - px(AXIS_WIDTH)).max(px(1.0));
                let area = Bounds::new(bounds.origin, size(width, bounds.size.height));
                plot.set(area);
                draw(&Painter { area, view, colors: Palette::of(cx), hovered, mouse }, window, cx);
            },
        )
        .size_full()
    }

    fn lines(&self) -> impl IntoElement {
        let (data, picked) = (self.data.clone(), self.picked);
        self.canvas(move |p, window, cx| {
            let scale = Scale::new(data.range, true, 0.04);
            p.axis(&scale, |v| percent(v - 1.0, 0), window, cx);
            for fold in &data.folds {
                let at = point(p.x(*fold as f64 - 0.5), p.area.top());
                window.paint_quad(fill(Bounds::new(at, size(px(1.0), p.area.size.height)), p.colors.grid));
            }
            let columns = p.area.size.width.as_f32() as usize;
            let bars = 0..data.dates.len();
            // Evenly over the ranking, so that the backdrop shows the whole spread.
            let step = data.variants.len().div_ceil(BACKDROP);
            for line in data.variants.iter().step_by(step) {
                let points = plot::thin(line, bars.clone(), columns / 4);
                p.line(&points, &scale, 1.0, p.colors.ink.opacity(0.13), window);
            }
            p.crosshair(window);
            let own = [
                (&data.benchmark, 1.5, p.colors.benchmark),
                (&data.published, 1.5, p.colors.ink),
                (&data.variants[picked], 2.0, p.colors.accent),
            ];
            for (line, width, color) in own {
                p.line(&plot::thin(line, bars.clone(), columns), &scale, width, color, window);
            }
            p.mouse_value(&scale, |v| percent(v - 1.0, 1), window, cx);
        })
    }

    fn date_axis(&self) -> impl IntoElement {
        let data = self.data.clone();
        self.canvas(move |p, window, cx| p.dates(&data.dates, window, cx))
    }
}

impl Render for Curves {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (colors, data) = (Palette::of(cx), &self.data);
        let i = self.hovered().unwrap_or(data.dates.len() - 1);
        let key = |color, name: &str, line: &[f64]| {
            keyed(line_key(color), format!("{name} {}", percent(line[i] - 1.0, 1)), &colors)
        };
        v_flex()
            .id("curves")
            .size_full()
            .cursor(CursorStyle::Crosshair)
            .on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, _, cx| {
                this.mouse = Some(e.position);
                cx.notify();
            }))
            .on_hover(cx.listener(|this, inside: &bool, _, cx| {
                if !inside {
                    this.mouse = None;
                    cx.notify();
                }
            }))
            .child(
                h_flex()
                    .min_h(px(26.0))
                    .flex_none()
                    .flex_wrap()
                    .gap_x_4()
                    .whitespace_nowrap()
                    .text_size(px(12.0))
                    .child(div().font_weight(FontWeight::MEDIUM).child("누적 수익률"))
                    .child(key(colors.accent, &format!("{}위", self.picked + 1), &data.variants[self.picked]))
                    .child(key(colors.ink, "원래 값", &data.published))
                    .child(key(colors.benchmark, &data.benchmark_name, &data.benchmark))
                    .child(keyed(line_key(colors.ink.opacity(0.25)), "다른 후보".into(), &colors)),
            )
            .child(div().flex_1().min_h_0().child(self.lines()))
            .child(div().h(px(DATE_AXIS_HEIGHT)).flex_none().child(self.date_axis()))
    }
}
