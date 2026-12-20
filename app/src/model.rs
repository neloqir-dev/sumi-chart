//! 保存される設定と、画面間で共有する型。

use crate::data::Tf;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use sumi_core::Bar;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug, Serialize, Deserialize)]
pub enum Tool {
    Cursor,
    Trend,
    Ray,
    HLine,
    VLine,
    Rect,
    Channel,
    Fib,
    Measure,
    Text,
    Brush,
    Arrow,
    ExtLine,
    Ellipse,
    Position,
    Xabcd,
}

impl Tool {
    /// 説明を省いた短い名前(一覧に出す)
    pub fn short(self) -> &'static str {
        self.name().split(['(', ':', '・']).next().unwrap_or("").trim()
    }

    /// 置く点の数。Brush はなぞった分だけ
    pub fn points(self) -> usize {
        match self {
            Tool::HLine | Tool::VLine | Tool::Text => 1,
            Tool::Channel => 3,
            Tool::Xabcd => 5,
            _ => 2,
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Tool::Cursor => crate::t("カーソル", "Cursor"),
            Tool::Trend => crate::t("トレンドライン", "Trend line"),
            Tool::Ray => crate::t("レイ(片側に延長)", "Ray"),
            Tool::HLine => crate::t("水平線", "Horizontal line"),
            Tool::VLine => crate::t("垂直線", "Vertical line"),
            Tool::Rect => crate::t("長方形", "Rectangle"),
            Tool::Channel => crate::t("平行チャネル", "Parallel channel"),
            Tool::Fib => crate::t("フィボナッチ・リトレースメント", "Fib retracement"),
            Tool::Measure => crate::t("ものさし(値幅・期間)", "Measure"),
            Tool::Text => crate::t("テキスト", "Text"),
            Tool::Brush => crate::t("ブラシ", "Brush"),
            Tool::Arrow => crate::t("矢印", "Arrow"),
            Tool::ExtLine => crate::t("延長線(両側に延長)", "Extended line"),
            Tool::Ellipse => crate::t("楕円", "Ellipse"),
            Tool::Xabcd => crate::t("XABCDパターン(X→A→B→C→D の順に5点。比率が出ます)", "XABCD pattern: click X, A, B, C, D; ratios are shown"),
            Tool::Position => crate::t("ポジション(建値→利確の順に2点。損切りはあとで動かせます)", "Position: click entry, then target; drag the stop afterwards"),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Drawing {
    pub kind: Tool,
    /// (時刻ミリ秒, 価格)。時間足を変えても同じ場所に出る
    pub pts: Vec<(i64, f64)>,
    pub color: [u8; 4],
    pub width: f32,
    pub text: String,
    /// 見分けるための番号(ほかの端末と同期しても、動かした線が同じ線だと分かるように)。0 は以前の版のもの
    #[serde(default)]
    pub id: u64,
    #[serde(default, skip_serializing_if = "is_default")]
    pub look: Look,
    /// この時間足では出さない
    #[serde(default, skip_serializing_if = "is_default")]
    pub hide_tf: Vec<Tf>,
}

/// 変えていない項目は保存しない(同期で送る量を増やさず、前の版の中身とも同じに見えるように)
fn is_default<T: Default + PartialEq>(v: &T) -> bool {
    *v == T::default()
}

/// 線の種類
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
pub enum Dash {
    #[default]
    Solid,
    Dash,
    Dot,
}

impl Dash {
    pub const ALL: [Dash; 3] = [Dash::Solid, Dash::Dash, Dash::Dot];
    pub fn name(self) -> &'static str {
        match self {
            Dash::Solid => crate::t("実線", "Solid"),
            Dash::Dash => crate::t("破線", "Dashed"),
            Dash::Dot => crate::t("点線", "Dotted"),
        }
    }
}

/// フィボナッチの段
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct Level {
    pub v: f64,
    pub on: bool,
    /// None は線と同じ色
    #[serde(default)]
    pub color: Option<[u8; 4]>,
}

impl Level {
    pub fn defaults() -> Vec<Level> {
        let on = [0.0, 0.236, 0.382, 0.5, 0.618, 0.786, 1.0].map(|v| Level { v, on: true, color: None });
        on.into_iter().chain([1.272, 1.618, 2.618].map(|v| Level { v, on: false, color: None })).collect()
    }
}

/// 描画の、色と太さのほかの見た目。何も変えていなければ、その種類の既定の見た目
#[derive(Clone, PartialEq, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Look {
    pub dash: Dash,
    /// 塗りの色。None はその種類の既定(長方形などは線の色を薄く)、透明なら塗らない
    pub fill: Option<[u8; 4]>,
    /// 上げ・利確の色、下げ・損切りの色(ポジションとものさし)
    pub win: Option<[u8; 4]>,
    pub lose: Option<[u8; 4]>,
    /// 文字の大きさ(0 は既定)
    pub size: f32,
    /// 値段や比率の文字を出さない
    pub no_label: bool,
    /// フィボナッチを、引いた範囲より右に延ばさない
    pub short: bool,
    /// フィボナッチの段(空なら既定の7段)
    pub levels: Vec<Level>,
}

