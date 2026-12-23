//! The window: a gallery of strategies, and one strategy up close.

use crate::backtest::{Datasets, Problem, Results, Run, Span};
use crate::catalog::{Entry, Kind, StrategyId, entry};
use crate::chart::{self, Chart, Mode, Period, percent, swatch, thousands};
use crate::colors::{Class, Palette};
use crate::plot;
use crate::research_view::Research;
use chrono::{Datelike, Months, NaiveDate};
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::clipboard::Clipboard;
use gpui_kit::component::date_picker::{DatePicker, DatePickerEvent, DatePickerState, DateRangePreset};
use gpui_kit::component::input::{Editor, EditorState, InputEvent, InputState, NumberInput};
use gpui_kit::component::resizable::{h_resizable, resizable_panel};
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::skeleton::Skeleton;
use gpui_kit::component::tab::{Tab, TabBar};
use gpui_kit::component::text::TextView;
use gpui_kit::component::{ActiveTheme, IconName, Selectable, Sizable, StyledExt, TitleBar, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use jiff::civil;
use quand_cli::strategies::Allocation;
use quand_core::{Asset, Costs, Report};
use std::path::PathBuf;
use std::sync::Arc;

actions!(quand, [Back, Quit, CloseWindow]);

pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("escape", Back, Some("Quand")),
        KeyBinding::new("cmd-[", Back, Some("Quand")),
        KeyBinding::new("cmd-w", CloseWindow, None),
        KeyBinding::new("cmd-q", Quit, None),
    ]);
}

const FETCH: &str = "TOSS_CLIENT_ID=... TOSS_CLIENT_SECRET=... cargo run --release -- fetch";
const CARD_WIDTH: f32 = 340.0;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Sort {
    Listed,
    Cagr,
    Drawdown,
    Volatility,
}

impl Sort {
    const ALL: [(Sort, &str); 4] = [
        (Sort::Listed, "기본 순서"),
        (Sort::Cagr, "연수익률"),
        (Sort::Drawdown, "낙폭 작은 순"),
        (Sort::Volatility, "변동성 작은 순"),
    ];

