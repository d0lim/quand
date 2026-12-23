//! What the gallery says about each strategy, and the code it shows.
//!
//! The code is cut out of the real source files at compile time, so it cannot
//! drift from what runs. A test checks that every named item still exists.

use quand_cli::strategies::Allocation;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum StrategyId {
    Etf(Allocation),
    SmaCross,
}

impl From<Allocation> for StrategyId {
    fn from(a: Allocation) -> Self {
        StrategyId::Etf(a)
    }
}

impl StrategyId {
    /// In gallery order.
    pub const ALL: [StrategyId; 9] = [
        StrategyId::Etf(Allocation::BaaAggressive),
        StrategyId::Etf(Allocation::VaaAggressive),
        StrategyId::Etf(Allocation::Adm),
        StrategyId::Etf(Allocation::Dga),
        StrategyId::Etf(Allocation::AllWeather),
        StrategyId::Etf(Allocation::Permanent),
        StrategyId::Etf(Allocation::SixtyForty),
        StrategyId::Etf(Allocation::Spy),
        StrategyId::SmaCross,
    ];
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Momentum,
    Fixed,
    Benchmark,
    Single,
}

impl Kind {
    pub const ALL: [Kind; 4] = [Kind::Momentum, Kind::Fixed, Kind::Benchmark, Kind::Single];

    pub fn label(self) -> &'static str {
        match self {
            Kind::Momentum => "모멘텀",
            Kind::Fixed => "고정 비중",
            Kind::Benchmark => "비교 기준",
            Kind::Single => "단일 종목",
        }
    }
}

pub struct Entry {
    pub name: &'static str,
    pub original: &'static str,
    pub kind: Kind,
    /// One line for the gallery card.
    pub summary: &'static str,
    /// Markdown.
    pub about: &'static str,
    items: &'static [(File, &'static str)],
}

#[derive(Clone, Copy)]
enum File {
    Registry,
    Fixed,
    Momentum,
    Monthly,
    SmaCross,
}

impl File {
    fn read(self) -> (&'static str, &'static str) {
        macro_rules! source {
            ($name:literal) => {
                (
                    concat!("crates/quand-cli/src/strategies/", $name),
                    include_str!(concat!("../../quand-cli/src/strategies/", $name)),
                )
            };
        }
        match self {
            File::Registry => source!("mod.rs"),
            File::Fixed => source!("fixed.rs"),
            File::Momentum => source!("momentum.rs"),
            File::Monthly => source!("monthly.rs"),
            File::SmaCross => source!("sma_cross.rs"),
        }
    }
}

impl Entry {
    /// The strategy's code, each part under a comment saying where it lives.
    pub fn code(&self) -> String {
        let mut out = String::new();
        for (file, start) in self.items {
            let (path, source) = file.read();
            // Checked for every entry by a test.
            let Some((line, code)) = item(source, start) else { continue };
            if !out.is_empty() {
                out.push('\n');
            }
            out.push_str(&format!("// {path}:{line}\n{code}\n"));
        }
        out
    }
}

/// The item whose first line starts with `start`, with its comments and
/// attributes, and the line number it begins at. Relies on rustfmt: an item
/// ends at the first line that is back at its indentation and closes it.
fn item(source: &str, start: &str) -> Option<(usize, String)> {
    let lines: Vec<&str> = source.lines().collect();
    let at = lines.iter().position(|l| l.trim_start().starts_with(start))?;
    let indent = lines[at].len() - lines[at].trim_start().len();
    let is_lead = |l: &str| l.trim_start().starts_with("///") || l.trim_start().starts_with("#[");
    let from = (0..at).rev().take_while(|&i| is_lead(lines[i])).last().unwrap_or(at);
    let closes = |l: &str| {
        l.len() > indent
            && !l[indent..].starts_with(' ')
            && (l.ends_with(['}', ';', ',']) || l.ends_with("},"))
    };
    let to = at + lines[at..].iter().position(|l| closes(l))?;
    let code: Vec<&str> = lines[from..=to].iter().map(|l| l.get(indent..).unwrap_or("")).collect();
    Some((from + 1, code.join("\n")))
}

