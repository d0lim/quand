//! The research screen: parameter studies from the `research/` folder.

use crate::catalog::{StrategyId, entry};
use crate::chart::{percent, readable_on};
use crate::colors::Palette;
use crate::curves::Curves;
use crate::plot;
use crate::research::{self, Axis, Metric, Verdict};
use clap::ValueEnum;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::clipboard::Clipboard;
use gpui_kit::component::resizable::{h_resizable, resizable_panel};
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::skeleton::Skeleton;
use gpui_kit::component::tab::{Tab, TabBar};
use gpui_kit::component::{ActiveTheme, Sizable, StyledExt, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use quand_cli::strategies::{Allocation, Params};
use quand_cli::study::{self, Metrics, RankBy, Session};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Widths of the rank and figure columns.
const RANK: f32 = 44.0;
const FIGURE: f32 = 58.0;

pub struct Research {
    /// Where the studies are.
    dir: PathBuf,
    /// Where the prices are, as for the gallery.
    data: PathBuf,
    studies: Vec<PathBuf>,
    open: Option<PathBuf>,
    /// `None` until the backtests have run.
    session: Option<Result<Shown, String>>,
    metric: Metric,
    /// Replacing it drops, and so cancels, the previous one.
    work: Task<()>,
}

struct Shown {
    session: Arc<Session>,
    curves: Entity<Curves>,
    /// Rank of the picked variant, from 0.
    picked: usize,
    axes: Vec<Axis>,
    /// Which axes the grid shows as rows and columns.
    grid: (usize, usize),
}

impl Research {
    pub fn new(dir: PathBuf, data: PathBuf) -> Self {
        Research {
            dir,
            data,
            studies: Vec::new(),
            open: None,
            session: None,
            metric: Metric::Sharpe,
            work: Task::ready(()),
        }
    }

    pub fn set_data(&mut self, data: PathBuf) {
        self.data = data;
        self.session = None;
    }

    /// Reads the folder again and reruns the open study. What is on screen
    /// stays until the new results are there.
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        self.studies = research::studies(&self.dir);
        if !self.open.as_ref().is_some_and(|open| self.studies.contains(open)) {
            self.open = self.studies.first().cloned();
            self.session = None;
        }
        cx.notify();
        let Some(study) = self.open.clone() else { return };
        let data = self.data.join("us");
        self.work = cx.spawn(async move |this, cx| {
            let work = cx.background_spawn(async move { study::session(&study, &data) });
            let session = work.await.map_err(|e| format!("{e:#}"));
            let _ = this.update(cx, |this, cx| this.show(session, cx));
        });
    }

    fn show(&mut self, session: anyhow::Result<Session, String>, cx: &mut Context<Self>) {
        let before = match &self.session {
            Some(Ok(shown)) => {
                Some((shown.session.results.variants[shown.picked].params.clone(), shown.grid))
            }
            _ => None,
        };
        if before.is_none()
            && let Ok(session) = &session
        {
            self.metric = match session.results.rank_by {
                RankBy::Cagr => Metric::Cagr,
                RankBy::Sharpe | RankBy::Calmar => Metric::Sharpe,
            };
        }
        self.session = Some(session.map(|session| {
            let r = &session.results;
            let axes = research::axes(&r.variants);
            // Keep the picked variant even if its rank has changed.
            let same = before.as_ref().and_then(|b| r.variants.iter().position(|v| v.params == b.0));
            let picked = same.unwrap_or(0);
            let grid = before.map(|b| b.1).filter(|g| g.0.max(g.1) < axes.len()).unwrap_or((0, 1));
            let curves = cx.new(|cx| {
                let mut curves = Curves::new(r);
                curves.pick(picked, cx);
                curves
            });
            Shown { curves, picked, axes, grid, session: Arc::new(session) }
        }));
        cx.notify();
    }

    fn pick(&mut self, rank: usize, cx: &mut Context<Self>) {
        if let Some(Ok(shown)) = &mut self.session {
            shown.picked = rank;
            shown.curves.update(cx, |curves, cx| curves.pick(rank, cx));
            cx.notify();
        }
    }

    fn sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let rows = self.studies.iter().enumerate().map(|(i, path)| {
            let path = path.clone();
            let on = self.open.as_ref() == Some(&path);
            div()
                .id(("study", i))
                .tab_index(0)
                .role(Role::Button)
                .px_2()
                .py_1()
                .rounded(theme.radius)
                .truncate()
                .text_size(px(13.0))
                .cursor_pointer()
                .when(on, |s| s.bg(theme.muted).font_weight(FontWeight::MEDIUM))
                .when(!on, |s| s.hover(|s| s.bg(theme.muted.opacity(0.5))))
                .focus_visible(|s| s.bg(theme.muted))
                .child(name(&path))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if this.open.as_ref() != Some(&path) {
                        this.open = Some(path.clone());
                        this.session = None;
                        this.refresh(cx);
                    }
                }))
        });
        v_flex()
            .id("studies")
            .w(px(168.0))
            .flex_none()
            .h_full()
            .p_3()
            .gap_1()
            .border_r_1()
            .border_color(theme.border)
            .overflow_y_scrollbar()
            .children(rows)
    }

    fn empty(&self, cx: &App) -> Div {
        let path = self.dir.display().to_string();
        v_flex().p_6().gap_2().child(div().font_semibold().child("연구가 없습니다")).child(
            div().text_size(px(13.0)).text_color(cx.theme().muted_foreground).child(format!(
                "{path}/<이름>/study.toml을 만들면 여기에 나옵니다. 쓰는 법은 README의 전략 연구를 보세요."
            )),
        )
    }

    fn failed(&self, error: &str, cx: &mut Context<Self>) -> Div {
        let theme = cx.theme();
        v_flex().p_6().child(
            v_flex()
                .p_4()
                .gap_3()
                .rounded(theme.radius_lg)
                .border_1()
                .border_color(theme.border)
                .bg(theme.muted)
                .child(div().font_semibold().child("연구를 실행하지 못했습니다"))
                .child(
                    div()
                        .font_family(theme.mono_font_family.clone())
                        .text_size(px(12.0))
                        .children(error.lines().map(|l| div().child(l.to_string()))),
                )
                .child(
                    h_flex().child(
                        Button::new("again")
                            .small()
                            .primary()
                            .label("다시 실행")
                            .on_click(cx.listener(|this, _, _, cx| this.refresh(cx))),
                    ),
                ),
        )
    }

    fn overview(&self, shown: &Shown, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = Palette::of(cx);
        let r = &shown.session.results;
        let strategy = Allocation::from_str(&r.strategy, false).ok().map(|a| entry(StrategyId::Etf(a)).name);
        let costs = [("수수료", r.costs.fee), ("매도세", r.costs.sell_tax), ("슬리피지", r.costs.slippage)];
        let costs = costs.into_iter().chain([("배당세", r.costs.dividend_tax)]).filter(|c| c.1 > 0.0);
        let costs: Vec<_> = costs.map(|(n, v)| format!("{n} {}%", trim(v * 100.0))).collect();
        let facts = [
            strategy.unwrap_or(&r.strategy).to_string(),
            format!("{} - {}", r.from.format("%Y.%m.%d"), r.to.format("%Y.%m.%d")),
            format!("후보 {}개, {} 순", r.variants.len(), research::rank_label(r.rank_by)),
            if costs.is_empty() { "비용 없음".into() } else { costs.join(", ") },
            format!("지금까지 {}가지 시도", r.tried),
        ];
        let title = self.open.as_deref().map(name).unwrap_or_default();
        v_flex().id("overview").size_full().overflow_y_scrollbar().child(
            v_flex()
                .px_6()
                .py_5()
                .gap_5()
                .child(
                    v_flex().gap_1().child(div().text_size(px(22.0)).font_semibold().child(title)).child(
                        h_flex()
                            .flex_wrap()
                            .gap_x_4()
                            .text_size(px(13.0))
                            .text_color(colors.muted)
                            .children(facts),
                    ),
                )
                .children(self.walk_forward(shown, cx))
                .child(div().h(px(320.0)).flex_none().child(shown.curves.clone()))
                .children(self.grid(shown, cx))
                .child(self.holdout(shown, cx)),
        )
    }

    /// Whether the ranking is worth anything, first thing on the page.
    fn walk_forward(&self, shown: &Shown, cx: &App) -> Option<impl IntoElement> {
        let r = &shown.session.results;
        let walk = r.walk_forward.as_ref()?;
        let (chosen, published) = (percent(walk.chosen.cagr, 1), percent(walk.published.cagr, 1));
        let (headline, meaning) = match research::verdict(r) {
            Verdict::Hurt => {
                ("과거 1등을 따라가면 원래 값보다 나빴습니다", "이 순위만 보고 값을 바꿀 근거는 없습니다.")
            }
            Verdict::Helped => (
                "과거 1등을 따라가도 원래 값보다 나았습니다",
                "순위가 다음 구간에도 어느 정도 이어졌습니다. 숨긴 기간에서 한 번 더 확인하세요.",
            ),
            Verdict::Same => {
                ("과거 1등을 따라가도 원래 값과 비슷했습니다", "값을 바꿔서 얻는 것이 없습니다.")
            }
        };
        let text = format!(
            "구간마다 그 전까지 1등이던 값을 골랐다면 연 {chosen}, 원래 값은 연 {published}입니다. {meaning}"
        );
        let rows = [
            ("그때까지 1등", &walk.chosen),
            ("원래 값", &walk.published),
            (&r.benchmark_name.to_uppercase(), &walk.benchmark),
        ];
        let period = format!("{}부터", walk.from.format("%Y.%m.%d"));
        Some(section(headline, text, cx).child(three(period, rows, cx)))
    }

    fn grid(&self, shown: &Shown, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let (theme, colors) = (cx.theme(), Palette::of(cx));
        let row = shown.axes.get(shown.grid.0)?;
        let column = shown.axes.get(shown.grid.1);
        let metric = self.metric;
        let cells = research::grid(&shown.session.results.variants, row, column, metric);
        let range = plot::extent(cells.iter().flatten().flatten().map(|c| c.value));
        let (low, high) = range.unwrap_or((0.0, 1.0));
        let picked = &shown.session.results.variants[shown.picked].params;
        let published = &shown.session.results.published.params;
        let at = |params: &Params, r: usize, c: usize| {
            params[&row.name] == row.values[r] && column.is_none_or(|a| params[&a.name] == a.values[c])
        };
        let head = |text: String| div().w(px(76.0)).flex_none().text_center().child(text);
        let side = |text: String| div().w(px(96.0)).flex_none().pr_2().text_right().truncate().child(text);
        let table = cells.iter().enumerate().map(|(r, line)| {
            h_flex().child(side(research::value_text(&row.values[r]))).children(line.iter().enumerate().map(
                |(c, cell)| {
                    let id = ElementId::Name(format!("cell-{r}-{c}").into());
                    let tile = div().id(id).w(px(76.0)).h(px(30.0)).flex_none().rounded(px(5.0));
                    let Some(cell) = cell else {
                        return tile.p(px(3.0)).child(div().size_full().rounded(px(2.0)).bg(theme.muted));
                    };
                    let color = colors.ramp((cell.value - low) / (high - low).max(1e-12));
                    let best = cell.best;
                    let star = if at(published, r, c) { "*" } else { "" };
                    // The ring stands off the fill, or it would drown in the strongest color.
                    let ring = if at(picked, r, c) { colors.ink } else { transparent_black() };
                    tile.p(px(1.0))
                        .border_2()
                        .border_color(ring)
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| this.pick(best, cx)))
                        .child(
                            div()
                                .size_full()
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded(px(2.0))
                                .bg(color)
                                .text_color(readable_on(color))
                                .child(format!("{}{star}", figure(metric, cell.value))),
                        )
                },
            ))
        });
        let table: Vec<_> = table.collect();
        let columns = match column {
            Some(axis) => axis.values.iter().map(research::value_text).collect(),
            None => vec![String::new()],
        };
        let names = match column {
            Some(axis) => format!("세로 {}, 가로 {}", row.name, axis.name),
            None => row.name.clone(),
        };
        let more = if shown.axes.len() > 2 { ". 나머지 파라미터는 중앙값" } else { "" };
        let steps = (0..7).map(|i| {
            let color = colors.ramp((f64::from(i) + 0.5) / 7.0);
            div().w(px(14.0)).h(px(9.0)).bg(color)
        });
        let legend = h_flex()
            .gap_2()
            .child(figure(metric, low))
            .child(h_flex().rounded(px(2.0)).overflow_hidden().children(steps))
            .child(figure(metric, high))
            .child(format!("{} 좋음, * 원래 값", darker(cx)));
        let selected = Metric::ALL.iter().position(|m| m.0 == metric).unwrap_or(0);
        Some(
            v_flex()
                .gap_3()
                .text_size(px(12.0))
                .child(
                    h_flex()
                        .justify_between()
                        .flex_wrap()
                        .gap_2()
                        .child(
                            h_flex()
                                .gap_3()
                                .child(div().text_size(px(14.0)).font_semibold().child("파라미터별 성과"))
                                .child(div().text_color(colors.muted).child(format!("{names}{more}"))),
                        )
                        .child(
                            TabBar::new("metric")
                                .segmented()
                                .small()
                                .selected_index(selected)
                                .children(Metric::ALL.map(|m| Tab::new().label(m.1)))
                                .on_click(cx.listener(|this, i: &usize, _, cx| {
                                    this.metric = Metric::ALL[*i].0;
                                    cx.notify();
                                })),
                        ),
                )
                .when(shown.axes.len() > 2, |page| page.child(self.axis_choice(shown, cx)))
                .child(
                    div().id("grid").w_full().overflow_x_scroll().child(
                        v_flex()
                            .child(
                                h_flex()
                                    .text_color(colors.muted)
                                    .child(side(String::new()))
                                    .children(columns.into_iter().map(head)),
                            )
                            .children(table),
                    ),
                )
                .child(div().text_color(colors.muted).child(legend)),
        )
    }

    /// Only needed when more than two parameters were varied.
    fn axis_choice(&self, shown: &Shown, cx: &mut Context<Self>) -> impl IntoElement {
        let bar = |id: &'static str, label: &'static str, on: usize, rows: bool| {
            h_flex().gap_2().child(label).child(
                TabBar::new(id)
                    .segmented()
                    .small()
                    .selected_index(on)
                    .children(shown.axes.iter().map(|a| Tab::new().label(a.name.clone())))
                    .on_click(cx.listener(move |this, i: &usize, _, cx| {
                        if let Some(Ok(shown)) = &mut this.session {
                            let (row, column) = shown.grid;
                            // Choosing the other one's axis swaps the two.
                            shown.grid = match rows {
                                true => (*i, if *i == column { row } else { column }),
                                false => (if *i == row { column } else { row }, *i),
                            };
                            cx.notify();
                        }
                    })),
            )
        };
        h_flex().flex_wrap().gap_x_5().gap_y_2().child(bar("rows", "세로", shown.grid.0, true)).child(bar(
            "columns",
            "가로",
            shown.grid.1,
            false,
        ))
    }

    fn holdout(&self, shown: &Shown, cx: &App) -> Div {
        let r = &shown.session.results;
        let from = r.holdout.format("%Y.%m.%d");
        if let (Some(opening), Some(h)) = (&shown.session.opening, &shown.session.holdout) {
            let text = format!(
                "{}에 {}로 확인했습니다. 이 뒤에 고른 값은 이 기간으로 검증할 수 없습니다.",
                opening.on.format("%Y.%m.%d"),
                params_text(&h.params, &shown.axes),
            );
            let rows = [
                ("고른 값", &h.chosen),
                ("원래 값", &h.published),
                (&r.benchmark_name.to_uppercase(), &h.benchmark),
            ];
            let period = format!("{from} - {}", h.to.format("%Y.%m.%d"));
            return section("숨겼던 기간의 결과", text, cx).child(three(period, rows, cx));
        }
        if let Some(opening) = &shown.session.opening {
            let text = format!("{}에 {} 전략으로 이미 열었습니다.", opening.on, opening.strategy);
            return section("숨긴 기간", text, cx);
        }
        let study = self.open.as_deref().map(short_path).unwrap_or_default();
        let command = format!("cargo run --release -- study \"{study}\" --open-holdout {}", shown.picked + 1);
        section(
            format!("{from}부터는 숨겨 두었습니다"),
            format!(
                "위 숫자에는 들어 있지 않습니다. 값을 하나로 정한 뒤, 마지막에 한 번만 확인하세요. \
                 아래는 지금 고른 {}위를 확인하는 명령입니다.",
                shown.picked + 1
            ),
            cx,
        )
        .child(
            h_flex()
                .gap_2()
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .font_family(cx.theme().mono_font_family.clone())
                        .text_size(px(12.0))
                        .child(command.clone()),
                )
                .child(Clipboard::new("copy-holdout").value(command)),
        )
    }

    fn ranking(&self, shown: &Shown, cx: &mut Context<Self>) -> impl IntoElement {
        let (theme, colors) = (cx.theme(), Palette::of(cx));
        let session = shown.session.clone();
        let r = &session.results;
        let widths: Vec<f32> = shown.axes.iter().map(column_width).collect();
        let total: f32 =
            RANK + widths.iter().sum::<f32>() + FIGURE * (3 + r.folds.len()) as f32 + 2.0 * PADDING;
        let head = h_flex()
            .h(px(34.0))
            .px(px(PADDING))
            .flex_none()
            .text_size(px(12.0))
            .text_color(colors.muted)
            .border_b_1()
            .border_color(theme.border)
            .child(cell(RANK, "순위".into()))
            .children(shown.axes.iter().zip(&widths).map(|(a, w)| cell(*w, a.name.clone()).text_right()))
            .children(["샤프", "연수익률", "최대 낙폭"].map(|t| cell(FIGURE, t.into()).text_right()))
            .children(
                r.folds.iter().map(|f| cell(FIGURE, format!("{}~", f.from.format("%y.%m"))).text_right()),
            );
        let (axes, picked) = (shown.axes.clone(), shown.picked);
        let rows = uniform_list(
            "variants",
            r.variants.len(),
            cx.processor(move |_, range: std::ops::Range<usize>, _, cx| {
                let (theme, colors) = (cx.theme(), Palette::of(cx));
                let r = &session.results;
                let row =
                    |i: usize| {
                        let v = &r.variants[i];
                        let star = if v.params == r.published.params { "*" } else { "" };
                        let figures = [
                            format!("{:.2}", v.total.sharpe),
                            percent(v.total.cagr, 1),
                            percent(-v.total.max_drawdown, 1),
                        ];
                        h_flex()
                            .id(("variant", i))
                            .h(px(30.0))
                            .px(px(PADDING))
                            .w_full()
                            .text_size(px(13.0))
                            .border_b_1()
                            .border_color(theme.border)
                            .cursor_pointer()
                            .when(i == picked, |s| {
                                s.bg(colors.accent.opacity(0.14)).font_weight(FontWeight::SEMIBOLD)
                            })
                            .when(i != picked, |s| s.hover(|s| s.bg(theme.muted)))
                            .on_click(cx.listener(move |this, _, _, cx| this.pick(i, cx)))
                            .child(cell(RANK, format!("{}{star}", i + 1)))
                            .children(axes.iter().zip(&widths).map(|(a, w)| {
                                cell(*w, research::value_text(&v.params[&a.name])).text_right()
                            }))
                            .children(figures.map(|t| cell(FIGURE, t).text_right()))
                            .children(v.folds.iter().map(|f| {
                                cell(FIGURE, percent(f.cagr, 1)).text_right().text_color(colors.muted)
                            }))
                    };
                range.map(row).collect::<Vec<_>>()
            }),
        );
        v_flex()
            .size_full()
            .child(
                h_flex()
                    .flex_none()
                    .px(px(PADDING))
                    .pt_5()
                    .pb_2()
                    .gap_3()
                    .child(div().text_size(px(14.0)).font_semibold().child("후보 순위"))
                    .child(
                        div()
                            .text_size(px(12.0))
                            .text_color(colors.muted)
                            .child("오른쪽은 구간별 연수익률, * 원래 값"),
                    ),
            )
            .child(
                div()
                    .id("ranking")
                    .flex_1()
                    .min_h_0()
                    .overflow_x_scroll()
                    .child(v_flex().h_full().min_w(px(total)).child(head).child(rows.flex_1().min_h_0())),
            )
    }
}