    /// Smaller comes first.
    fn key(self, report: &Report) -> f64 {
        match self {
            Sort::Listed => 0.0,
            Sort::Cagr => -report.cagr(),
            Sort::Drawdown => report.max_drawdown(),
            Sort::Volatility => report.volatility(),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Panel {
    About,
    Code,
    Trades,
}

impl Panel {
    const ALL: [(Panel, &str); 3] =
        [(Panel::About, "설명"), (Panel::Code, "코드"), (Panel::Trades, "매매 내역")];
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Gallery,
    Research,
}

impl Page {
    const ALL: [(Page, &str); 2] = [(Page::Gallery, "갤러리"), (Page::Research, "연구")];
}

struct Detail {
    id: StrategyId,
    panel: Panel,
    /// `None` if the backtest failed.
    chart: Option<Entity<Chart>>,
    code: SharedString,
    editor: Entity<EditorState>,
}

pub struct Quand {
    dir: PathBuf,
    /// `None` until the files have been read.
    data: Option<Arc<Datasets>>,
    results: Results,
    costs: Costs,
    fee: Entity<InputState>,
    dividend_tax: Entity<InputState>,
    /// `None` is the longest period that every strategy has.
    span: Option<Span>,
    period: Entity<DatePickerState>,
    kind: Option<Kind>,
    sort: Sort,
    page: Page,
    /// Within the gallery.
    detail: Option<Detail>,
    research: Entity<Research>,
    focus: FocusHandle,
    /// Replacing it drops, and so cancels, the previous one.
    work: Task<()>,
    _subscriptions: Vec<Subscription>,
}

impl Quand {
    pub fn new(dir: PathBuf, studies: PathBuf, window: &mut Window, cx: &mut Context<Self>) -> Self {
        // The README's example costs. Zero costs would flatter frequent traders.
        let costs = Costs { fee: 0.001, dividend_tax: 0.15, ..Costs::default() };
        let mut rate = |value: f64, step: f64| {
            cx.new(|cx| {
                InputState::new(window, cx)
                    .default_value(format!("{}", value * 100.0))
                    .validate(|text, _| parse_rate(text).is_some())
                    .step(step)
                    .min(0.0)
                    .max(50.0)
            })
        };
        let (fee, dividend_tax) = (rate(costs.fee, 0.05), rate(costs.dividend_tax, 1.0));
        let mut subscriptions: Vec<_> = [&fee, &dividend_tax]
            .map(|input| {
                cx.subscribe(input, |this: &mut Self, _, event: &InputEvent, cx| {
                    if matches!(event, InputEvent::Change) {
                        this.costs_changed(cx);
                    }
                })
            })
            .into();
        let period =
            cx.new(|cx| DatePickerState::range(window, cx).date_format("%Y.%m.%d").number_of_months(2));
        subscriptions.push(cx.subscribe(&period, |this, _, event: &DatePickerEvent, cx| {
            let DatePickerEvent::Change(value) = event;
            let days = value.start().zip(value.end());
            this.span = days.map(|(a, b)| Span { from: from_civil(a.date()), to: from_civil(b.date()) });
            this.rerun(cx);
        }));
        subscriptions.push(cx.observe_window_appearance(window, |_, window, cx| {
            gpui_kit::component::Theme::sync_system_appearance(Some(window), cx);
        }));
        // Coming back from the editor shows what was changed there.
        subscriptions.push(cx.observe_window_activation(window, |this, window, cx| {
            if window.is_window_active() && this.page == Page::Research {
                this.research.update(cx, |research, cx| research.refresh(cx));
            }
        }));
        let research = cx.new(|_| Research::new(studies, dir.clone()));
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        let mut this = Quand {
            dir,
            data: None,
            results: Results::new(),
            costs,
            fee,
            dividend_tax,
            span: None,
            period,
            kind: None,
            sort: Sort::Listed,
            page: Page::Gallery,
            detail: None,
            research,
            focus,
            work: Task::ready(()),
            _subscriptions: subscriptions,
        };
        this.load(cx);
        this
    }

    fn load(&mut self, cx: &mut Context<Self>) {
        let (dir, costs, span) = (self.dir.clone(), self.costs, self.span);
        self.data = None;
        self.work = cx.spawn(async move |this, cx| {
            let work = cx.background_spawn(async move {
                let data = Datasets::load(&dir);
                let results = data.run_all(costs, span);
                (Arc::new(data), results)
            });
            let (data, results) = work.await;
            let _ = this.update(cx, |this, cx| {
                this.data = Some(data);
                this.show(results, cx);
            });
        });
        cx.notify();
    }

    fn costs_changed(&mut self, cx: &mut Context<Self>) {
        let rate = |input: &Entity<InputState>| parse_rate(&input.read(cx).value());
        let (Some(fee), Some(dividend_tax)) = (rate(&self.fee), rate(&self.dividend_tax)) else { return };
        let costs = Costs { fee, dividend_tax, ..self.costs };
        if costs == self.costs {
            return;
        }
        self.costs = costs;
        self.rerun(cx);
    }

    fn rerun(&mut self, cx: &mut Context<Self>) {
        let (costs, span) = (self.costs, self.span);
        // Without data, loading is still running with the old settings.
        let Some(data) = self.data.clone() else { return self.load(cx) };
        self.work = cx.spawn(async move |this, cx| {
            let results = cx.background_spawn(async move { data.run_all(costs, span) }).await;
            let _ = this.update(cx, |this, cx| this.show(results, cx));
        });
    }

    fn show(&mut self, results: Results, cx: &mut Context<Self>) {
        self.results = results;
        if let Some(detail) = &mut self.detail {
            match (self.results.get(&detail.id), &detail.chart) {
                (Some(Ok(run)), Some(chart)) => {
                    chart.update(cx, |chart, cx| chart.set_run(run.clone(), cx));
                }
                (Some(Ok(run)), None) => {
                    let (name, run) = (entry(detail.id).name, run.clone());
                    detail.chart = Some(cx.new(|_| Chart::new(name, run)));
                }
                _ => detail.chart = None,
            }
        }
        cx.notify();
    }

    fn run(&self, id: StrategyId) -> Option<&Arc<Run>> {
        self.results.get(&id)?.as_ref().ok()
    }

    pub fn open(&mut self, id: StrategyId, window: &mut Window, cx: &mut Context<Self>) {
        let entry = entry(id);
        let code = SharedString::from(entry.code());
        let editor = cx.new(|cx| {
            EditorState::new(window, cx)
                .language("rust")
                .line_number(false)
                .folding(false)
                .soft_wrap(false)
                .searchable(true)
                .default_value(code.clone())
        });
        let chart = self.run(id).cloned().map(|run| cx.new(|_| Chart::new(entry.name, run)));
        self.detail = Some(Detail { id, panel: Panel::About, chart, code, editor });
        self.focus.focus(window, cx);
        cx.notify();
    }

    pub fn go(&mut self, page: Page, cx: &mut Context<Self>) {
        self.page = page;
        if page == Page::Research {
            self.research.update(cx, |research, cx| research.refresh(cx));
        }
        cx.notify();
    }

    fn back(&mut self, _: &Back, window: &mut Window, cx: &mut Context<Self>) {
        self.detail = None;
        self.focus.focus(window, cx);
        cx.notify();
    }

    fn choose_dir(&mut self, cx: &mut Context<Self>) {
        let chosen = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("선택".into()),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(mut paths))) = chosen.await
                && let Some(dir) = paths.pop()
            {
                let _ = this.update(cx, |this, cx| {
                    this.research.update(cx, |research, _| research.set_data(dir.clone()));
                    this.dir = dir;
                    this.load(cx);
                });
            }
        })
        .detach();
    }

    fn title_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let rate = |label: &'static str, input: &Entity<InputState>| {
            h_flex().gap_2().child(div().text_color(theme.muted_foreground).child(label)).child(
                div().w(px(128.0)).child(
                    NumberInput::new(input)
                        .small()
                        .accessibility_label(label)
                        .suffix(div().text_color(theme.muted_foreground).child("%")),
                ),
            )
        };
        let title = match &self.detail {
            None => h_flex().gap_5().child(div().font_semibold().child("quand")).child(
                TabBar::new("page")
                    .segmented()
                    .small()
                    .selected_index(Page::ALL.iter().position(|p| p.0 == self.page).unwrap_or(0))
                    .children(Page::ALL.map(|p| Tab::new().label(p.1)))
                    .on_click(cx.listener(|this, i: &usize, _, cx| this.go(Page::ALL[*i].0, cx))),
            ),
            Some(_) => h_flex().child(
                Button::new("back")
                    .ghost()
                    .small()
                    .icon(IconName::ArrowLeft)
                    .label("갤러리")
                    .tooltip("갤러리로 돌아가기 (Esc)")
                    .on_click(cx.listener(|this, _, window, cx| this.back(&Back, window, cx))),
            ),
        };
        // Studies have their own costs, in their file.
        let costs = (self.page == Page::Gallery).then(|| {
            h_flex()
                .gap_5()
                .pr_3()
                .text_size(px(12.0))
                .child(rate("수수료", &self.fee))
                .child(rate("배당세", &self.dividend_tax))
        });
        TitleBar::new().h(px(44.0)).child(title).children(costs)
    }

    // ---- Gallery

    fn listed(&self) -> Vec<StrategyId> {
        let shown = |id: &StrategyId| self.kind.is_none_or(|k| entry(*id).kind == k);
        let mut ids: Vec<_> = StrategyId::ALL.into_iter().filter(shown).collect();
        // Results on made-up data are not comparable, so they stay at the end.
        ids.sort_by(|a, b| {
            let key = |id: &StrategyId| {
                let value = self.run(*id).map_or(f64::INFINITY, |r| self.sort.key(&r.report));
                (*id == StrategyId::SmaCross, value)
            };
            let (a, b) = (key(a), key(b));
            a.0.cmp(&b.0).then(a.1.total_cmp(&b.1))
        });
        ids
    }

    fn gallery(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let columns = (window.viewport_size().width.as_f32() / CARD_WIDTH).floor().clamp(1.0, 5.0) as u16;
        let cards: Vec<_> =
            self.listed().into_iter().map(|id| self.card(id, cx).into_any_element()).collect();
        v_flex().size_full().child(self.filters(cx)).child(
            div().id("gallery").flex_1().min_h_0().overflow_y_scrollbar().child(
                v_flex()
                    .px_6()
                    .pb_8()
                    .gap_5()
                    .children(self.data_problem(cx))
                    .child(div().grid().grid_cols(columns).gap_4().children(cards)),
            ),
        )
    }

    fn filters(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = Palette::of(cx);
        let kinds = std::iter::once("전체").chain(Kind::ALL.map(Kind::label));
        let kind = self.kind.and_then(|k| Kind::ALL.iter().position(|a| *a == k)).map_or(0, |i| i + 1);
        let sort = Sort::ALL.iter().position(|s| s.0 == self.sort).unwrap_or(0);
        v_flex()
            .flex_none()
            .px_6()
            .pt_5()
            .pb_4()
            .gap_3()
            .child(
                h_flex()
                    .justify_between()
                    .flex_wrap()
                    .gap_3()
                    .child(
                        TabBar::new("kind")
                            .segmented()
                            .small()
                            .selected_index(kind)
                            .children(kinds.map(|k| Tab::new().label(k)))
                            .on_click(cx.listener(|this, i: &usize, _, cx| {
                                this.kind = i.checked_sub(1).map(|i| Kind::ALL[i]);
                                cx.notify();
                            })),
                    )
                    .child(
                        TabBar::new("sort")
                            .segmented()
                            .small()
                            .selected_index(sort)
                            .children(Sort::ALL.map(|s| Tab::new().label(s.1)))
                            .on_click(cx.listener(|this, i: &usize, _, cx| {
                                this.sort = Sort::ALL[*i].0;
                                cx.notify();
                            })),
                    ),
            )
            .child(
                h_flex()
                    .gap_4()
                    .flex_wrap()
                    .text_size(px(12.0))
                    .text_color(colors.muted)
                    .child(self.period(cx))
                    .child(key(div().w(px(12.0)).h(px(2.0)).bg(colors.ink), "전략"))
                    .child(key(div().w(px(12.0)).h(px(2.0)).bg(colors.benchmark), "비교 기준 SPY"))
                    .children(Class::ALL.map(|c| key(swatch(colors.class(c)), c.label()))),
            )
    }

    /// The compared period, and a calendar to change it.
    fn period(&self, cx: &App) -> impl IntoElement {
        let run = self.run(Allocation::Spy.into());
        let shown = run.map(|run| {
            let (from, to) = (run.dates()[0], run.dates()[run.len() - 1]);
            format!("{} - {}", from.format("%Y.%m.%d"), to.format("%Y.%m.%d"))
        });
        let compared = StrategyId::ALL.iter().filter(|id| matches!(id, StrategyId::Etf(_)));
        let compared = compared.filter(|id| self.run(**id).is_some()).count();
        let note = match run {
            Some(run) => format!("{:.1}년, 전략 {compared}개", run.report.years()),
            None if self.results.is_empty() => String::new(),
            None => "이 기간에는 비교할 거래일이 없습니다".into(),
        };
        h_flex()
            .gap_2()
            .child(
                div().w(px(210.0)).text_color(cx.theme().foreground).child(
                    DatePicker::new(&self.period)
                        .small()
                        .cleanable(true)
                        .accessibility_label("비교 기간")
                        // Shown while no period is chosen.
                        .placeholder(shown.unwrap_or("비교 기간".into()))
                        .presets(self.presets()),
                ),
            )
            .child(note)
    }

    fn presets(&self) -> Vec<DateRangePreset> {
        let Some(data) = &self.data else { return Vec::new() };
        let Some(last) = data.last_day() else { return Vec::new() };
        let starts = data.starts();
        let most = starts.first().map_or(0, |s| s.1);
        // With one or two strategies there is little to compare.
        let joined = starts.into_iter().filter(|s| s.1 > 2).map(|(day, count)| {
            let who = if count == most { "전략 모두".into() } else { format!("전략 {count}개") };
            (format!("{who} · {}부터", day.format("%Y.%m")), day)
        });
        let recent = [3, 5].map(|n| (format!("최근 {n}년"), last - Months::new(12 * n)));
        let range = |(label, from)| DateRangePreset::range(label, to_civil(from), to_civil(last));
        joined.chain(recent).map(range).collect()
    }

    fn data_problem(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let error = self.data.as_ref()?.etf_error()?.to_string();
        let theme = cx.theme();
        Some(
            v_flex()
                .p_4()
                .gap_3()
                .rounded(theme.radius_lg)
                .border_1()
                .border_color(theme.border)
                .bg(theme.muted)
                .child(div().font_semibold().child("ETF 데이터를 읽지 못했습니다"))
                .child(div().text_size(px(13.0)).child(format!(
                    "저장소에서 아래 명령으로 데이터를 받거나, us 폴더가 들어 있는 데이터 폴더를 선택하세요. ({error})"
                )))
                .child(
                    h_flex()
                        .gap_2()
                        .child(div().font_family(theme.mono_font_family.clone()).text_size(px(12.0)).child(FETCH))
                        .child(Clipboard::new("copy-fetch").value(FETCH)),
                )
                .child(
                    h_flex()
                        .gap_2()
                        .child(
                            Button::new("reload")
                                .small()
                                .primary()
                                .label("다시 읽기")
                                .on_click(cx.listener(|this, _, _, cx| this.load(cx))),
                        )
                        .child(
                            Button::new("choose")
                                .small()
                                .label("데이터 폴더 선택")
                                .on_click(cx.listener(|this, _, _, cx| this.choose_dir(cx))),
                        ),
                ),
        )
    }

    /// Growth range of all ETF strategies, so that their cards can be compared.
    fn shared_range(&self) -> Option<(f64, f64)> {
        let etf = StrategyId::ALL.into_iter().filter(|id| *id != StrategyId::SmaCross);
        plot::extent(etf.filter_map(|id| self.run(id)).flat_map(|run| run.growth.iter().copied()))
    }

    fn card(&self, id: StrategyId, cx: &mut Context<Self>) -> impl IntoElement {
        let (theme, colors) = (cx.theme(), Palette::of(cx));
        let entry = entry(id);
        let picture = match self.results.get(&id) {
            None => Skeleton::new().w_full().h(px(134.0)).into_any_element(),
            Some(Err(problem)) => v_flex()
                .h(px(134.0))
                .items_center()
                .justify_center()
                .rounded(theme.radius)
                .bg(theme.muted)
                .text_size(px(12.0))
                .text_color(colors.muted)
                .child(match problem {
                    Problem::TooYoung(day) => format!("{}부터 비교할 수 있습니다", day.format("%Y.%m.%d")),
                    Problem::Failed(_) => "결과 없음".into(),
                })
                .into_any_element(),
            Some(Ok(run)) => {
                let range = match id {
                    StrategyId::Etf(_) => self.shared_range(),
                    StrategyId::SmaCross => {
                        let benchmark = run.benchmark.iter().flat_map(|b| &b.growth);
                        plot::extent(run.growth.iter().chain(benchmark).copied())
                    }
                };
                chart::thumbnail(run.clone(), range.unwrap_or((0.9, 1.1))).into_any_element()
            }
        };
        let report = self.run(id).map(|run| &run.report);
        let metric = |label: &'static str, value: Option<String>| {
            v_flex()
                .flex_1()
                .child(div().text_size(px(11.0)).text_color(colors.muted).child(label))
                .child(div().text_size(px(15.0)).font_medium().child(value.unwrap_or("-".into())))
        };
        let note = if id == StrategyId::SmaCross { "가짜 데이터" } else { entry.kind.label() };
        v_flex()
            .id(ElementId::Name(entry.original.into()))
            .tab_index(0)
            .role(Role::Button)
            .aria_label(entry.name)
            .p_4()
            .gap_3()
            .rounded(theme.radius_lg)
            .border_1()
            .border_color(theme.border)
            .bg(theme.background)
            .cursor_pointer()
            .hover(|s| s.border_color(colors.muted).bg(theme.muted.opacity(0.5)))
            .focus_visible(|s| s.border_color(theme.ring))
            .on_click(cx.listener(move |this, _, window, cx| this.open(id, window, cx)))
            .child(picture)
            .child(
                v_flex()
                    .flex_1()
                    .gap_1()
                    .child(
                        h_flex()
                            .justify_between()
                            .gap_2()
                            .child(div().text_size(px(16.0)).font_semibold().child(entry.name))
                            .child(div().text_size(px(12.0)).text_color(colors.muted).child(note)),
                    )
                    .child(
                        div()
                            .text_size(px(13.0))
                            .line_height(px(20.0))
                            .text_color(colors.muted)
                            .child(entry.summary),
                    ),
            )
            .child(
                h_flex()
                    .child(match report {
                        // A few good weeks would become a fantastic year.
                        Some(r) if r.years() < 0.99 => metric("누적", Some(percent(r.total_return(), 1))),
                        _ => metric("연수익률", report.map(|r| percent(r.cagr(), 1))),
                    })
                    .child(metric("최대 낙폭", report.map(|r| percent(-r.max_drawdown(), 1))))
                    .child(metric("변동성", report.map(|r| plain_percent(r.volatility(), 1)))),
            )
    }

    // ---- One strategy

    fn detail(&self, detail: &Detail, cx: &mut Context<Self>) -> impl IntoElement {
        let entry = entry(detail.id);
        h_resizable("detail")
            .child(resizable_panel().size_range(px(540.0)..Pixels::MAX).child(self.charts(detail, entry, cx)))
            .child(
                resizable_panel()
                    .size(px(500.0))
                    .size_range(px(340.0)..px(1000.0))
                    .child(self.panel(detail, entry, cx)),
            )
    }

    fn charts(&self, detail: &Detail, entry: &Entry, cx: &mut Context<Self>) -> Div {
        let colors = Palette::of(cx);
        let page = v_flex().size_full().min_w_0().px_6().pt_5().pb_3().gap_4().child(
            v_flex()
                .gap_1()
                .child(div().text_size(px(22.0)).font_semibold().child(entry.name))
                .child(div().text_size(px(13.0)).text_color(colors.muted).child(entry.original)),
        );
        match (&detail.chart, self.results.get(&detail.id)) {
            (Some(chart), Some(Ok(run))) => page
                .child(stats(entry.name, run, &colors, cx))
                .child(self.toolbar(chart, run, cx))
                .child(div().flex_1().min_h_0().child(chart.clone())),
            (_, Some(Err(_))) if self.data.as_ref().is_some_and(|d| d.etf_error().is_some()) => {
                page.children(self.data_problem(cx))
            }
            (_, Some(Err(Problem::TooYoung(day)))) => page.child(format!(
                "보유 종목이 늦게 상장되어 {}부터 비교할 수 있습니다. 갤러리에서 비교 기간을 바꾸세요.",
                day.format("%Y.%m.%d")
            )),
            (_, Some(Err(Problem::Failed(error)))) => {
                page.child(format!("백테스트를 실행하지 못했습니다: {error}"))
            }
            _ => page.child(Skeleton::new().w_full().flex_1()),
        }
    }

    fn toolbar(&self, chart: &Entity<Chart>, run: &Run, cx: &App) -> impl IntoElement {
        let state = chart.read(cx);
        let mode = state.mode();
        let modes: Vec<(Mode, SharedString)> = std::iter::once((Mode::Returns, "수익률".into()))
            .chain(sorted_assets(run).into_iter().map(|a| (Mode::Price(a), run.symbol(a).to_string().into())))
            .collect();
        let periods = [
            (Period::Years(1), "1년"),
            (Period::Years(3), "3년"),
            (Period::Years(5), "5년"),
            (Period::All, "전체"),
        ];
        let years = run.report.years();
        let periods: Vec<_> = periods
            .into_iter()
            .filter(|p| !matches!(p.0, Period::Years(n) if f64::from(n) >= years))
            .collect();
        let button = |id: SharedString, label: SharedString, on: bool| {
            Button::new(id).ghost().small().compact().label(label).selected(on)
        };
        h_flex()
            .flex_none()
            .flex_wrap()
            .justify_between()
            .gap_x_4()
            .gap_y_1()
            .child(h_flex().flex_wrap().gap_1().children(modes.into_iter().map(|(m, label)| {
                let chart = chart.clone();
                button(format!("mode-{label}").into(), label, m == mode)
                    .on_click(move |_, _, cx| chart.update(cx, |c, cx| c.set_mode(m, cx)))
            })))
            .child(
                h_flex()
                    .gap_1()
                    .when(mode == Mode::Returns, |row| {
                        let (chart, log) = (chart.clone(), state.log());
                        row.child(
                            button("log".into(), "로그 눈금".into(), log)
                                .tooltip("같은 비율의 변화를 같은 높이로 그립니다")
                                .on_click(move |_, _, cx| chart.update(cx, |c, cx| c.set_log(!log, cx))),
                        )
                    })
                    .children(periods.into_iter().map(|(p, label)| {
                        let chart = chart.clone();
                        button(format!("period-{label}").into(), label.into(), state.period() == Some(p))
                            .on_click(move |_, _, cx| chart.update(cx, |c, cx| c.set_period(p, cx)))
                    })),
            )
    }

    fn panel(&self, detail: &Detail, entry: &'static Entry, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let selected = Panel::ALL.iter().position(|p| p.0 == detail.panel).unwrap_or(0);
        let content = match detail.panel {
            Panel::About => div()
                .id("about")
                .size_full()
                .overflow_y_scrollbar()
                .child(
                    div().px_5().py_4().text_size(px(14.0)).line_height(relative(1.65)).child(
                        TextView::markdown(
                            ElementId::Name(format!("about-{}", entry.original).into()),
                            entry.about,
                        )
                        .selectable(true),
                    ),
                )
                .into_any_element(),
            Panel::Code => div()
                .relative()
                .size_full()
                .pt_3()
                .text_size(px(12.0))
                .child(
                    Editor::new(&detail.editor)
                        .readonly(true)
                        .appearance(false)
                        .h(relative(1.0))
                        .aria_label("코드"),
                )
                .child(
                    div()
                        .absolute()
                        .top_2()
                        .right_4()
                        .bg(theme.background)
                        .rounded(theme.radius)
                        .child(Clipboard::new("copy-code").value(detail.code.clone())),
                )
                .into_any_element(),
            Panel::Trades => match self.run(detail.id) {
                Some(run) => trades(run, cx).into_any_element(),
                None => div().p_5().child("백테스트 결과가 없습니다.").into_any_element(),
            },
        };
        v_flex()
            .size_full()
            .child(
                div().flex_none().px_5().pt_3().child(
                    TabBar::new("panel")
                        .underline()
                        .selected_index(selected)
                        .children(Panel::ALL.map(|p| Tab::new().label(p.1)))
                        .on_click(cx.listener(|this, i: &usize, _, cx| {
                            if let Some(detail) = &mut this.detail {
                                detail.panel = Panel::ALL[*i].0;
                                cx.notify();
                            }
                        })),
                ),
            )
            .child(div().flex_1().min_h_0().child(content))
    }
}

