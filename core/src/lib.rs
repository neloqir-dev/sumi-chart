//! sumi-core: 画面を持たない計算部分(足データ、指標、スクリプト言語)。
//! ネイティブでも WASM でも同じコードが動く。

pub mod indicators;
pub mod script;
pub mod ta;
pub mod timefmt;

use serde::{Deserialize, Serialize};

/// 1本の足。t は足の開始時刻(UTC, ミリ秒)。
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Bar {
    pub t: i64,
    pub o: f64,
    pub h: f64,
    pub l: f64,
    pub c: f64,
    pub v: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum PlotKind {
    Line,
    Histogram,
    Dots,
    /// 足の上に置く印(plotshape)
    MarkAbove,
    /// 足の下に置く印
    MarkBelow,
}

pub type Rgba = [u8; 4];

/// 指標が出す1本の系列。values は足と同じ長さで、NaN は「値なし」。
#[derive(Clone, Debug)]
pub struct Plot {
    pub name: String,
    pub values: Vec<f64>,
    pub kind: PlotKind,
    pub color: Rgba,
    /// 足ごとに色を変える場合(ヒストグラムの陽陰など)
    pub colors: Option<Vec<Rgba>>,
    pub width: f32,
    /// 右(+)や左(-)へずらして描く本数(一目均衡表の先行スパンなど)
    pub offset: i32,
}

impl Plot {
    pub fn line(name: &str, values: Vec<f64>, color: Rgba) -> Self {
        Plot { name: name.into(), values, kind: PlotKind::Line, color, colors: None, width: 1.5, offset: 0 }
    }
    pub fn hist(name: &str, values: Vec<f64>, color: Rgba) -> Self {
        Plot { kind: PlotKind::Histogram, ..Plot::line(name, values, color) }
    }
    pub fn dots(name: &str, values: Vec<f64>, color: Rgba) -> Self {
        Plot { kind: PlotKind::Dots, ..Plot::line(name, values, color) }
    }
    pub fn with_offset(mut self, o: i32) -> Self {
        self.offset = o;
        self
    }
    pub fn with_colors(mut self, c: Vec<Rgba>) -> Self {
        self.colors = Some(c);
        self
    }
}

#[derive(Clone, Debug, Default)]
pub struct IndicatorOutput {
    pub plots: Vec<Plot>,
    /// 水平線 (値, 色)
    pub hlines: Vec<(f64, Rgba)>,
    /// 2本の系列の間を塗る (plot番号, plot番号, 色)
    pub fills: Vec<(usize, usize, Rgba)>,
    /// 背景色(足ごと)。スクリプトの bgcolor 用
    pub bg: Option<Vec<Rgba>>,
}

/// CSV を足データとして読む。
/// 1列目が日時(UNIX秒/ミリ秒、または YYYY-MM-DD[ HH:MM[:SS]])、続いて O,H,L,C[,V]。
pub fn parse_csv(text: &str) -> Vec<Bar> {
    let mut out = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let sep = if line.contains('\t') { '\t' } else if line.contains(';') && !line.contains(',') { ';' } else { ',' };
        let cols: Vec<&str> = line.split(sep).map(|s| s.trim().trim_matches('"')).collect();
        if cols.len() < 5 {
            continue;
        }
        let Some(t) = timefmt::parse_time(cols[0]) else { continue };
        let num = |s: &str| s.replace(',', "").parse::<f64>().ok();
        let (Some(o), Some(h), Some(l), Some(c)) = (num(cols[1]), num(cols[2]), num(cols[3]), num(cols[4])) else {
            continue;
        };
        let v = cols.get(5).and_then(|s| num(s)).unwrap_or(0.0);
        out.push(Bar { t, o, h, l, c, v });
    }
    out.sort_by_key(|b| b.t);
    out.dedup_by_key(|b| b.t);
    out
}

/// 細かい足を、より長い足にまとめる(例: 1時間足 → 4時間足)。
pub fn aggregate(bars: &[Bar], period_ms: i64) -> Vec<Bar> {
    let mut out: Vec<Bar> = Vec::new();
    for b in bars {
        let bucket = b.t.div_euclid(period_ms) * period_ms;
        match out.last_mut() {
            Some(last) if last.t == bucket => {
                last.h = last.h.max(b.h);
                last.l = last.l.min(b.l);
                last.c = b.c;
                last.v += b.v;
            }
            _ => out.push(Bar { t: bucket, ..*b }),
        }
    }
    out
}

/// 平均足に変換する。
pub fn heikin_ashi(bars: &[Bar]) -> Vec<Bar> {
    let mut out: Vec<Bar> = Vec::with_capacity(bars.len());
    for (i, b) in bars.iter().enumerate() {
        let c = (b.o + b.h + b.l + b.c) / 4.0;
        let o = if i == 0 { (b.o + b.c) / 2.0 } else { (out[i - 1].o + out[i - 1].c) / 2.0 };
        out.push(Bar { t: b.t, o, c, h: b.h.max(o).max(c), l: b.l.min(o).min(c), v: b.v });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn csv_and_aggregate() {
        let bars = parse_csv("time,open,high,low,close,volume\n2024-01-01 00:00,1,2,0.5,1.5,10\n2024-01-01 01:00,1.5,3,1,2,5\n");
        assert_eq!(bars.len(), 2);
        assert_eq!(bars[0].t, 1_704_067_200_000);
        let agg = aggregate(&bars, 4 * 3_600_000);
        assert_eq!(agg.len(), 1);
        assert_eq!((agg[0].o, agg[0].h, agg[0].l, agg[0].c, agg[0].v), (1.0, 3.0, 0.5, 2.0, 15.0));
    }
}
