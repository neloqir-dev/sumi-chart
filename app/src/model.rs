//! 保存される設定と、画面間で共有する型。

use crate::data::Tf;
use serde::{Deserialize, Serialize};
use sumi_core::Bar;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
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
    pub const ALL: [Tool; 16] = [Tool::Cursor, Tool::Trend, Tool::Ray, Tool::ExtLine, Tool::Arrow, Tool::HLine, Tool::VLine, Tool::Rect, Tool::Ellipse, Tool::Channel, Tool::Fib, Tool::Position, Tool::Xabcd, Tool::Measure, Tool::Text, Tool::Brush];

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
    /// すべての画面で共通の指標か(描画中だけ使う印。保存先のリストで決まる)
    #[serde(skip)]
    pub global: bool,
}

impl IndCfg {
    pub fn new(uid: u64, kind: IndKind, params: Vec<f64>) -> Self {
        IndCfg { uid, kind, params, visible: true, colors: Vec::new(), width: 0.0, tf: None, global: false }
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
        digits_in(v, 1, 2)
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
    let s = format!("{v:.d$}");
    let (int, frac) = s.split_once('.').unwrap_or((&s, ""));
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