impl Render for Quand {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let body = match &self.detail {
            _ if self.page == Page::Research => self.research.clone().into_any_element(),
            None => self.gallery(window, cx).into_any_element(),
            Some(detail) => self.detail(detail, cx).into_any_element(),
        };
        v_flex()
            .size_full()
            .key_context("Quand")
            .track_focus(&self.focus)
            .on_action(cx.listener(Self::back))
            .on_action(|_: &CloseWindow, window, _| window.remove_window())
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .child(self.title_bar(cx))
            .child(div().flex_1().min_h_0().child(body))
    }
}

fn from_civil(d: civil::Date) -> NaiveDate {
    NaiveDate::from_ymd_opt(d.year().into(), d.month() as u32, d.day() as u32).expect("the same calendar")
}

fn to_civil(d: NaiveDate) -> civil::Date {
    civil::date(d.year() as i16, d.month() as i8, d.day() as i8)
}

/// A percentage as typed; empty counts as zero.
fn parse_rate(text: &str) -> Option<f64> {
    let value: f64 = if text.trim().is_empty() { 0.0 } else { text.trim().parse().ok()? };
    (0.0..=50.0).contains(&value).then_some(value / 100.0)
}

fn plain_percent(v: f64, digits: usize) -> String {
    format!("{:.digits$}%", v * 100.0)
}

