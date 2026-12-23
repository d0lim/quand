# quand

Rust 백테스트 엔진. 전략도 Rust로 작성한다. 투자 권유가 아니며, 과거 성과는 미래를 보장하지 않는다.

## 데스크톱 앱

전략을 갤러리로 훑어보고, 하나를 열어 차트와 설명, 코드, 매매 내역을 함께 본다. [GPUI](https://www.gpui.rs)로 만들었고 macOS에서만 확인했다.

```sh
cargo run --release -j4 -p quand-desktop                       # 이 저장소의 data/를 읽는다
cargo run --release -j4 -p quand-desktop -- --data <폴더>      # us/가 들어 있는 다른 폴더
cargo run --release -j4 -p quand-desktop -- --research <폴더>  # 연구가 들어 있는 다른 폴더
```

ETF 데이터가 없으면 가짜 데이터를 쓰는 `sma-cross`만 결과가 나온다. 먼저 아래 `fetch`로 받는다. 비용은 오른쪽 위에서 바꾸며, 처음 값은 수수료 0.1%와 배당세 15%다.

비교 기간은 갤러리 왼쪽 위에서 바꾼다. 처음에는 모든 전략이 가능한 2015년 11월부터이고, 더 일찍 시작하면 그때 데이터가 없는 전략은 빠진다.

차트는 스크롤이나 핀치로 확대하고, 끌어서 옮기고, 두 번 눌러 처음으로 돌린다. `Esc`는 갤러리로 돌아간다.

## 자산배분 전략

```sh
# 데이터 받기 (토스증권 Open API 키 필요). 같은 키로 발급한 기존 토큰은 무효가 된다.
TOSS_CLIENT_ID=... TOSS_CLIENT_SECRET=... cargo run --release -- fetch

# 전부 같은 기간으로 비교
cargo run --release -- allocate --fee 0.001 --dividend-tax 0.15

# 하나만: 매매 내역까지 출력하고, 필요한 ETF만 쓰므로 기간이 더 길어진다
cargo run --release -- allocate adm

# 기간을 정해서 비교. 그때 데이터가 모자란 전략은 빠진다
cargo run --release -- allocate --start 2009-01-01 --end 2019-12-31
```

비용 값은 예시다. 기본값은 비용 0이니 실제 수수료와 세율로 바꿔서 쓴다. 양도소득세와 환율은 반영하지 않는다.

| 이름 | 규칙 | 출처 |
|---|---|---|
| `baa-aggressive` | SPY·VWO·VEA·BND 중 하나라도 13612W 모멘텀이 음수면 방어. 공격: QQQ·VWO·VEA·BND 중 1개. 방어: TIP·DBC·BIL·IEF·TLT·LQD·BND 중 상위 3개, BIL보다 약한 자리는 BIL | [Keller 2022](https://papers.ssrn.com/sol3/papers.cfm?abstract_id=4166845) |
| `vaa-aggressive` | SPY·VEA·VWO·BND가 모두 양수면 그중 1개, 아니면 LQD·IEF·SHY 중 1개 | [Keller·Keuning 2017](https://papers.ssrn.com/sol3/papers.cfm?abstract_id=3002624) |
| `adm` | SPY와 SCZ 중 1·3·6개월 평균 수익률이 높은 쪽. 둘 다 0 이하면 TLT·TIP 중 최근 1개월이 나은 쪽 | [Engineered Portfolio](https://engineeredportfolio.com/2018/05/02/accelerating-dual-momentum-investing/) |
| `dga` | TIP이 12개월 평균 위, S&P 500 배당수익률 1.6% 이상, 7~15개월 전 장단기 금리차(10년-3개월)가 -0.5%p 아래로 간 적 없음. 모두 맞으면 QQQ·SCHD 중 1개, 아니면 BIL·TLT·PDBC 중 1개나 현금 | [Allocate Smartly의 2024년 1월 개정판 설명](https://allocatesmartly.com/chois-dividend-growth-allocation/) |
| `all-weather` | VTI 30, TLT 40, IEF 15, GLD 7.5, DBC 7.5. 연말 리밸런싱 | Tony Robbins가 공개한 비중 |
| `permanent` | VTI·TLT·GLD·BIL 25씩. 연말에 15~35% 밖으로 나간 자산이 있으면 리밸런싱 | Harry Browne |
| `60-40`, `spy` | 비교 기준 | |

원문과 다른 점:

- 논문은 월말 종가에 판단하고 같은 종가에 산다. 여기서는 **다음 거래일 시가**에 산다.
- 실제 ETF 가격만 쓴다. 논문의 장기 백테스트처럼 상장 전을 지수로 채우지 않는다.
- `dga`는 논문 원문이 아니라 위 글을 보고 썼다. 배당수익률은 SPY의 최근 365일 분배금에 보수 0.0945%를 더해 추정한다. `--dga-min-yield 0`이면 배당수익률 조건을 끈다.

### 데이터

| 내용 | 출처 |
|---|---|
| 일봉 | 토스증권 Open API, 수정 전 가격 |
| 배당, 분할 | Yahoo Finance (비공식 주소라 언제든 막힐 수 있음) |
| 장단기 금리차 | FRED `T10Y3MM` (`curl` 필요) |

토스 수정주가는 분배금을 일부만 반영해서 쓰지 않는다. 모멘텀은 배당을 재투자한 가격으로 계산하고, 실제 잔고에는 배당락일에 배당을 현금으로 넣는다.

받은 데이터는 `data/us/`에 저장되고 git에서 제외된다. 토스 데이터는 재배포할 수 없으니 커밋하지 않는다.

## 전략 연구

파라미터를 여러 값으로 돌려 보고, 좋은 값인지 우연인지 가려낸다. `research/<이름>/study.toml`에 시도할 값을 적고 실행한다. [예제](research/adm-lookbacks/study.toml)

```sh
cargo run --release -- study research/adm-lookbacks

# 하나로 정한 뒤 마지막에 한 번만: 숨겨 둔 기간의 결과를 본다. 숫자는 위 표의 순위
cargo run --release -- study research/adm-lookbacks --open-holdout 5
```

- **숨긴 기간**: `holdout` 날짜부터는 계산도 하지 않는다. 한 번 열면 그 연구에서 다른 후보로는 다시 열 수 없다.
- **구간별 성과**: 그 전 기간을 `folds`개로 나눠 구간마다 연수익률을 보여 준다. 한 구간에서만 좋은 값은 의심한다.
- **전진 검증(walk-forward)**: 구간마다 그 전까지 1등이던 값을 골랐다면 어땠을지 계산한다. 원래 값보다 나쁘면 순위를 믿을 근거가 없다. 값을 바꿔 타는 비용은 넣지 않는다.
- **시도 횟수**: 서로 다른 값을 몇 개나 시도했는지 `log.jsonl`에 쌓는다. 많이 시도할수록 1등의 의미는 줄어든다.

전체 결과는 `results.json`에 저장된다. 가격은 들어 있지 않으니 기록과 함께 커밋해도 된다.

| 전략 | 파라미터 (원래 값) |
|---|---|
| `baa-aggressive` | `average_months` (12), `offensive_count` (1), `defensive_count` (3) |
| `vaa-aggressive` | `max_falling` (0), `offensive_count` (1) |
| `adm` | `lookbacks` ([1, 3, 6]), `bond_lookback` (1) |
| `dga` | `min_dividend_yield` (1.6), `max_inversion` (0.5), `tips_average_months` (12), `defensive_average_months` (6), `lookbacks` ([1, 3, 6, 9, 12]) |

앱의 **연구** 화면은 `research/`의 연구를 같은 방식으로 실행해 후보별 곡선, 파라미터별 히트맵, 구간별 순위로 보여 준다. `study.toml`을 고치고 앱으로 돌아오면 다시 계산한다. 시도 횟수도 똑같이 쌓이고, 숨긴 기간은 명령으로만 열 수 있다.

갤러리와 `allocate`는 숨긴 기간까지 보여 준다. 거기서 본 결과로 후보를 고르면 숨긴 의미가 없다.

## 단일 종목 전략

```sh
cargo run --release -- run --data data/synthetic-daily.csv \
  --fee 0.00015 --sell-tax 0.002 --slippage 0.0005 \
  sma-cross --fast 10 --slow 30
```

`data/synthetic-daily.csv`는 무작위로 만든 가짜 데이터다.

CSV 열은 `timestamp,open,high,low,close,volume`이고 `dividend`는 선택이다. 오래된 순서여야 한다. 시각은 RFC 3339 또는 `YYYY-MM-DD`.

## 구조

| 경로 | 역할 |
|---|---|
| `crates/quand-core` | 엔진: 봉 데이터, 지표, 체결, 잔고, 성과. 외부 의존성 없음 |
| `crates/quand-cli` | `quand` 명령, 데이터 받기, 전략 모음(`src/strategies/`), 연구(`src/study/`) |
| `crates/quand-desktop` | 데스크톱 앱. 의존성이 커서 `-p quand-desktop`을 붙일 때만 빌드된다 |
| `research/` | 전략 연구: 시도할 값, 결과, 기록 |
| `spikes/` | 버릴 수 있는 실험. 워크스페이스에 포함되지 않음 |

## 전략 추가

- 월말에 비중을 정하는 전략: `strategies/momentum.rs`에 `Rule`을 구현하고 `strategies/mod.rs`의 `Allocation`에 추가한다. 구조체의 필드가 곧 `study`의 파라미터이고, `Default`가 원래 값이다.
- 그 밖의 전략: `Strategy`를 구현하고(`sma_cross.rs` 참고) `StrategyArgs`에 추가한다.
- 갤러리에 보이려면 `crates/quand-desktop/src/catalog.rs`에 설명과 보여 줄 코드 항목을 추가한다. 코드는 실제 소스에서 뽑아 쓰므로 복사하지 않는다. `Allocation`에 있는데 갤러리에 없으면 테스트가 실패한다.

전략은 `ctx`로만 데이터를 읽고 주문한다. 미래 데이터를 못 보게 하는 장치이자, 나중에 TypeScript(V8) 전략을 붙일 자리다. 엔진 내부 타입을 전략에 노출하지 않는다.

## 체결 규칙

- 종가에 판단하고 **다음 봉의 시가**에 체결한다. 거래할 자산 중 하나라도 거래량이 0이면 다음 봉까지 기다린다.
- 여러 자산은 모두 거래된 날만 쓴다. 빠진 날의 배당은 다음 봉으로 옮긴다.
- `set_weights`는 목표 비중이 바뀔 때만 거래하고, `rebalance`는 비중이 같아도 다시 맞춘다.
- 매도를 먼저 하고, 현금이 모자라면 매수를 같은 비율로 줄인다.
- 롱 전용이다. 공매도와 레버리지는 오류로 처리한다.
- 거래량 대비 체결 한도와 시장 충격은 반영하지 않는다. 현금 이자는 0이다.
- 끝까지 보유 중인 포지션은 마지막 종가로 평가하고 매도 비용은 빼지 않는다.
- 지표는 봉이 부족하면 `NaN`이고, `NaN`과의 비교는 항상 거짓이다.

## 개발

```sh
cargo test
cargo clippy --all-targets -- -D warnings
cargo run --release -p quand-core --example throughput

# 데스크톱 앱
cargo test -j4 -p quand-desktop
cargo clippy -j4 -p quand-desktop --all-targets -- -D warnings
cargo run --release -j4 -p quand-desktop --example screenshots  # target/screenshots/에 화면 저장
```

Rust 버전은 `rust-toolchain.toml`에 1.100.1로 고정했다. GPUI 0.3.0이 1.98.1에서는 빌드되지 않는다.

## 라이선스

[MIT](LICENSE). `fetch`로 받은 데이터에는 적용되지 않으며, 각 제공처의 약관을 따른다.