const PADDING: f32 = 20.0;

fn name(path: &Path) -> String {
    path.file_name().unwrap_or_default().to_string_lossy().into_owned()
}

/// As typed in the repository, if that is where the study is.
fn short_path(study: &Path) -> String {
    let full = study.canonicalize().unwrap_or_else(|_| study.into());
    let root = full.ancestors().skip(1).find(|dir| dir.join("Cargo.toml").is_file());
    let short = root.and_then(|root| full.strip_prefix(root).ok()).unwrap_or(&full);
    short.display().to_string()
}

fn darker(cx: &App) -> &'static str {
    if cx.theme().is_dark() { "밝을수록" } else { "진할수록" }
}

fn trim(v: f64) -> String {
    let text = format!("{v:.3}");
    text.trim_end_matches('0').trim_end_matches('.').to_string()
}

fn figure(metric: Metric, v: f64) -> String {
    match metric {
        Metric::Sharpe => format!("{v:.2}"),
        Metric::Cagr | Metric::Drawdown => percent(v, 1),
    }
}

fn params_text(params: &Params, axes: &[Axis]) -> String {
    let shown = axes.iter().filter_map(|a| Some((a, params.get(&a.name)?)));
    shown.map(|(a, v)| format!("{} {}", a.name, research::value_text(v))).collect::<Vec<_>>().join(", ")
}