fn key(mark: impl IntoElement, label: &'static str) -> Div {
    h_flex().gap_1p5().child(mark).child(label)
}

/// By class, so that the buttons line up with the colors in the holdings.
fn sorted_assets(run: &Run) -> Vec<Asset> {
    let mut assets: Vec<_> = run.assets().collect();
    assets.sort_by_key(|a| Class::of(run.symbol(*a)));
    assets
}

/// The strategy's figures over the benchmark's.
fn stats(name: &'static str, run: &Run, colors: &Palette, cx: &App) -> impl IntoElement {
    let row = |name: &'static str, r: &Report| {
        [
            name.to_string(),
            percent(r.cagr(), 1),
            percent(r.total_return(), 1),
            percent(-r.max_drawdown(), 1),
            plain_percent(r.volatility(), 1),
            r.trades.len().to_string(),
            r.win_rate().map_or("-".into(), |w| plain_percent(w, 0)),
            thousands(r.total_costs()),
        ]
    };
    let head = ["", "연수익률", "누적", "최대 낙폭", "변동성", "거래", "승률", "수수료"];
    let line = |cells: [String; 8], color: Hsla, weight: FontWeight| {
        h_flex().py_1().text_color(color).font_weight(weight).children(cells.into_iter().enumerate().map(
            |(i, cell)| {
                let wide = i == 0 || i == 7;
                let cell = div()
                    .flex_basis(px(0.0))
                    .flex_grow(if wide { 1.5 } else { 1.0 })
                    .min_w_0()
                    .truncate()
                    .child(cell);
                if i == 0 { cell } else { cell.text_right() }
            },
        ))
    };
    v_flex()
        .flex_none()
        .text_size(px(13.0))
        .child(
            line(head.map(String::from), colors.muted, FontWeight::NORMAL)
                .text_size(px(12.0))
                .border_b_1()
                .border_color(cx.theme().border),
        )
        .child(line(row(name, &run.report), colors.ink, FontWeight::SEMIBOLD))
        .children(
            run.benchmark.as_ref().map(|b| line(row(b.name, &b.report), colors.muted, FontWeight::NORMAL)),
        )
}