pub fn entry(id: StrategyId) -> &'static Entry {
    match id {
        StrategyId::Etf(Allocation::BaaAggressive) => &BAA,
        StrategyId::Etf(Allocation::VaaAggressive) => &VAA,
        StrategyId::Etf(Allocation::Adm) => &ADM,
        StrategyId::Etf(Allocation::Dga) => &DGA,
        StrategyId::Etf(Allocation::AllWeather) => &ALL_WEATHER,
        StrategyId::Etf(Allocation::Permanent) => &PERMANENT,
        StrategyId::Etf(Allocation::SixtyForty) => &SIXTY_FORTY,
        StrategyId::Etf(Allocation::Spy) => &SPY,
        StrategyId::SmaCross => &SMA_CROSS,
    }
}

const MONTHLY: (File, &str) = (File::Monthly, "impl<R: Rule> Strategy for Monthly<R>");
const YEARLY: (File, &str) = (File::Fixed, "impl Strategy for Fixed");

static BAA: Entry = Entry {
    name: "공격형 BAA",
    original: "Bold Asset Allocation, Aggressive",
    kind: Kind::Momentum,
    summary: "카나리아 자산 4개 중 하나라도 꺾이면 방어로 돌아선다.",
    about: "\
매달 말 카나리아 자산의 모멘텀으로 공격과 방어를 정하고, 공격일 때는 가장 강한 자산 하나에 전부 넣는다.

### 규칙

1. **카나리아 확인.** SPY, VWO, VEA, BND의 13612W 모멘텀을 본다. 하나라도 음수면 방어, 모두 0 이상이면 공격이다.
2. **공격.** QQQ, VWO, VEA, BND 중 12개월 평균 대비 가격이 가장 높은 1개를 100% 산다.
3. **방어.** TIP, DBC, BIL, IEF, TLT, LQD, BND 중 같은 기준 상위 3개를 3분의 1씩 산다. BIL보다 약한 자리는 BIL로 채운다.

13612W는 1, 3, 6, 12개월 수익률을 12, 4, 2, 1의 비율로 가중 평균한 값이다.

### 원문과 다른 점

- 논문은 월말 종가에 판단해 같은 종가에 사지만, 여기서는 다음 거래일 시가에 산다.
- 상장 전 구간을 지수로 채우지 않고 실제 ETF 가격만 쓴다.

### 출처

[Keller, 2022, SSRN 4166845](https://papers.ssrn.com/sol3/papers.cfm?abstract_id=4166845)
",
    items: &[
        (File::Momentum, "pub struct BaaAggressive"),
        (File::Momentum, "impl Default for BaaAggressive"),
        (File::Momentum, "impl BaaAggressive"),
        (File::Momentum, "impl Rule for BaaAggressive"),
        (File::Momentum, "fn w13612"),
        (File::Momentum, "fn over_average"),
        (File::Momentum, "fn rank"),
        (File::Momentum, "fn top"),
        MONTHLY,
    ],
};

static VAA: Entry = Entry {
    name: "공격형 VAA",
    original: "Vigilant Asset Allocation, Aggressive",
    kind: Kind::Momentum,
    summary: "공격 자산 4개가 모두 오를 때만 가장 강한 하나를 산다.",
    about: "\
공격 자산이 전부 상승 추세일 때만 위험을 지고, 하나라도 꺾이면 채권 하나로 옮긴다.

### 규칙

1. **공격 자산 확인.** SPY, VEA, VWO, BND의 13612W 모멘텀이 모두 양수인지 본다.
2. **모두 양수면** 그중 모멘텀이 가장 높은 1개를 100% 산다.
3. **아니면** LQD, IEF, SHY 중 모멘텀이 가장 높은 1개를 100% 산다. 그 값이 음수여도 산다.

13612W는 1, 3, 6, 12개월 수익률을 12, 4, 2, 1의 비율로 가중 평균한 값이다.

### 원문과 다른 점

- 논문은 월말 종가에 판단해 같은 종가에 사지만, 여기서는 다음 거래일 시가에 산다.
- 상장 전 구간을 지수로 채우지 않고 실제 ETF 가격만 쓴다.

### 출처

[Keller·Keuning, 2017, SSRN 3002624](https://papers.ssrn.com/sol3/papers.cfm?abstract_id=3002624)
",
    items: &[
        (File::Momentum, "pub struct VaaAggressive"),
        (File::Momentum, "impl Default for VaaAggressive"),
        (File::Momentum, "impl VaaAggressive"),
        (File::Momentum, "impl Rule for VaaAggressive"),
        (File::Momentum, "fn w13612"),
        (File::Momentum, "fn rank"),
        (File::Momentum, "fn top"),
        MONTHLY,
    ],
};

static ADM: Entry = Entry {
    name: "가속 듀얼 모멘텀",
    original: "Accelerating Dual Momentum",
    kind: Kind::Momentum,
    summary: "미국 대형주와 해외 소형주 중 빠른 쪽, 둘 다 약하면 채권.",
    about: "\
최근 1, 3, 6개월 수익률을 평균해 최근 흐름에 빠르게 반응한다.

### 규칙

1. **점수.** SPY와 SCZ의 1, 3, 6개월 수익률 평균을 구한다.
2. **높은 쪽이 0보다 크면** 그 자산을 100% 산다.
3. **둘 다 0 이하면** TLT와 TIP 중 최근 1개월 수익률이 높은 쪽을 100% 산다.

### 원문과 다른 점

- 월말 종가에 판단하고 다음 거래일 시가에 산다.
- 방어 자산은 원문의 선택 사항인 TLT·TIP 비교를 쓴다.

### 출처

[Engineered Portfolio, 2018](https://engineeredportfolio.com/2018/05/02/accelerating-dual-momentum-investing/)
",
    items: &[
        (File::Momentum, "pub struct AcceleratingDual"),
        (File::Momentum, "impl Default for AcceleratingDual"),
        (File::Momentum, "impl AcceleratingDual"),
        (File::Momentum, "impl Rule for AcceleratingDual"),
        (File::Momentum, "fn ret("),
        (File::Momentum, "fn rank"),
        MONTHLY,
    ],
};

static DGA: Entry = Entry {
    name: "DGA",
    original: "Dividend & Growth Allocation",
    kind: Kind::Momentum,
    summary: "물가채 추세, 배당수익률, 금리차가 모두 좋을 때만 주식.",
    about: "\
세 가지 조건이 모두 맞을 때만 성장주나 배당주를 들고, 아니면 방어 자산이나 현금으로 물러난다.

### 규칙

1. **조건 세 가지를 본다.**
   - TIP이 12개월 평균보다 위에 있다.
   - S&P 500 배당수익률이 1.6% 이상이다.
   - 7~15개월 전 장단기 금리차(10년-3개월)가 -0.5%p 아래로 간 적이 없다.
2. **모두 맞으면** QQQ와 SCHD 중 1, 3, 6, 9, 12개월 수익률 합이 큰 쪽을 100% 산다.
3. **아니면** BIL, TLT, PDBC 중 6개월 평균 대비 가격이 가장 높은 1개를 산다. 그마저 평균 아래면 현금으로 둔다.

### 알아둘 점

- 논문 원문이 아니라 2024년 1월 개정판을 설명한 글을 보고 작성했다. 개정 전 구간의 성과에는 규칙을 나중에 맞춘 효과가 섞여 있을 수 있다.
- 배당수익률은 SPY의 최근 365일 분배금에 보수 0.0945%를 더해 추정한다.

### 출처

[Allocate Smartly의 개정판 설명](https://allocatesmartly.com/chois-dividend-growth-allocation/), 원 논문은 Choi, 2023, SSRN 4633601
",
    items: &[
        (File::Momentum, "pub struct Dga"),
        (File::Momentum, "impl Default for Dga"),
        (File::Momentum, "impl Dga"),
        (File::Momentum, "impl Rule for Dga"),
        (File::Momentum, "fn over_average"),
        (File::Momentum, "fn rank"),
        MONTHLY,
    ],
};

static ALL_WEATHER: Entry = Entry {
    name: "올웨더",
    original: "All Weather",
    kind: Kind::Fixed,
    summary: "주식 30, 채권 55, 금과 원자재 15를 해마다 되돌린다.",
    about: "\
경기와 물가가 어느 쪽으로 움직여도 버티도록 위험을 나눠 담는다. 예측은 하지 않는다.

### 비중

| 자산 | 비중 |
|---|---|
| VTI 미국 주식 | 30% |
| TLT 장기 국채 | 40% |
| IEF 중기 국채 | 15% |
| GLD 금 | 7.5% |
| DBC 원자재 | 7.5% |

해마다 마지막 거래일에 판단하고 다음 거래일 시가에 원래 비중으로 되돌린다.

### 출처

Ray Dalio의 구상을 바탕으로 Tony Robbins가 공개한 비중
",
    items: &[
        (File::Fixed, "pub const ALL_WEATHER"),
        (File::Registry, "Allocation::AllWeather => Box"),
        YEARLY,
    ],
};

static PERMANENT: Entry = Entry {
    name: "영구 포트폴리오",
    original: "Permanent Portfolio",
    kind: Kind::Fixed,
    summary: "주식, 장기채, 금, 단기채를 4분의 1씩 들고 버틴다.",
    about: "\
호황, 불황, 인플레이션, 디플레이션에 하나씩 대응하는 네 자산을 똑같이 나눠 든다.

### 비중

| 자산 | 비중 |
|---|---|
| VTI 미국 주식 | 25% |
| TLT 장기 국채 | 25% |
| GLD 금 | 25% |
| BIL 초단기 국채 | 25% |

해마다 마지막 거래일에 비중을 보고, 15~35%를 벗어난 자산이 있을 때만 되돌린다. 원래 구성의 현금 자리는 BIL로 대신한다.

### 출처

Harry Browne의 포트폴리오
",
    items: &[(File::Fixed, "pub const PERMANENT"), (File::Registry, "Allocation::Permanent => Box"), YEARLY],
};

static SIXTY_FORTY: Entry = Entry {
    name: "60/40",
    original: "SPY 60, IEF 40",
    kind: Kind::Benchmark,
    summary: "주식 60, 중기 국채 40. 가장 흔한 비교 기준.",
    about: "\
SPY 60%와 IEF 40%를 들고 해마다 원래 비중으로 되돌린다. 자산배분 전략이 최소한 넘어야 할 기준으로 둔다.
",
    items: &[(File::Registry, "Allocation::SixtyForty => Box"), YEARLY],
};

static SPY: Entry = Entry {
    name: "SPY",
    original: "S&P 500 ETF",
    kind: Kind::Benchmark,
    summary: "S&P 500을 사서 그대로 둔다.",
    about: "\
첫날 SPY를 전부 사고, 해마다 쌓인 배당을 다시 투자한다. 다른 ETF 전략의 차트에 회색 선으로 함께 나온다.
",
    items: &[(File::Registry, "Allocation::Spy => Box"), YEARLY],
};

static SMA_CROSS: Entry = Entry {
    name: "이동평균 교차",
    original: "SMA Cross 10/30",
    kind: Kind::Single,
    summary: "10일 평균이 30일 평균 위에 있는 동안만 보유한다.",
    about: "\
새 전략을 만들 때 참고할 가장 단순한 예제다.

### 규칙

1. 종가 기준 10일 평균이 30일 평균보다 높으면 전부 산다.
2. 아니면 전부 판다.

판단은 매일 종가에 하고, 체결은 다음 거래일 시가에 한다.

### 데이터

`data/synthetic-daily.csv`는 **무작위로 만든 가짜 데이터**다. 수익률 숫자에는 의미가 없고, 다른 전략과 비교할 수도 없다.
",
    items: &[
        (File::SmaCross, "pub struct Args"),
        (File::SmaCross, "pub struct SmaCross"),
        (File::SmaCross, "impl SmaCross"),
        (File::SmaCross, "impl Strategy for SmaCross"),
    ],
};

#[cfg(test)]
mod tests {
    use super::*;
    use clap::ValueEnum;

    #[test]
    fn every_allocation_is_in_the_gallery() {
        for a in Allocation::value_variants() {
            assert!(StrategyId::ALL.contains(&StrategyId::Etf(*a)), "{a:?}");
        }
    }

    #[test]
    fn named_items_exist_and_are_complete() {
        for id in StrategyId::ALL {
            for (file, start) in entry(id).items {
                let (path, source) = file.read();
                let (_, code) = item(source, start).unwrap_or_else(|| panic!("{path} has no `{start}`"));
                for (open, close) in [('{', '}'), ('(', ')'), ('[', ']')] {
                    let count = |c| code.matches(c).count();
                    assert_eq!(count(open), count(close), "{path}: `{start}` is cut short:\n{code}");
                }
            }
        }
    }

    #[test]
    fn an_item_keeps_its_comments_and_loses_its_indentation() {
        let source = "use x;\n\n/// Doc.\n#[derive(Debug)]\npub struct A {\n    b: u8,\n}\n\nmatch x {\n    A => {\n        1\n    }\n}\n";
        let (line, code) = item(source, "pub struct A").unwrap();
        assert_eq!((line, code.as_str()), (3, "/// Doc.\n#[derive(Debug)]\npub struct A {\n    b: u8,\n}"));
        assert_eq!(item(source, "A =>").unwrap(), (10, "A => {\n    1\n}".into()));
        assert_eq!(item(source, "struct Missing"), None);
    }
}
