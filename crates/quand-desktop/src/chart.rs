//! The charts. Only visible bars are touched, thinned to the pixels they get.

use crate::backtest::{Block, Run};
use crate::colors::{Class, Palette};
use crate::plot::{self, Scale, Viewport};
use chrono::{Months, NaiveDate};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::*;
use quand_core::Asset;
use std::cell::Cell;
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;

pub(crate) const AXIS_WIDTH: f32 = 64.0;
pub(crate) const DATE_AXIS_HEIGHT: f32 = 24.0;
const LABEL: Pixels = px(11.0);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    /// Growth, drawdown and what was held.
    Returns,
    /// Candles of one asset.
    Price(Asset),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Period {
    Years(u32),
    All,
}

pub struct Chart {
    run: Arc<Run>,
    name: SharedString,
    mode: Mode,
    log: bool,
    view: Viewport,
    /// Set until the user zooms or pans away from it.
    period: Option<Period>,
    mouse: Option<Point<Pixels>>,
    drag: Option<(Pixels, Viewport)>,
    /// Where the plots are horizontally, axis excluded; known after a paint.
    plot: Rc<Cell<Bounds<Pixels>>>,
}

impl Chart {
    pub fn new(name: impl Into<SharedString>, run: Arc<Run>) -> Self {
        let mode = match run.overlays.is_empty() {
            true => Mode::Returns,
            false => run.assets().next().map_or(Mode::Returns, Mode::Price),
        };
        Chart {
            view: Viewport::all(run.len()),
            run,
            name: name.into(),
            mode,
            log: true,
            period: Some(Period::All),
            mouse: None,
            drag: None,
            plot: Rc::default(),
        }
    }

    pub fn mode(&self) -> Mode {
        self.mode
    }

    pub fn log(&self) -> bool {
        self.log
    }

    pub fn period(&self) -> Option<Period> {
        self.period
    }

    pub fn set_mode(&mut self, mode: Mode, cx: &mut Context<Self>) {
        self.mode = mode;
        cx.notify();
    }

    pub fn set_log(&mut self, log: bool, cx: &mut Context<Self>) {
        self.log = log;
        cx.notify();
    }

    pub fn set_period(&mut self, period: Period, cx: &mut Context<Self>) {
        let dates = self.run.dates();
        self.view = match period {
            Period::All => Viewport::all(dates.len()),
            Period::Years(n) => {
                let from = dates.last().and_then(|d| d.checked_sub_months(Months::new(n * 12)));
                Viewport::since(dates.len(), dates.partition_point(|d| Some(*d) < from))
            }
        };
        self.period = Some(period);
        cx.notify();
    }

    /// The same backtest with other costs: same bars, so the view stays.
    pub fn set_run(&mut self, run: Arc<Run>, cx: &mut Context<Self>) {
        if run.len() != self.run.len() {
            self.view = Viewport::all(run.len());
            self.period = Some(Period::All);
        }
        self.run = run;
        cx.notify();
    }

    /// Bar under the mouse.
    fn hovered(&self) -> Option<usize> {
        self.mouse.and_then(|m| self.view.bar_at(self.across(m.x)))
    }

    fn across(&self, x: Pixels) -> f64 {
        let plot = self.plot.get();
        f64::from((x - plot.left()).as_f32() / plot.size.width.as_f32().max(1.0))
    }

    fn change_view(&mut self, cx: &mut Context<Self>, f: impl FnOnce(&mut Viewport)) {
        let before = self.view;
        f(&mut self.view);
        if self.view != before {
            self.period = self.view.is_all().then_some(Period::All);
        }
        cx.notify();
    }

    fn mouse_moved(&mut self, e: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.mouse = Some(e.position);
        if e.pressed_button != Some(MouseButton::Left) {
            self.drag = None;
        }
        if let Some((from, start)) = self.drag {
            let moved = self.across(from) - self.across(e.position.x);
            self.change_view(cx, |v| {
                *v = start;
                v.pan(moved * start.span());
            });
        }
        cx.notify();
    }