impl Look {
    /// 出すフィボナッチの段
    pub fn shown_levels(&self) -> Vec<(f64, Option<[u8; 4]>)> {
        let d;
        let l = if self.levels.is_empty() {
            d = Level::defaults();
            &d
        } else {
            &self.levels
        };
        l.iter().filter(|l| l.on).map(|l| (l.v, l.color)).collect()
    }
}

/// 道具ごとに決めた、次から描くときの見た目
#[derive(Clone, PartialEq, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Preset {
    /// None は、左のバーで選んでいる色
    pub color: Option<[u8; 4]>,
    pub width: f32,
    pub look: Look,
    pub hide_tf: Vec<Tf>,
}

pub type Presets = BTreeMap<Tool, Preset>;

pub const DRAW_W: f32 = 1.5;

impl Drawing {
    /// 新しい描画。いま見ている足では、必ず出るようにする
    pub fn new(presets: &Presets, color: [u8; 4], tf: Tf, kind: Tool, pts: Vec<(i64, f64)>, text: String) -> Self {
        let p = presets.get(&kind).cloned().unwrap_or_default();
        Drawing {
            kind,
            pts,
            color: p.color.unwrap_or(color),
            width: if p.width > 0.0 { p.width } else { DRAW_W },
            text,
            id: crate::rand_id(),
            look: p.look,
            hide_tf: p.hide_tf.into_iter().filter(|t| *t != tf).collect(),
        }
    }