/// Newest first. One row is an asset from the first buy until it is all sold.
fn trades(run: &Run, cx: &App) -> impl IntoElement {
    let (theme, colors) = (cx.theme(), Palette::of(cx));
    let row = || h_flex().px_5().py_1p5().gap_3().text_size(px(13.0));
    let cells = |symbol: AnyElement, rest: [String; 4]| {
        let [entry, exit, rate, pnl] = rest;
        [
            div().w(px(84.0)).flex_none().child(symbol),
            div().w(px(80.0)).flex_none().child(entry),
            div().w(px(80.0)).flex_none().child(exit),
            div().flex_1().text_right().child(rate),
            div().w(px(92.0)).flex_none().text_right().child(pnl),
        ]
    };
    let date = |ts: i64| run.dates()[run.index_of(ts)].format("%Y.%m.%d").to_string();
    let rows = run.report.trades.iter().rev().map(|t| {
        let symbol = run.symbol(t.asset).to_string();
        let name = h_flex().gap_1p5().child(swatch(colors.class(Class::of(&symbol)))).child(symbol);
        row().border_t_1().border_color(theme.border).children(cells(
            name.into_any_element(),
            [
                date(t.entry_ts),
                t.exit_ts.map_or("보유 중".into(), date),
                percent(t.return_rate(), 1),
                thousands(t.pnl),
            ],
        ))
    });
    let head = ["진입", "청산", "수익률", "손익"].map(String::from);
    v_flex()
        .size_full()
        .pt_2()
        .child(
            row().flex_none().text_color(colors.muted).text_size(px(12.0)).child(format!(
                "처음 넣은 돈 {} 기준. 배당은 손익에 포함.",
                thousands(run.report.initial_cash)
            )),
        )
        .child(
            row()
                .flex_none()
                .text_color(colors.muted)
                .text_size(px(12.0))
                .children(cells("종목".into_any_element(), head)),
        )
        .child(
            div()
                .id("trades")
                .flex_1()
                .min_h_0()
                .overflow_y_scrollbar()
                .child(v_flex().pb_4().children(rows)),
        )
}

#[cfg(test)]
mod tests {
    // Not `*`: that would bring in the GUI kit's own `test`.
    use super::parse_rate;

    #[test]
    fn rates_are_percentages() {
        assert_eq!(parse_rate("0.1"), Some(0.001));
        assert_eq!(parse_rate(""), Some(0.0));
        assert_eq!(parse_rate("0."), Some(0.0));
        for bad in ["-1", "51", "x", "NaN"] {
            assert_eq!(parse_rate(bad), None, "{bad}");
        }
    }
}