    fn scrolled(&mut self, e: &ScrollEvent, _: &mut Window, cx: &mut Context<Self>) {
        let delta = e.delta.pixel_delta(px(20.0));
        let (dx, dy) = (f64::from(delta.x.as_f32()), f64::from(delta.y.as_f32()));
        let width = f64::from(self.plot.get().size.width.as_f32().max(1.0));
        let anchor = self.across(e.position.x).clamp(0.0, 1.0);
        self.change_view(cx, |v| match dx.abs() > dy.abs() {
            true => v.pan(-dx / width * v.span()),
            false => v.zoom((-dy / 250.0).exp(), anchor),
        });
        cx.stop_propagation();
    }

    /// One plot with its axis on the right. `draw` gets the plot area.
    fn canvas(&self, draw: impl FnOnce(&Painter, &mut Window, &mut App) + 'static) -> impl IntoElement {
        let (view, plot, mouse) = (self.view, self.plot.clone(), self.mouse);
        let hovered = self.hovered();
        canvas(
            |_, _, _| (),
            move |bounds, _, window, cx| {
                let area = Bounds::new(
                    bounds.origin,
                    size((bounds.size.width - px(AXIS_WIDTH)).max(px(1.0)), bounds.size.height),
                );
                plot.set(area);
                let painter = Painter { area, view, colors: Palette::of(cx), hovered, mouse };
                draw(&painter, window, cx);
            },
        )
        .size_full()
    }

    fn growth_pane(&self) -> impl IntoElement {
        let (run, log) = (self.run.clone(), self.log);
        self.canvas(move |p, window, cx| {
            let strategy = p.thin(&run.growth);
            let benchmark = run.benchmark.as_ref().map(|b| p.thin(&b.growth)).unwrap_or_default();
            let values = strategy.iter().chain(&benchmark).map(|v| v.1);
            let Some(range) = plot::extent(values) else { return };
            let scale = Scale::new(range, log, 0.06);
            p.axis(&scale, |v| percent(v - 1.0, 0), window, cx);
            p.crosshair(window);
            p.line(&benchmark, &scale, 1.5, p.colors.benchmark, window);
            p.line(&strategy, &scale, 2.0, p.colors.ink, window);
            p.mouse_value(&scale, |v| percent(v - 1.0, 1), window, cx);
        })
    }

    fn drawdown_pane(&self) -> impl IntoElement {
        let run = self.run.clone();
        self.canvas(move |p, window, cx| {
            let strategy = p.thin(&run.drawdown);
            let benchmark = run.benchmark.as_ref().map(|b| p.thin(&b.drawdown)).unwrap_or_default();
            let values = strategy.iter().chain(&benchmark).map(|v| v.1);
            let Some((low, _)) = plot::extent(values) else { return };
            let scale = Scale::new((low.min(-0.01), 0.0), false, 0.06);
            p.axis(&scale, |v| percent(v, 0), window, cx);
            p.crosshair(window);
            p.area(&strategy, &scale, 0.0, p.colors.ink.opacity(0.12), window);
            p.line(&benchmark, &scale, 1.5, p.colors.benchmark, window);
            p.line(&strategy, &scale, 1.5, p.colors.ink, window);
            p.mouse_value(&scale, |v| percent(v, 1), window, cx);
        })
    }

    fn holdings_pane(&self) -> impl IntoElement {
        let run = self.run.clone();
        self.canvas(move |p, window, cx| {
            let visible = p.view.bars();
            p.masked(window, |window| {
                paint_blocks(&run, visible, |i| p.x(i as f64 - 0.5), p.area, p.colors, true, window, cx);
            });
            p.crosshair(window);
        })
    }