    pub fn text_size(&self) -> f32 {
        if self.look.size > 0.0 { self.look.size } else { 14.0 }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum ChartKind {
    Candle,
    HeikinAshi,
    Bar,
    Line,
    Area,
}

impl ChartKind {
    pub const ALL: [ChartKind; 5] = [ChartKind::Candle, ChartKind::HeikinAshi, ChartKind::Bar, ChartKind::Line, ChartKind::Area];
    pub fn name(self) -> &'static str {
        match self {
            ChartKind::Candle => crate::t("ローソク足", "Candles"),
            ChartKind::HeikinAshi => crate::t("平均足", "Heikin Ashi"),
            ChartKind::Bar => crate::t("バー", "Bars"),
            ChartKind::Line => crate::t("ライン", "Line"),
            ChartKind::Area => crate::t("エリア", "Area"),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum AlertCond {
    Above,
    Below,
    Cross,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Alert {
    pub symbol: String,
    pub price: f64,
    pub cond: AlertCond,
    pub active: bool,
    pub fired_at: Option<i64>,
    /// 直前に見た価格。またいだかどうかの判定に使う
    #[serde(skip)]
    pub last: Option<f64>,
    /// 見分けるための番号
    #[serde(default)]
    pub id: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum IndKind {
    Builtin(String),
    Script(String),
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct IndCfg {
    pub uid: u64,
    pub kind: IndKind,
    pub params: Vec<f64>,
    pub visible: bool,
    /// 線ごとの色の上書き(None は指標の既定色)
    #[serde(default)]
    pub colors: Vec<Option<[u8; 4]>>,
    /// 線の太さの上書き(0 は既定)
    #[serde(default)]
    pub width: f32,
    /// 上位の足で計算する(None は画面と同じ足)
    #[serde(default)]
    pub tf: Option<Tf>,
    #[serde(default, skip_serializing_if = "is_default")]
    pub look: IndLook,
    /// この時間足では出さない
    #[serde(default, skip_serializing_if = "is_default")]
    pub hide_tf: Vec<Tf>,
    /// すべての画面で共通の指標か(描画中だけ使う印。保存先のリストで決まる)
    #[serde(skip)]
    pub global: bool,
}

/// 指標の線1本ごとの見た目
#[derive(Clone, Copy, PartialEq, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct PlotLook {
    /// 0 は既定
    pub width: f32,
    pub dash: Dash,
    pub hide: bool,
}

/// 指標の水平線(RSI の 70・30 など)の上書き
#[derive(Clone, Copy, PartialEq, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct LevelLook {
    pub v: Option<f64>,
    pub color: Option<[u8; 4]>,
    pub hide: bool,
}

/// 指標の、線の色のほかの見た目。番号は、指標が出す順
#[derive(Clone, PartialEq, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct IndLook {
    /// 上げ・下げで色を分けるもの(出来高など)の色。None はローソク足と同じ
    pub up: Option<[u8; 4]>,
    pub down: Option<[u8; 4]>,
    pub plots: Vec<PlotLook>,
    pub levels: Vec<LevelLook>,
    pub fills: Vec<Option<[u8; 4]>>,
}

/// k 番目の書き込み先。足りなければ延ばす
pub fn slot<T: Default + Clone>(v: &mut Vec<T>, k: usize) -> &mut T {
    if v.len() <= k {
        v.resize(k + 1, T::default());
    }
    &mut v[k]
}

impl IndCfg {
    /// この時間足で出すか
    pub fn shown(&self, tf: Tf) -> bool {
        self.visible && !self.hide_tf.contains(&tf)
    }

    pub fn new(uid: u64, kind: IndKind, params: Vec<f64>) -> Self {
        IndCfg { uid, kind, params, visible: true, colors: Vec::new(), width: 0.0, tf: None, look: IndLook::default(), hide_tf: Vec::new(), global: false }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct WatchList {
    pub name: String,
    pub symbols: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PaneCfg {
    pub symbol: String,
    pub tf: Tf,
    pub kind: ChartKind,
    pub log: bool,
    pub inds: Vec<IndCfg>,
    /// 重ねて比べる銘柄
    #[serde(default)]
    pub compare: Vec<String>,
    /// 価格帯別出来高(表示範囲)
    #[serde(default)]
    pub vp: bool,
}

/// 指標の組み合わせに名前を付けて取っておいたもの
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct IndTemplate {
    pub name: String,
    pub inds: Vec<IndCfg>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ScriptDoc {
    pub name: String,
    pub src: String,
}

pub fn time_to_idx(bars: &[Bar], t: i64, tf_ms: i64) -> f64 {
    let n = bars.len();
    if n == 0 {
        return 0.0;
    }
    if t <= bars[0].t {
        return (t - bars[0].t) as f64 / tf_ms as f64;
    }
    if t >= bars[n - 1].t {
        return (n - 1) as f64 + (t - bars[n - 1].t) as f64 / tf_ms as f64;
    }
    let j = bars.partition_point(|b| b.t <= t);
    let (a, b) = (&bars[j - 1], &bars[j]);
    (j - 1) as f64 + (t - a.t) as f64 / (b.t - a.t) as f64
}

pub fn idx_to_time(bars: &[Bar], idx: f64, tf_ms: i64) -> i64 {
    let n = bars.len();
    if n == 0 {
        return 0;
    }
    if idx <= 0.0 {
        return bars[0].t + (idx * tf_ms as f64) as i64;
    }
    if idx >= (n - 1) as f64 {
        return bars[n - 1].t + ((idx - (n - 1) as f64) * tf_ms as f64) as i64;
    }
    let j = idx.floor() as usize;
    bars[j].t + ((idx - j as f64) * (bars[j + 1].t - bars[j].t) as f64) as i64
}

/// v をそのまま表すのに要る小数の桁数。lo〜hi に収める。
/// データ元によっては float(7桁ほどの精度)の端数が付くので、その分の違いは無視する
fn digits_in(v: f64, lo: usize, hi: usize) -> usize {
    let a = v.abs();
    (lo..hi).find(|d| ((a * 10f64.powi(*d as i32)).round() / 10f64.powi(*d as i32) - a).abs() <= a * 2e-7).unwrap_or(hi)
}

/// 値段の桁数。大きさに合わせて、細かすぎず、端数も落とさないようにする
pub fn fmt_price(v: f64) -> String {
    if !v.is_finite() {
        return "—".into();
    }
    let a = v.abs();
    let d = if a >= 10_000.0 {
        2
    } else if a >= 100.0 {
        digits_in(v, 2, 3)
    } else if a >= 1.0 {
        digits_in(v, 3, 5)
    } else if a >= 0.01 {
        digits_in(v, 5, 6)
    } else if a > 0.0 {
        // ごく小さい値段は、0 でない数字が4〜5つ見えるところまで
        let lead = (-a.log10()).floor() as usize;
        digits_in(v, (lead + 4).min(14), (lead + 5).min(14))
    } else {
        2
    };
    group(&format!("{v:.d$}"))
}

/// 整数の部分に、3桁ごとの「,」を入れる
pub fn group(s: &str) -> String {
    let (int, frac) = s.split_once('.').unwrap_or((s, ""));
    let neg = int.starts_with('-');
    let digits: Vec<char> = int.trim_start_matches('-').chars().collect();
    let mut out = String::new();
    for (i, c) in digits.iter().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(*c);
    }
    format!("{}{}{}{}", if neg { "-" } else { "" }, out, if frac.is_empty() { "" } else { "." }, frac)
}

/// 数量を、刻みの桁までで書く
pub fn fmt_qty(v: f64, step: f64) -> String {
    group(&format!("{:.*}", sumi_core::lot::digits(step), v))
}

pub fn fmt_compact(v: f64) -> String {
    if !v.is_finite() {
        return "—".into();
    }
    let a = v.abs();
    if a >= 1e9 {
        format!("{:.2}B", v / 1e9)
    } else if a >= 1e6 {
        format!("{:.2}M", v / 1e6)
    } else if a >= 1e4 {
        format!("{:.1}K", v / 1e3)
    } else if a >= 100.0 {
        format!("{v:.1}")
    } else if a >= 1.0 {
        format!("{v:.2}")
    } else if a >= 0.001 || a == 0.0 {
        format!("{:.4}", v + 0.0)
    } else {
        fmt_price(v)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn looks_are_optional_and_presets_apply() {
        // 前の版の描画・指標がそのまま読め、変えていない項目は書き出さない
        let old = r#"{"kind":"HLine","pts":[[1,5.0]],"color":[1,2,3,4],"width":1.0,"text":"","id":7}"#;
        let d: Drawing = serde_json::from_str(old).unwrap();
        assert_eq!(serde_json::to_string(&d).unwrap(), old);
        assert_eq!(d.look.shown_levels().len(), 7);
        let i = IndCfg::new(1, IndKind::Builtin("rsi".into()), vec![14.0]);
        assert!(!serde_json::to_string(&i).unwrap().contains("look"));

        let mut ps = Presets::new();
        let base = Drawing::new(&ps, [9; 4], Tf::H1, Tool::Trend, vec![], String::new());
        assert_eq!((base.color, base.width, base.hide_tf.len()), ([9; 4], DRAW_W, 0));
        ps.insert(Tool::Trend, Preset { color: Some([1; 4]), width: 3.0, look: Look { dash: Dash::Dot, ..Default::default() }, hide_tf: vec![Tf::M1, Tf::H1] });
        let d = Drawing::new(&ps, [9; 4], Tf::H1, Tool::Trend, vec![], String::new());
        // いま見ている足では隠れない
        assert_eq!((d.color, d.width, d.look.dash, d.hide_tf), ([1; 4], 3.0, Dash::Dot, vec![Tf::M1]));
        // 道具ごとの設定は、JSON を通しても戻る
        let back: Presets = serde_json::from_value(serde_json::to_value(&ps).unwrap()).unwrap();
        assert_eq!(back, ps);
    }

    #[test]
    fn indicators_hide_per_timeframe() {
        let mut i = IndCfg::new(1, IndKind::Builtin("rsi".into()), vec![14.0]);
        i.hide_tf = vec![Tf::M1];
        assert!(!i.shown(Tf::M1) && i.shown(Tf::H1));
        i.visible = false;
        assert!(!i.shown(Tf::H1));
    }

    #[test]
    fn index_time_roundtrip_and_format() {
        let bars: Vec<Bar> = (0..5).map(|i| Bar { t: i * 60_000, o: 1.0, h: 1.0, l: 1.0, c: 1.0, v: 0.0, buy: None }).collect();
        for idx in [-2.5, 0.0, 1.25, 4.0, 9.5] {
            let t = idx_to_time(&bars, idx, 60_000);
            assert!((time_to_idx(&bars, t, 60_000) - idx).abs() < 1e-6);
        }
        assert_eq!(fmt_price(51234.56), "51,234.56");
        assert_eq!(fmt_price(161.109), "161.109");
        assert_eq!(fmt_price(161.1), "161.10");
        // EURUSD の5桁目・少ない桁の銘柄・float の端数・ごく小さい値段
        assert_eq!(fmt_price(1.08814), "1.08814");
        assert_eq!(fmt_price(1.0880000591278076), "1.088");
        assert_eq!(fmt_price(213.32000732421875), "213.32");
        assert_eq!(fmt_price(0.00001234), "0.00001234");
        assert_eq!(fmt_price(0.000000004567), "0.000000004567");
        assert_eq!(fmt_compact(0.00001234), "0.00001234");
        assert_eq!(fmt_compact(-0.0), "0.0000");
        assert_eq!(fmt_price(-1234.5), "-1,234.50");
        assert_eq!(fmt_compact(1_530_000.0), "1.53M");
    }
}
