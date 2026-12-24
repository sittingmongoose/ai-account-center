use crate::dash::nullable;
use serde::Deserialize;

pub const ANALYTICS_VIEW_VERSION: u32 = 7;

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct Run {
    #[serde(deserialize_with = "nullable")]
    pub text: String,
    pub strong: bool,
    #[serde(deserialize_with = "nullable")]
    pub tone: String,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct AnalyticsView {
    pub version: u32,
    pub state: PageState,
    pub usage: Usage,
    pub quota: Quota,
    pub agenda: Agenda,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct PageState {
    #[serde(deserialize_with = "nullable")]
    pub range: String,
    #[serde(deserialize_with = "nullable")]
    pub prov: String,
    pub split: bool,
    pub cache: bool,
    #[serde(deserialize_with = "nullable")]
    pub donut: String,
    #[serde(deserialize_with = "nullable")]
    pub heat: String,
    #[serde(deserialize_with = "nullable")]
    pub cbm_sort: String,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct Usage {
    pub available: bool,
    #[serde(deserialize_with = "nullable")]
    pub status_note: String,
    pub cached: bool,
    pub ready: bool,
    pub head: Head,
    #[serde(deserialize_with = "nullable")]
    pub scope: Vec<ScopeLine>,
    #[serde(deserialize_with = "nullable")]
    pub kpis: Vec<Kpi>,
    pub providers: Providers,
    pub picker: Picker,
    #[serde(deserialize_with = "nullable")]
    pub apport_tip: String,
    pub trend: Trend,
    pub cbm: Cbm,
    pub donut: Donut,
    pub sessions: Sessions,
    pub tokens: Tokens,
    pub cache: Cache,
    pub included: Included,
    pub heat: Heat,
    pub daily: Daily,
    pub calendar: Calendar,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct Head {
    #[serde(deserialize_with = "nullable")]
    pub scope: String,
    #[serde(deserialize_with = "nullable")]
    pub read: String,
    pub updating: bool,
    #[serde(deserialize_with = "nullable")]
    pub update_note: String,
    #[serde(deserialize_with = "nullable")]
    pub read_tip: String,
    #[serde(deserialize_with = "nullable")]
    pub date: String,
    pub custom: bool,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct ScopeLine {
    #[serde(deserialize_with = "nullable")]
    pub icon: String,
    #[serde(deserialize_with = "nullable")]
    pub text: String,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct Kpi {
    #[serde(deserialize_with = "nullable")]
    pub key: String,
    #[serde(deserialize_with = "nullable")]
    pub label: String,
    #[serde(deserialize_with = "nullable")]
    pub swatch: String,
    pub has: bool,
    #[serde(deserialize_with = "nullable")]
    pub text: String,
    #[serde(deserialize_with = "nullable")]
    pub tip: String,
    #[serde(deserialize_with = "nullable")]
    pub sub: Vec<Run>,
    pub apport: bool,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct Providers {
    pub shown: bool,
    #[serde(deserialize_with = "nullable")]
    pub label: String,
    #[serde(deserialize_with = "nullable")]
    pub note: String,
    #[serde(deserialize_with = "nullable")]
    pub items: Vec<ProvItem>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct ProvItem {
    #[serde(deserialize_with = "nullable")]
    pub key: String,
    #[serde(deserialize_with = "nullable")]
    pub label: String,
    #[serde(deserialize_with = "nullable")]
    pub mark: String,
    #[serde(deserialize_with = "nullable")]
    pub value: String,
    pub quiet: bool,
    #[serde(deserialize_with = "nullable")]
    pub tip: String,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct Picker {
    #[serde(deserialize_with = "nullable")]
    pub items: Vec<PickItem>,
    #[serde(deserialize_with = "nullable")]
    pub label: String,
    #[serde(deserialize_with = "nullable")]
    pub mark: String,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct PickItem {
    #[serde(deserialize_with = "nullable")]
    pub value: String,
    #[serde(deserialize_with = "nullable")]
    pub label: String,
    #[serde(deserialize_with = "nullable")]
    pub mark: String,
    #[serde(deserialize_with = "nullable")]
    pub tokens: String,
    pub off: bool,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct Trend {
    pub w: f64,
    pub h: f64,
    pub pw: f64,
    pub ph: f64,
    #[serde(deserialize_with = "nullable")]
    pub sub: String,
    pub cost_shown: bool,
    pub empty: bool,
    #[serde(deserialize_with = "nullable")]
    pub empty_text: String,
    #[serde(deserialize_with = "nullable")]
    pub y_ticks: Vec<YTick>,
    #[serde(deserialize_with = "nullable")]
    pub x_ticks: Vec<XTick>,
    #[serde(deserialize_with = "nullable")]
    pub minor: String,
    pub tail_x: f64,
    #[serde(deserialize_with = "nullable")]
    pub tail_label: String,
    #[serde(deserialize_with = "nullable")]
    pub hatch: String,
    #[serde(deserialize_with = "nullable")]
    pub clip_note: String,
    #[serde(deserialize_with = "nullable")]
    pub buckets: Vec<Bucket>,
    #[serde(deserialize_with = "nullable")]
    pub lut: Vec<i32>,
    #[serde(deserialize_with = "nullable")]
    pub legend: Vec<LegendItem>,
    pub paths: TrendPaths,
    #[serde(deserialize_with = "nullable")]
    pub gaps: Vec<TrendGap>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct TrendGap {
    pub x0: f64,
    pub x1: f64,
    #[serde(deserialize_with = "nullable")]
    pub label: String,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct YTick {
    pub y: f64,
    #[serde(deserialize_with = "nullable")]
    pub left: String,
    #[serde(deserialize_with = "nullable")]
    pub right: String,
    #[serde(deserialize_with = "nullable")]
    pub label: String,
    pub base: bool,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct XTick {
    pub x: f64,
    #[serde(deserialize_with = "nullable")]
    pub label: String,
    pub major: bool,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct Bucket {
    pub x: f64,
    pub y_tok: f64,
    pub y_cost: f64,
    #[serde(deserialize_with = "nullable")]
    pub time: String,
    #[serde(deserialize_with = "nullable")]
    pub vin: String,
    #[serde(deserialize_with = "nullable")]
    pub vout: String,
    #[serde(deserialize_with = "nullable")]
    pub vcw: String,
    #[serde(deserialize_with = "nullable")]
    pub vcr: String,
    #[serde(deserialize_with = "nullable")]
    pub all: String,
    #[serde(deserialize_with = "nullable")]
    pub cost: String,
    pub cr_dim: bool,
    #[serde(deserialize_with = "nullable")]
    pub by_provider: String,
    #[serde(deserialize_with = "nullable")]
    pub foot: String,
    #[serde(deserialize_with = "nullable")]
    pub foot2: String,
    pub gap: bool,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct LegendItem {
    #[serde(deserialize_with = "nullable")]
    pub key: String,
    #[serde(deserialize_with = "nullable")]
    pub label: String,
    #[serde(deserialize_with = "nullable")]
    pub note: String,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct TrendPaths {
    #[serde(deserialize_with = "nullable")]
    pub total: String,
    #[serde(deserialize_with = "nullable")]
    pub total_line: String,
    #[serde(deserialize_with = "nullable")]
    pub cost: String,
    #[serde(deserialize_with = "nullable")]
    pub band0: String,
    #[serde(deserialize_with = "nullable")]
    pub band1: String,
    #[serde(deserialize_with = "nullable")]
    pub band2: String,
    #[serde(deserialize_with = "nullable")]
    pub band3: String,
    #[serde(deserialize_with = "nullable")]
    pub line0: String,
    #[serde(deserialize_with = "nullable")]
    pub line1: String,
    #[serde(deserialize_with = "nullable")]
    pub line2: String,
    #[serde(deserialize_with = "nullable")]
    pub line3: String,
}

impl TrendPaths {
    pub fn all(&self) -> [&str; 11] {
        [
            &self.total,
            &self.total_line,
            &self.cost,
            &self.band0,
            &self.band1,
            &self.band2,
            &self.band3,
            &self.line0,
            &self.line1,
            &self.line2,
            &self.line3,
        ]
    }
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct Cbm {
    #[serde(deserialize_with = "nullable")]
    pub sub: String,
    #[serde(deserialize_with = "nullable")]
    pub note: String,
    #[serde(deserialize_with = "nullable")]
    pub sort: String,
    #[serde(deserialize_with = "nullable")]
    pub rows: Vec<ModelRow>,
    #[serde(deserialize_with = "nullable")]
    pub foot: String,
    #[serde(deserialize_with = "nullable")]
    pub empty: String,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct ModelRow {
    #[serde(deserialize_with = "nullable")]
    pub key: String,
    #[serde(deserialize_with = "nullable")]
    pub name: String,
    #[serde(deserialize_with = "nullable")]
    pub provider: String,
    pub idx: i32,
    pub w: f64,
    pub fin: f64,
    pub fout: f64,
    pub fcw: f64,
    pub fcr: f64,
    #[serde(deserialize_with = "nullable")]
    pub tip_in: String,
    #[serde(deserialize_with = "nullable")]
    pub tip_out: String,
    #[serde(deserialize_with = "nullable")]
    pub tip_cw: String,
    #[serde(deserialize_with = "nullable")]
    pub tip_cr: String,
    #[serde(deserialize_with = "nullable")]
    pub tok: String,
    #[serde(deserialize_with = "nullable")]
    pub tok_tip: String,
    #[serde(deserialize_with = "nullable")]
    pub cost: String,
    pub cost_na: bool,
    pub partial: bool,
    #[serde(deserialize_with = "nullable")]
    pub share: String,
    #[serde(deserialize_with = "nullable")]
    pub sub: String,
    #[serde(deserialize_with = "nullable")]
    pub usage: String,
    #[serde(deserialize_with = "nullable")]
    pub types: Vec<TypeRow>,
    #[serde(deserialize_with = "nullable")]
    pub io: String,
    #[serde(deserialize_with = "nullable")]
    pub io_note: String,
    #[serde(deserialize_with = "nullable")]
    pub io_quiet: String,
    #[serde(deserialize_with = "nullable")]
    pub rate: String,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct TypeRow {
    #[serde(deserialize_with = "nullable")]
    pub key: String,
    #[serde(deserialize_with = "nullable")]
    pub label: String,
    #[serde(deserialize_with = "nullable")]
    pub tok: String,
    #[serde(deserialize_with = "nullable")]
    pub tip: String,
    #[serde(deserialize_with = "nullable")]
    pub cost: String,
    pub w: f64,
    pub none: bool,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct Donut {
    #[serde(deserialize_with = "nullable")]
    pub sub: String,
    #[serde(deserialize_with = "nullable")]
    pub note: String,
    #[serde(deserialize_with = "nullable")]
    pub mode: String,
    #[serde(deserialize_with = "nullable")]
    pub segs: Vec<Seg>,
    #[serde(deserialize_with = "nullable")]
    pub lut: Vec<i32>,
    #[serde(deserialize_with = "nullable")]
    pub legend: Vec<DonutLegend>,
    #[serde(deserialize_with = "nullable")]
    pub centre: String,
    #[serde(deserialize_with = "nullable")]
    pub centre_label: String,
    #[serde(deserialize_with = "nullable")]
    pub centre_short: String,
    #[serde(deserialize_with = "nullable")]
    pub unit: String,
    pub empty: bool,
    #[serde(deserialize_with = "nullable")]
    pub empty_text: String,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct Seg {
    #[serde(deserialize_with = "nullable")]
    pub key: String,
    #[serde(deserialize_with = "nullable")]
    pub name: String,
    #[serde(deserialize_with = "nullable")]
    pub provider: String,
    pub mix: f64,
    pub other: bool,
    #[serde(deserialize_with = "nullable")]
    pub model: String,
    #[serde(deserialize_with = "nullable")]
    pub tip: String,
    pub idx: i32,
    pub a0: f64,
    pub a1: f64,
    #[serde(deserialize_with = "nullable")]
    pub share: String,
    #[serde(deserialize_with = "nullable")]
    pub value: String,
    #[serde(deserialize_with = "nullable")]
    pub value_tip: String,
    pub label: bool,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct DonutLegend {
    pub seg: Seg,
    #[serde(deserialize_with = "nullable")]
    pub kind: String,
    pub open: bool,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct Sessions {
    #[serde(deserialize_with = "nullable")]
    pub sub: String,
    #[serde(deserialize_with = "nullable")]
    pub note: String,
    #[serde(deserialize_with = "nullable")]
    pub foot: String,
    #[serde(deserialize_with = "nullable")]
    pub more_sub: String,
    #[serde(deserialize_with = "nullable")]
    pub stats: Vec<Stat>,
    #[serde(deserialize_with = "nullable")]
    pub rows: Vec<SessProvider>,
    #[serde(deserialize_with = "nullable")]
    pub recent: Vec<SessRow>,
    #[serde(deserialize_with = "nullable")]
    pub recent_more: Vec<SessRow>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct Stat {
    #[serde(deserialize_with = "nullable")]
    pub key: String,
    #[serde(deserialize_with = "nullable")]
    pub label: String,
    pub has: bool,
    #[serde(deserialize_with = "nullable")]
    pub text: String,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct SessProvider {
    #[serde(deserialize_with = "nullable")]
    pub provider: String,
    #[serde(deserialize_with = "nullable")]
    pub label: String,
    #[serde(deserialize_with = "nullable")]
    pub sessions: String,
    #[serde(deserialize_with = "nullable")]
    pub per: String,
    #[serde(deserialize_with = "nullable")]
    pub events: String,
    #[serde(deserialize_with = "nullable")]
    pub events_tip: String,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct SessRow {
    #[serde(deserialize_with = "nullable")]
    pub tool: String,
    #[serde(deserialize_with = "nullable")]
    pub models: String,
    #[serde(deserialize_with = "nullable")]
    pub tokens: String,
    #[serde(deserialize_with = "nullable")]
    pub cost: String,
    #[serde(deserialize_with = "nullable")]
    pub when: String,
    #[serde(deserialize_with = "nullable")]
    pub tip: String,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct Tokens {
    #[serde(deserialize_with = "nullable")]
    pub sub: String,
    #[serde(deserialize_with = "nullable")]
    pub rows: Vec<TokRow>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct TokRow {
    #[serde(deserialize_with = "nullable")]
    pub key: String,
    #[serde(deserialize_with = "nullable")]
    pub label: String,
    pub wt: f64,
    pub wc: f64,
    #[serde(deserialize_with = "nullable")]
    pub tok: String,
    #[serde(deserialize_with = "nullable")]
    pub tok_tip: String,
    #[serde(deserialize_with = "nullable")]
    pub tok_share: String,
    #[serde(deserialize_with = "nullable")]
    pub cost: String,
    #[serde(deserialize_with = "nullable")]
    pub cost_share: String,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct Cache {
    #[serde(deserialize_with = "nullable")]
    pub sub: String,
    pub has_hit: bool,
    #[serde(deserialize_with = "nullable")]
    pub hit_text: String,
    pub has_save: bool,
    pub save_partial: bool,
    #[serde(deserialize_with = "nullable")]
    pub save_text: String,
    pub has_ccost: bool,
    #[serde(deserialize_with = "nullable")]
    pub ccost_text: String,
    #[serde(deserialize_with = "nullable")]
    pub ccost_share: String,
    pub reads: CacheSide,
    pub writes: CacheSide,
    pub read_frac: f64,
    #[serde(deserialize_with = "nullable")]
    pub note: String,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct CacheSide {
    #[serde(deserialize_with = "nullable")]
    pub tok: String,
    #[serde(deserialize_with = "nullable")]
    pub tip: String,
    #[serde(deserialize_with = "nullable")]
    pub share: String,
    #[serde(deserialize_with = "nullable")]
    pub cost: String,
    pub w: f64,
    #[serde(deserialize_with = "nullable")]
    pub note: String,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct Included {
    pub shown: bool,
    #[serde(deserialize_with = "nullable")]
    pub label: String,
    #[serde(deserialize_with = "nullable")]
    pub line: String,
    #[serde(deserialize_with = "nullable")]
    pub hosts: Vec<String>,
    #[serde(deserialize_with = "nullable")]
    pub rows: Vec<IncRow>,
    #[serde(deserialize_with = "nullable")]
    pub foot: String,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct IncRow {
    #[serde(deserialize_with = "nullable")]
    pub tool: String,
    #[serde(deserialize_with = "nullable")]
    pub cells: Vec<IncCell>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct IncCell {
    #[serde(deserialize_with = "nullable")]
    pub id: String,
    #[serde(deserialize_with = "nullable")]
    pub text: String,
    #[serde(deserialize_with = "nullable")]
    pub tone: String,
    #[serde(deserialize_with = "nullable")]
    pub tip: String,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct Heat {
    #[serde(deserialize_with = "nullable")]
    pub mode: String,
    #[serde(deserialize_with = "nullable")]
    pub sub: String,
    #[serde(deserialize_with = "nullable")]
    pub cells: Vec<HeatCell>,
    #[serde(deserialize_with = "nullable")]
    pub days: Vec<String>,
    #[serde(deserialize_with = "nullable")]
    pub hours: Vec<String>,
    #[serde(deserialize_with = "nullable")]
    pub busiest: String,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct HeatCell {
    pub state: i32,
    pub k: f64,
    #[serde(deserialize_with = "nullable")]
    pub tip: String,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct Daily {
    #[serde(deserialize_with = "nullable")]
    pub title: String,
    #[serde(deserialize_with = "nullable")]
    pub sub: String,
    #[serde(deserialize_with = "nullable")]
    pub y_ticks: Vec<YTick>,
    #[serde(deserialize_with = "nullable")]
    pub bars: Vec<DailyBar>,
    pub empty: bool,
    #[serde(deserialize_with = "nullable")]
    pub empty_text: String,
    pub show_claude: bool,
    pub show_codex: bool,
    pub show_other: bool,
    #[serde(deserialize_with = "nullable")]
    pub claude_label: String,
    #[serde(deserialize_with = "nullable")]
    pub codex_label: String,
    #[serde(deserialize_with = "nullable")]
    pub other_label: String,
    #[serde(deserialize_with = "nullable")]
    pub other_hue: String,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct DailyBar {
    pub h: f64,
    pub cl: f64,
    pub cx: f64,
    #[serde(deserialize_with = "nullable")]
    pub label: String,
    #[serde(deserialize_with = "nullable")]
    pub time: String,
    #[serde(deserialize_with = "nullable")]
    pub rows: Vec<DailyRow>,
    #[serde(deserialize_with = "nullable")]
    pub total: String,
    #[serde(deserialize_with = "nullable")]
    pub foot: String,
    pub gap: bool,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct DailyRow {
    #[serde(deserialize_with = "nullable")]
    pub p: String,
    #[serde(deserialize_with = "nullable")]
    pub label: String,
    #[serde(deserialize_with = "nullable")]
    pub value: String,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct Calendar {
    #[serde(deserialize_with = "nullable")]
    pub cells: Vec<Day>,
    #[serde(deserialize_with = "nullable")]
    pub months: Vec<CalMonth>,
    #[serde(deserialize_with = "nullable")]
    pub quick: Vec<CalQuick>,
    pub lo: i32,
    pub hi: i32,
    pub first_n: i32,
    pub last_n: i32,
    #[serde(deserialize_with = "nullable")]
    pub note: String,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct CalMonth {
    #[serde(deserialize_with = "nullable")]
    pub label: String,
    pub first: i32,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct CalQuick {
    #[serde(deserialize_with = "nullable")]
    pub label: String,
    pub lo: i32,
    pub hi: i32,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct Day {
    #[serde(deserialize_with = "nullable")]
    pub day: String,
    pub n: i32,
    #[serde(deserialize_with = "nullable")]
    pub label: String,
    #[serde(deserialize_with = "nullable")]
    pub month: String,
    pub off: bool,
    pub today: bool,
    #[serde(deserialize_with = "nullable")]
    pub long: String,
    pub m: i32,
    pub pad: bool,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct Quota {
    #[serde(deserialize_with = "nullable")]
    pub sub: String,
    #[serde(deserialize_with = "nullable")]
    pub ticks: Vec<QTick>,
    #[serde(deserialize_with = "nullable")]
    pub groups: Vec<QGroup>,
    #[serde(deserialize_with = "nullable")]
    pub focus: Vec<Focus>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct QTick {
    pub pos: f64,
    #[serde(deserialize_with = "nullable")]
    pub label: String,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct QGroup {
    #[serde(deserialize_with = "nullable")]
    pub provider: String,
    #[serde(deserialize_with = "nullable")]
    pub label: String,
    pub count: u32,
    #[serde(deserialize_with = "nullable")]
    pub meta: String,
    pub collapsed: bool,
    #[serde(deserialize_with = "nullable")]
    pub rows: Vec<QRow>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct QRow {
    #[serde(deserialize_with = "nullable")]
    pub id: String,
    #[serde(deserialize_with = "nullable")]
    pub provider: String,
    #[serde(deserialize_with = "nullable")]
    pub label: String,
    #[serde(deserialize_with = "nullable")]
    pub plan: String,
    #[serde(deserialize_with = "nullable")]
    pub win: String,
    pub has_value: bool,
    pub cached: bool,
    #[serde(deserialize_with = "nullable")]
    pub value_text: String,
    pub sev: i32,
    #[serde(deserialize_with = "nullable")]
    pub next: String,
    #[serde(deserialize_with = "nullable")]
    pub next_tip: String,
    pub open: bool,
    #[serde(deserialize_with = "nullable")]
    pub calm_line: String,
    #[serde(deserialize_with = "nullable")]
    pub warn_line: String,
    #[serde(deserialize_with = "nullable")]
    pub crit_line: String,
    #[serde(deserialize_with = "nullable")]
    pub over_line: String,
    #[serde(deserialize_with = "nullable")]
    pub calm_fill: String,
    #[serde(deserialize_with = "nullable")]
    pub warn_fill: String,
    #[serde(deserialize_with = "nullable")]
    pub crit_fill: String,
    #[serde(deserialize_with = "nullable")]
    pub over_fill: String,
    #[serde(deserialize_with = "nullable")]
    pub limit: String,
    #[serde(deserialize_with = "nullable")]
    pub na: String,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct Focus {
    #[serde(deserialize_with = "nullable")]
    pub id: String,
    #[serde(deserialize_with = "nullable")]
    pub provider: String,
    pub w: f64,
    pub h: f64,
    pub comparable: bool,
    pub compare: bool,
    #[serde(deserialize_with = "nullable")]
    pub cmp_label: String,
    #[serde(deserialize_with = "nullable")]
    pub empty: String,
    #[serde(deserialize_with = "nullable")]
    pub shapes: Vec<Shape>,
    #[serde(deserialize_with = "nullable")]
    pub labels: Vec<Label>,
    #[serde(deserialize_with = "nullable")]
    pub dots: Vec<Dot>,
    #[serde(deserialize_with = "nullable")]
    pub legend: Vec<FocusLegend>,
    #[serde(deserialize_with = "nullable")]
    pub stops: Vec<Stop>,
    #[serde(deserialize_with = "nullable")]
    pub lut: Vec<i32>,
    #[serde(deserialize_with = "nullable")]
    pub foot: String,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct Shape {
    #[serde(deserialize_with = "nullable")]
    pub d: String,
    #[serde(deserialize_with = "nullable")]
    pub stroke: String,
    #[serde(deserialize_with = "nullable")]
    pub fill: String,
    pub sw: f64,
    pub op: f64,
    pub shade: i32,
    pub round: bool,
    pub layer: i32,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct Label {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    #[serde(deserialize_with = "nullable")]
    pub text: String,
    #[serde(deserialize_with = "nullable")]
    pub color: String,
    pub shade: i32,
    pub plate: bool,
    pub px: f64,
    pub py: f64,
    pub pw: f64,
    pub ph: f64,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct Dot {
    pub x: f64,
    pub y: f64,
    pub shade: i32,
    pub r: f64,
    #[serde(deserialize_with = "nullable")]
    pub fill: String,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct FocusLegend {
    #[serde(deserialize_with = "nullable")]
    pub name: String,
    #[serde(deserialize_with = "nullable")]
    pub kind: String,
    pub shade: i32,
    pub dash: i32,
    pub width: f64,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct Stop {
    pub x: f64,
    #[serde(deserialize_with = "nullable")]
    pub time: String,
    pub proj: bool,
    #[serde(deserialize_with = "nullable")]
    pub rows: Vec<StopRow>,
    pub dot_y: f64,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct StopRow {
    pub cached: bool,
    #[serde(deserialize_with = "nullable")]
    pub name: String,
    #[serde(deserialize_with = "nullable")]
    pub value: String,
    pub shade: i32,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct Agenda {
    pub empty: bool,
    #[serde(deserialize_with = "nullable")]
    pub a: Vec<AgendaRow>,
    #[serde(deserialize_with = "nullable")]
    pub b: Vec<AgendaRow>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct AgendaRow {
    #[serde(deserialize_with = "nullable")]
    pub kind: String,
    #[serde(deserialize_with = "nullable")]
    pub day: String,
    #[serde(deserialize_with = "nullable")]
    pub hint: String,
    #[serde(deserialize_with = "nullable")]
    pub time: String,
    #[serde(deserialize_with = "nullable")]
    pub rel: String,
    #[serde(deserialize_with = "nullable")]
    pub provider: String,
    #[serde(deserialize_with = "nullable")]
    pub who: String,
    #[serde(deserialize_with = "nullable")]
    pub what: String,
    #[serde(deserialize_with = "nullable")]
    pub now: Vec<Run>,
    #[serde(deserialize_with = "nullable")]
    pub tip: String,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct LoadState {
    pub loading: bool,
    #[serde(deserialize_with = "nullable")]
    pub error: String,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Fresh {
    pub shown: bool,
    pub updating: bool,
    pub stale: bool,
    pub failed: bool,
    pub as_of: Option<f64>,
    #[serde(deserialize_with = "nullable")]
    pub note: String,
    #[serde(deserialize_with = "nullable")]
    pub tip: String,
}

pub fn parse(json: &str) -> Option<AnalyticsView> {
    if json.is_empty() {
        return None;
    }
    let view: AnalyticsView = serde_json::from_str(json).ok()?;
    (view.version == ANALYTICS_VIEW_VERSION).then_some(view)
}