    fn price_pane(&self, asset: Asset) -> impl IntoElement {
        let run = self.run.clone();
        self.canvas(move |p, window, cx| {
            let candles = p.candles(&run, asset);
            let overlays: Vec<_> = run.overlays.iter().map(|o| p.thin(&o.1)).collect();
            let prices = candles.iter().flat_map(|c| [c.low, c.high]);
            let lines = overlays.iter().flatten().map(|v| v.1);
            let Some(range) = plot::extent(prices.chain(lines)) else { return };
            let scale = Scale::new(range, false, 0.08);
            p.axis(&scale, price, window, cx);

            // Tint the stretches where the strategy held this asset.
            let visible = p.view.bars();
            let tint = p.colors.class(Class::of(run.symbol(asset))).opacity(0.12);
            let holds = |b: &&Block| b.weights.iter().any(|w| w.0 == asset);
            let near = run.blocks.iter().filter(|b| b.bars.start < visible.end && b.bars.end > visible.start);
            p.masked(window, |window| {
                for b in near.filter(holds) {
                    let (left, right) = (p.x(b.bars.start as f64 - 0.5), p.x(b.bars.end as f64 - 0.5));
                    let top = p.area.top();
                    window.paint_quad(fill(
                        Bounds::from_corners(point(left, top), point(right, p.area.bottom())),
                        tint,
                    ));
                }
            });
            p.crosshair(window);
            p.masked(window, |window| {
                for c in &candles {
                    let color = if c.close >= c.open { p.colors.up } else { p.colors.down };
                    let (left, right) = p.candle_edges(&c.bars);
                    let middle = left + (right - left) / 2.0;
                    let y = |v: f64| p.y(&scale, v);
                    window.paint_quad(fill(
                        Bounds::from_corners(
                            point(middle - px(0.5), y(c.high)),
                            point(middle + px(0.5), y(c.low)),
                        ),
                        color,
                    ));
                    let (top, bottom) = (y(c.open.max(c.close)), y(c.open.min(c.close)));
                    window.paint_quad(fill(
                        Bounds::from_corners(point(left, top), point(right, bottom.max(top + px(1.0)))),
                        color,
                    ));
                }
            });
            for (line, color) in overlays.iter().zip(p.colors.overlays) {
                p.line(line, &scale, 1.5, color, window);
            }
            // Clear of the whole candle, which may stand for several bars.
            let around = |i: usize| candles.iter().find(|c| c.bars.contains(&i));
            p.masked(window, |window| {
                let of_asset = run.report.trades.iter().filter(|t| t.asset == asset);
                for t in of_asset {
                    let entry = run.index_of(t.entry_ts);
                    if let Some(c) = around(entry) {
                        p.triangle(point(p.x(entry as f64), p.y(&scale, c.low) + px(5.0)), true, window);
                    }
                    if let Some(ts) = t.exit_ts {
                        let exit = run.index_of(ts);
                        if let Some(c) = around(exit) {
                            p.triangle(point(p.x(exit as f64), p.y(&scale, c.high) - px(5.0)), false, window);
                        }
                    }
                }
            });
            p.mouse_value(&scale, price, window, cx);
        })
    }

    fn volume_pane(&self, asset: Asset) -> impl IntoElement {
        let run = self.run.clone();
        self.canvas(move |p, window, cx| {
            let candles = p.candles(&run, asset);
            let Some((_, top)) = plot::extent(candles.iter().map(|c| c.volume)) else { return };
            let scale = Scale::new((0.0, top.max(1.0)), false, 0.0);
            p.axis(&scale, compact, window, cx);
            p.crosshair(window);
            p.masked(window, |window| {
                for c in &candles {
                    let color = if c.close >= c.open { p.colors.up } else { p.colors.down };
                    let (left, right) = p.candle_edges(&c.bars);
                    let corners = (point(left, p.y(&scale, c.volume)), point(right, p.area.bottom()));
                    window.paint_quad(fill(Bounds::from_corners(corners.0, corners.1), color.opacity(0.5)));
                }
            });
        })
    }

    fn date_axis(&self) -> impl IntoElement {
        let run = self.run.clone();
        self.canvas(move |p, window, cx| p.dates(run.dates(), window, cx))
    }