fn cell(width: f32, text: String) -> Div {
    div().w(px(width)).flex_none().truncate().child(text)
}

/// Wide enough for the name or the longest value, whichever is longer.
fn column_width(axis: &Axis) -> f32 {
    let longest = axis.values.iter().map(|v| research::value_text(v).len()).max().unwrap_or(0);
    longest.max(axis.name.len()) as f32 * 6.6 + 14.0
}

fn section(title: impl Into<SharedString>, text: String, cx: &App) -> Div {
    v_flex().gap_2().child(div().text_size(px(16.0)).font_semibold().child(title.into())).child(
        div().text_size(px(13.0)).line_height(px(20.0)).text_color(cx.theme().muted_foreground).child(text),
    )
}

/// A choice against the published values and the benchmark.
fn three(period: String, rows: [(&str, &Metrics); 3], cx: &App) -> Div {
    let colors = Palette::of(cx);
    let line = |cells: [String; 4]| {
        h_flex().py_1().children(cells.into_iter().enumerate().map(|(i, text)| {
            let cell = div().child(text);
            if i == 0 {
                cell.flex_1().min_w_0().truncate()
            } else {
                cell.flex_none().w(px(76.0)).text_right()
            }
        }))
    };
    v_flex()
        .w_full()
        .max_w(px(442.0))
        .text_size(px(13.0))
        .child(
            line([period, "샤프 지수".into(), "연수익률".into(), "최대 낙폭".into()])
                .text_size(px(12.0))
                .text_color(colors.muted)
                .border_b_1()
                .border_color(cx.theme().border),
        )
        .children(rows.into_iter().enumerate().map(|(i, (name, m))| {
            let sharpe = format!("{:.2}", m.sharpe);
            line([name.to_string(), sharpe, percent(m.cagr, 1), percent(-m.max_drawdown, 1)])
                .when(i == 0, |row| row.font_weight(FontWeight::SEMIBOLD))
                .when(i == 2, |row| row.text_color(colors.muted))
        }))
}

impl Render for Research {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let content = match &self.session {
            _ if self.studies.is_empty() => self.empty(cx).into_any_element(),
            None => v_flex().p_6().child(Skeleton::new().w_full().h(px(320.0))).into_any_element(),
            Some(Err(error)) => self.failed(error, cx).into_any_element(),
            Some(Ok(shown)) => h_resizable("research")
                .child(resizable_panel().size_range(px(420.0)..Pixels::MAX).child(self.overview(shown, cx)))
                .child(
                    resizable_panel()
                        .size(px(690.0))
                        .size_range(px(360.0)..px(1100.0))
                        .child(self.ranking(shown, cx)),
                )
                .into_any_element(),
        };
        h_flex()
            .size_full()
            .items_start()
            .when(!self.studies.is_empty(), |page| page.child(self.sidebar(cx)))
            .child(div().flex_1().min_w_0().h_full().child(content))
    }
}