    /// The line above a plot: what it shows, and the values at the mouse or,
    /// without one, at the last bar. It doubles as the legend.
    fn readout(&self, title: impl Into<SharedString>, colors: &Palette) -> Div {
        h_flex()
            .h(px(26.0))
            .flex_none()
            .gap_4()
            .overflow_hidden()
            .whitespace_nowrap()
            .text_size(px(12.0))
            .text_color(colors.muted)
            .child(div().text_color(colors.ink).font_weight(FontWeight::MEDIUM).child(title.into()))
    }

    fn returns(&self, colors: &Palette) -> Div {
        let run = &self.run;
        let i = self.hovered().unwrap_or(run.len() - 1);
        let pair = |strategy: f64, benchmark: Option<f64>| {
            let own = keyed(line_key(colors.ink), format!("{} {}", self.name, percent(strategy, 1)), colors);
            let other = run.benchmark.as_ref().zip(benchmark).map(|(b, v)| {
                keyed(line_key(colors.benchmark), format!("{} {}", b.name, percent(v, 1)), colors)
            });
            std::iter::once(own).chain(other)
        };
        let benchmark = run.benchmark.as_ref();
        let held = run.held(i);
        let cash = 1.0 - held.iter().map(|h| h.1).sum::<f32>();
        let mut shares: Vec<_> = held
            .iter()
            .map(|(a, w)| {
                let symbol = run.symbol(*a);
                let text = format!("{symbol} {:.0}%", w * 100.0);
                keyed(swatch(colors.class(Class::of(symbol))), text, colors)
            })
            .collect();
        if cash >= 0.01 {
            shares.push(keyed(
                swatch(colors.class(Class::Cash)),
                format!("현금 {:.0}%", cash * 100.0),
                colors,
            ));
        }
        v_flex()
            .size_full()
            .child(
                self.readout("누적 수익률", colors)
                    .children(pair(run.growth[i] - 1.0, benchmark.map(|b| b.growth[i] - 1.0))),
            )
            .child(pane(3.0, self.growth_pane()))
            .child(
                self.readout("고점 대비 낙폭", colors)
                    .children(pair(run.drawdown[i], benchmark.map(|b| b.drawdown[i]))),
            )
            .child(pane(1.0, self.drawdown_pane()))
            .child(self.readout("보유 비중", colors).children(shares))
            .child(pane(0.8, self.holdings_pane()))
    }

    fn price(&self, asset: Asset, colors: &Palette) -> Div {
        let run = &self.run;
        let i = self.hovered().unwrap_or(run.len() - 1);
        let width = self.plot.get().size.width.as_f32();
        let group = plot::candle_size(self.view.bars().len(), max_candles(width));
        let candle = plot::candles(i..i + 1, group, run.len(), |i| run.bar(asset, i)).pop().expect("one bar");
        let unit = match group {
            1 => "일봉".to_string(),
            n => format!("{n}일봉"),
        };
        let part = |name: &str, v: f64| {
            h_flex().gap_1().child(name.to_string()).child(div().text_color(colors.ink).child(price(v)))
        };
        let overlays = run.overlays.iter().zip(colors.overlays).map(|((name, values), color)| {
            let value = if values[i].is_nan() { "-".into() } else { price(values[i]) };
            keyed(line_key(color), format!("{name} {value}"), colors)
        });
        v_flex()
            .size_full()
            .child(
                self.readout(format!("{} {unit}", run.symbol(asset)), colors)
                    .child(part("시", candle.open))
                    .child(part("고", candle.high))
                    .child(part("저", candle.low))
                    .child(part("종", candle.close))
                    .children(overlays)
                    .child(keyed(triangle_key(true, colors.ink), "진입".into(), colors))
                    .child(keyed(triangle_key(false, colors.ink), "청산".into(), colors))
                    .child(keyed(
                        swatch(colors.class(Class::of(run.symbol(asset))).opacity(0.3)),
                        "보유 구간".into(),
                        colors,
                    )),
            )
            .child(pane(4.0, self.price_pane(asset)))
            .child(
                self.readout("거래량", colors)
                    .child(div().text_color(colors.ink).child(compact(candle.volume))),
            )
            .child(pane(1.0, self.volume_pane(asset)))
    }
}

impl Render for Chart {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = Palette::of(cx);
        let panes = match self.mode {
            Mode::Returns => self.returns(&colors),
            Mode::Price(asset) => self.price(asset, &colors),
        };
        v_flex()
            .id("chart")
            .size_full()
            .cursor(if self.drag.is_some() { CursorStyle::ClosedHand } else { CursorStyle::Crosshair })
            .on_mouse_move(cx.listener(Self::mouse_moved))
            .on_hover(cx.listener(|this, inside: &bool, _, cx| {
                if !inside {
                    this.mouse = None;
                    this.drag = None;
                    cx.notify();
                }
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, e: &MouseDownEvent, _, cx| {
                    if e.click_count == 2 {
                        this.set_period(Period::All, cx);
                    } else {
                        this.drag = Some((e.position.x, this.view));
                    }
                }),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.drag = None;
                    cx.notify();
                }),
            )
            .on_scroll(cx.listener(Self::scrolled))
            .on_pinch(cx.listener(|this, e: &PinchEvent, _, cx| {
                let anchor = this.across(e.position.x).clamp(0.0, 1.0);
                this.change_view(cx, |v| v.zoom(f64::from(-e.delta).exp(), anchor));
            }))
            .child(div().flex_1().min_h_0().child(panes))
            .child(div().h(px(DATE_AXIS_HEIGHT)).flex_none().child(self.date_axis()))
    }
}

fn pane(share: f32, plot: impl IntoElement) -> Div {
    div().flex_basis(px(0.0)).flex_grow(share).min_h_0().child(plot)
}

/// What a plot needs to put bars and values on the screen.
pub(crate) struct Painter {
    /// Axis labels excluded.
    pub area: Bounds<Pixels>,
    pub view: Viewport,
    pub colors: Palette,
    pub hovered: Option<usize>,
    pub mouse: Option<Point<Pixels>>,
}

impl Painter {
    /// Middle of bar `i`; subtract a half for its left edge.
    pub fn x(&self, i: f64) -> Pixels {
        self.area.left() + self.area.size.width * self.view.x(i) as f32
    }

    pub fn y(&self, scale: &Scale, value: f64) -> Pixels {
        self.area.top() + self.area.size.height * scale.y(value) as f32
    }

    fn thin(&self, values: &[f64]) -> Vec<(usize, f64)> {
        plot::thin(values, self.view.bars(), self.area.size.width.as_f32() as usize)
    }

    fn candles(&self, run: &Run, asset: Asset) -> Vec<plot::Candle> {
        let bars = self.view.bars();
        let size = plot::candle_size(bars.len(), max_candles(self.area.size.width.as_f32()));
        plot::candles(bars, size, run.len(), |i| run.bar(asset, i))
    }

    fn candle_edges(&self, bars: &Range<usize>) -> (Pixels, Pixels) {
        let (left, right) = (self.x(bars.start as f64 - 0.5), self.x(bars.end as f64 - 0.5));
        let gap = ((right - left) * 0.15).max(px(0.5));
        (left + gap, (right - gap).max(left + gap + px(1.0)))
    }

    fn masked(&self, window: &mut Window, f: impl FnOnce(&mut Window)) {
        window.with_content_mask(Some(ContentMask { bounds: self.area }), f);
    }

    pub fn axis(&self, scale: &Scale, label: impl Fn(f64) -> String, window: &mut Window, cx: &mut App) {
        let count = (self.area.size.height.as_f32() / 44.0).clamp(2.0, 8.0) as usize;
        for v in scale.ticks(count) {
            let y = self.y(scale, v);
            let line = Bounds::new(point(self.area.left(), y), size(self.area.size.width, px(1.0)));
            window.paint_quad(fill(line, self.colors.grid));
            let text = shape(label(v), self.colors.muted, window);
            let at = point(self.area.right() + px(8.0), y - px(7.0));
            let _ = text.paint(at, px(14.0), TextAlign::Left, None, window, cx);
        }
    }

    pub fn line(&self, points: &[(usize, f64)], scale: &Scale, width: f32, color: Hsla, window: &mut Window) {
        let mut path = PathBuilder::stroke(px(width));
        for (n, &(i, v)) in points.iter().enumerate() {
            let at = point(self.x(i as f64), self.y(scale, v));
            if n == 0 { path.move_to(at) } else { path.line_to(at) }
        }
        if points.len() > 1
            && let Ok(path) = path.build()
        {
            self.masked(window, |window| window.paint_path(path, color));
        }
    }

    /// Between the line and `base`.
    fn area(&self, points: &[(usize, f64)], scale: &Scale, base: f64, color: Hsla, window: &mut Window) {
        let (Some(first), Some(last)) = (points.first(), points.last()) else { return };
        let mut path = PathBuilder::fill();
        path.move_to(point(self.x(first.0 as f64), self.y(scale, base)));
        for &(i, v) in points {
            path.line_to(point(self.x(i as f64), self.y(scale, v)));
        }
        path.line_to(point(self.x(last.0 as f64), self.y(scale, base)));
        path.close();
        if points.len() > 1
            && let Ok(path) = path.build()
        {
            self.masked(window, |window| window.paint_path(path, color));
        }
    }

    /// The date axis, in an area of its own below the plots.
    pub fn dates(&self, dates: &[NaiveDate], window: &mut Window, cx: &mut App) {
        let max = (self.area.size.width.as_f32() / 72.0) as usize;
        let y = self.area.top() + px(5.0);
        for (i, label) in plot::date_ticks(dates, self.view.bars(), max) {
            let line = shape(label, self.colors.muted, window);
            let x = self.x(i as f64) - line.width() / 2.0;
            if x >= self.area.left() && x + line.width() <= self.area.right() {
                let _ = line.paint(point(x, y), px(14.0), TextAlign::Left, None, window, cx);
            }
        }
        if let Some(i) = self.hovered {
            let line = shape(dates[i].format("%Y.%m.%d").to_string(), self.colors.background, window);
            let half = line.width() / 2.0 + px(6.0);
            let (left, right) = (self.area.left() + half, self.area.right() - half);
            let center = self.x(i as f64).clamp(left, right.max(left));
            let pill =
                Bounds::new(point(center - half, self.area.top() + px(3.0)), size(half * 2.0, px(18.0)));
            window.paint_quad(fill(pill, self.colors.ink).corner_radii(px(4.0)));
            let at = point(center - line.width() / 2.0, y);
            let _ = line.paint(at, px(14.0), TextAlign::Left, None, window, cx);
        }
    }

    pub fn crosshair(&self, window: &mut Window) {
        if let Some(i) = self.hovered {
            let at = point(self.x(i as f64) - px(0.5), self.area.top());
            let line = Bounds::new(at, size(px(1.0), self.area.size.height));
            window.paint_quad(fill(line, self.colors.muted.opacity(0.6)));
        }
    }

    /// A horizontal line at the mouse with its value on the axis.
    pub fn mouse_value(
        &self,
        scale: &Scale,
        label: impl Fn(f64) -> String,
        window: &mut Window,
        cx: &mut App,
    ) {
        let Some(mouse) = self.mouse.filter(|m| self.area.contains(m)) else { return };
        let line = Bounds::new(point(self.area.left(), mouse.y), size(self.area.size.width, px(1.0)));
        window.paint_quad(fill(line, self.colors.muted.opacity(0.6)));
        let y = f64::from((mouse.y - self.area.top()).as_f32() / self.area.size.height.as_f32());
        let text = shape(label(scale.value(y)), self.colors.background, window);
        let pill = Bounds::new(
            point(self.area.right() + px(2.0), mouse.y - px(9.0)),
            size(text.width() + px(12.0), px(18.0)),
        );
        window.paint_quad(fill(pill, self.colors.ink).corner_radii(px(4.0)));
        let at = point(pill.left() + px(6.0), mouse.y - px(7.0));
        let _ = text.paint(at, px(14.0), TextAlign::Left, None, window, cx);
    }

    /// Pointing up from below (entry) or down from above (exit), ringed so it
    /// stays readable on top of candles.
    fn triangle(&self, tip: Point<Pixels>, up: bool, window: &mut Window) {
        paint_triangle(
            tip + point(px(0.0), px(if up { -2.0 } else { 2.0 })),
            7.0,
            up,
            self.colors.background,
            window,
        );
        paint_triangle(tip, 4.5, up, self.colors.ink, window);
    }
}

fn paint_triangle(tip: Point<Pixels>, half: f32, up: bool, color: Hsla, window: &mut Window) {
    let height = px(half * 1.7) * if up { 1.0 } else { -1.0 };
    let mut path = PathBuilder::fill();
    path.move_to(tip);
    path.line_to(tip + point(px(half), height));
    path.line_to(tip + point(px(-half), height));
    path.close();
    if let Ok(path) = path.build() {
        window.paint_path(path, color);
    }
}

/// Black or white, whichever contrasts more.
pub(crate) fn readable_on(color: Hsla) -> Hsla {
    let c = Rgba::from(color);
    let linear = |v: f32| if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) };
    let luminance = 0.2126 * linear(c.r) + 0.7152 * linear(c.g) + 0.0722 * linear(c.b);
    if luminance > 0.18 { black() } else { white() }
}

/// At least 4 pixels per candle.
fn max_candles(width: f32) -> usize {
    (width / 4.0).max(1.0) as usize
}

/// Holdings as bands stacked to 100%, cash at the bottom.
#[allow(clippy::too_many_arguments)]
fn paint_blocks(
    run: &Run,
    bars: Range<usize>,
    x: impl Fn(usize) -> Pixels,
    area: Bounds<Pixels>,
    colors: Palette,
    labels: bool,
    window: &mut Window,
    cx: &mut App,
) {
    window.paint_quad(fill(area, colors.class(Class::Cash).opacity(0.35)));
    let visible = run.blocks.iter().filter(|b| b.bars.start < bars.end && b.bars.end > bars.start);
    for block in visible {
        let (left, right) = (x(block.bars.start), x(block.bars.end));
        // A gap where the assets change, if there is room for one.
        let gap = px(if block.switches && right - left > px(4.0) { 1.0 } else { 0.0 });
        let mut order: Vec<_> =
            block.weights.iter().map(|(a, w)| (Class::of(run.symbol(*a)), *a, *w)).collect();
        order.sort_by_key(|o| o.0);
        let mut top = area.top();
        for (n, (class, asset, weight)) in order.iter().enumerate() {
            let height = area.size.height * weight.min(1.0);
            let between = px(if n + 1 < order.len() && height > px(4.0) { 1.0 } else { 0.0 });
            let bottom = (top + height).min(area.bottom());
            let band = Bounds::from_corners(point(left, top), point(right - gap, bottom - between));
            window.paint_quad(fill(band, colors.class(*class)));
            if labels && height > px(16.0) {
                let ink = readable_on(colors.class(*class));
                let text = shape(run.symbol(*asset).to_string(), ink, window);
                // Centered on the part that is on screen.
                let (from, to) = (left.max(area.left()), right.min(area.right()));
                if text.width() + px(8.0) < to - from {
                    let at = point(from + (to - from - text.width()) / 2.0, top + (height - px(14.0)) / 2.0);
                    let _ = text.paint(at, px(14.0), TextAlign::Left, None, window, cx);
                }
            }
            top = bottom;
        }
    }
}

/// The gallery picture: growth against the benchmark on a scale shared by the
/// cards, over a strip of what was held.
pub fn thumbnail(run: Arc<Run>, range: (f64, f64)) -> impl IntoElement {
    let strip = run.clone();
    let growth = canvas(
        |_, _, _| (),
        move |area, _, window, cx| {
            let view = Viewport::all(run.len());
            let p = Painter { area, view, colors: Palette::of(cx), hovered: None, mouse: None };
            let scale = Scale::new(range, true, 0.04);
            let start = Bounds::new(point(area.left(), p.y(&scale, 1.0)), size(area.size.width, px(1.0)));
            window.paint_quad(fill(start, p.colors.grid));
            if let Some(b) = &run.benchmark {
                p.line(&p.thin(&b.growth), &scale, 1.0, p.colors.benchmark, window);
            }
            p.line(&p.thin(&run.growth), &scale, 1.5, p.colors.ink, window);
        },
    );
    let strip = canvas(
        |_, _, _| (),
        move |area, _, window, cx| {
            let x = |i: usize| area.left() + area.size.width * (i as f32 / strip.len() as f32);
            paint_blocks(&strip, 0..strip.len(), x, area, Palette::of(cx), false, window, cx);
        },
    );
    v_flex().gap_2().child(growth.w_full().h(px(108.0))).child(strip.w_full().h(px(18.0)))
}

fn shape(text: impl Into<SharedString>, color: Hsla, window: &mut Window) -> ShapedLine {
    let text = text.into();
    let run = TextRun {
        len: text.len(),
        font: window.text_style().font(),
        color,
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    window.text_system().shape_line(text, LABEL, &[run], None)
}

pub(crate) fn keyed(key: impl IntoElement, text: String, colors: &Palette) -> Div {
    h_flex().gap_1p5().flex_none().child(key).child(div().text_color(colors.ink).child(text))
}

pub(crate) fn line_key(color: Hsla) -> Div {
    div().w(px(12.0)).h(px(2.0)).rounded_full().bg(color)
}

pub fn swatch(color: Hsla) -> Div {
    div().size(px(9.0)).rounded(px(2.0)).bg(color)
}

fn triangle_key(up: bool, color: Hsla) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |b, _, window, _| {
            let y = if up { b.top() } else { b.bottom() };
            paint_triangle(point(b.center().x, y), 4.5, up, color, window);
        },
    )
    .w(px(9.0))
    .h(px(8.0))
}

pub fn percent(v: f64, digits: usize) -> String {
    let v = v * 100.0;
    // Rounding must not leave a "-0%".
    let v = if v.abs() < 0.5 * 10f64.powi(-(digits as i32)) { 0.0 } else { v };
    let sign = if v > 0.0 { "+" } else { "" };
    format!("{sign}{v:.digits$}%")
}

fn price(v: f64) -> String {
    if v >= 1000.0 { thousands(v) } else { format!("{v:.2}") }
}

pub fn thousands(v: f64) -> String {
    let digits = format!("{:.0}", v.abs());
    let mut out = String::new();
    for (i, d) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(d);
    }
    if v < 0.0 && digits != "0" { format!("-{out}") } else { out }
}

fn compact(v: f64) -> String {
    match v {
        v if v >= 1e8 => format!("{:.1}억", v / 1e8),
        v if v >= 1e4 => format!("{}만", thousands(v / 1e4)),
        v => thousands(v),
    }
}

#[cfg(test)]
mod tests {
    // Not `*`: that would bring in the GUI kit's own `test`.
    use super::{compact, percent, thousands};

    #[test]
    fn numbers() {
        assert_eq!(percent(1.0234, 1), "+102.3%");
        assert_eq!(percent(-0.0001, 1), "0.0%");
        assert_eq!(percent(-0.123, 0), "-12%");
        assert_eq!([0.0, 999.0, 1000.0, -1234567.0].map(thousands), ["0", "999", "1,000", "-1,234,567"]);
        assert_eq!([5000.0, 27_000_000.0, 1.234e8].map(compact), ["5,000", "2,700만", "1.2억"]);
    }
}
