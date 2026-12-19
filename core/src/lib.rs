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
    /// 出来高のうち、買い手から仕掛けた分(成行の買い)。データ元が出さなければ None
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub buy: Option<f64>,
}

impl Bar {
    /// 売り買いの差(買い手から仕掛けた分 − 売り手から仕掛けた分)
    pub fn delta(&self) -> Option<f64> {
        self.buy.map(|b| 2.0 * b - self.v)
    }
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
/// 見出しがあれば、その名前(date / time / open / high / low / close / volume)で列を決める。
/// 無ければ、1列目が日時(UNIX秒/ミリ秒、または YYYY-MM-DD[ HH:MM[:SS]])、続いて O,H,L,C[,V]。
/// 日付と時刻が別の列に分かれていてもよい(MT4 / MT5 の書き出し)。時差の書かれていない日時は UTC とみなす。
pub fn parse_csv(text: &str) -> Vec<Bar> {
    /// 日時・時刻・始値・高値・安値・終値・出来高の列
    struct Cols {
        t: usize,
        clock: Option<usize>,
        ohlc: [usize; 4],
        v: Option<usize>,
    }
    fn from_header(cols: &[&str]) -> Option<Cols> {
        let names: Vec<String> = cols.iter().map(|c| c.trim_matches(|c: char| !c.is_alphanumeric()).to_lowercase()).collect();
        let find = |keys: &[&str]| keys.iter().find_map(|k| names.iter().position(|n| n == k));
        let ohlc = [find(&["open", "始値", "o"])?, find(&["high", "高値", "h"])?, find(&["low", "安値", "l"])?, find(&["close", "終値", "c"])?];
        let date = find(&["date", "datetime", "timestamp", "日付", "日時"]);
        let time = find(&["time", "時刻", "時間"]);
        let (t, clock) = match (date, time) {
            (Some(d), tm) => (d, tm),
            (None, Some(tm)) => (tm, None),
            (None, None) => (0, None),
        };
        // MT5 の書き出しは、出来高(vol)が 0 で、ティック数(tickvol)だけ入っていることがある
        Some(Cols { t, clock, ohlc, v: find(&["volume", "出来高", "tickvol", "vol", "v"]) })
    }
    let mut out = Vec::new();
    let mut head: Option<Cols> = None;
    for line in text.trim_start_matches('\u{feff}').lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let sep = if line.contains('\t') { '\t' } else if line.contains(';') && !line.contains(',') { ';' } else { ',' };
        let cols: Vec<&str> = line.split(sep).map(|s| s.trim().trim_matches('"')).collect();
        if cols.len() < 5 {
            continue;
        }
        if out.is_empty() {
            if let Some(h) = from_header(&cols) {
                head = Some(h);
                continue;
            }
        }
        let plain;
        let c = match &head {
            Some(h) => h,
            None => {
                let k = (cols[1].contains(':') && timefmt::parse_time(cols[0]).is_some()) as usize;
                plain = Cols { t: 0, clock: (k == 1).then_some(1), ohlc: [1 + k, 2 + k, 3 + k, 4 + k], v: Some(5 + k) };
                &plain
            }
        };
        let num = |i: usize| cols.get(i).and_then(|s| s.replace(',', "").parse::<f64>().ok()).filter(|x| x.is_finite());
        let day = cols.get(c.t).copied().unwrap_or("");
        let t = match c.clock.and_then(|k| cols.get(k)) {
            Some(clock) => timefmt::parse_time(&format!("{day} {clock}")),
            None => timefmt::parse_time(day),
        };
        let (Some(t), Some(o), Some(h), Some(l), Some(cl)) = (t, num(c.ohlc[0]), num(c.ohlc[1]), num(c.ohlc[2]), num(c.ohlc[3])) else { continue };
        out.push(Bar { t, o, h, l, c: cl, v: c.v.and_then(num).unwrap_or(0.0), buy: None });
    }
    out.sort_by_key(|b| b.t);
    out.dedup_by_key(|b| b.t);
    out
}

/// 細かい足を、より長い足にまとめる。start は、その時刻が入る長い足の始まりの時刻を返す
/// (週足は月曜、月足は1日から、のように長さがそろわない足にも使える)。
pub fn aggregate_by(bars: &[Bar], start: impl Fn(i64) -> i64) -> Vec<Bar> {
    let mut out: Vec<Bar> = Vec::new();
    for b in bars {
        let bucket = start(b.t);
        match out.last_mut() {
            Some(last) if last.t == bucket => {
                last.h = last.h.max(b.h);
                last.l = last.l.min(b.l);
                last.c = b.c;
                last.v += b.v;
                last.buy = last.buy.zip(b.buy).map(|(x, y)| x + y);
            }
            _ => out.push(Bar { t: bucket, ..*b }),
        }
    }
    out
}

/// 細かい足を、決まった長さの足にまとめる(例: 1時間足 → 4時間足)。
pub fn aggregate(bars: &[Bar], period_ms: i64) -> Vec<Bar> {
    aggregate_by(bars, |t| t.div_euclid(period_ms) * period_ms)
}

/// 平均足に変換する。
pub fn heikin_ashi(bars: &[Bar]) -> Vec<Bar> {
    let mut out: Vec<Bar> = Vec::with_capacity(bars.len());
    for (i, b) in bars.iter().enumerate() {
        let c = (b.o + b.h + b.l + b.c) / 4.0;
        let o = if i == 0 { (b.o + b.c) / 2.0 } else { (out[i - 1].o + out[i - 1].c) / 2.0 };
        out.push(Bar { t: b.t, o, c, h: b.h.max(o).max(c), l: b.l.min(o).min(c), ..*b });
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

    #[test]
    fn csv_headers_and_offsets() {
        // 調整後終値の列があっても、出来高を取り違えない
        let y = parse_csv("Date,Open,High,Low,Close,Adj Close,Volume\n2024-01-01,1,2,0.5,1.5,1.4,1000\n");
        assert_eq!((y[0].c, y[0].v), (1.5, 1000.0));
        // 列の順が違う・日付と時刻が別
        let m = parse_csv("<DATE>\t<TIME>\t<OPEN>\t<HIGH>\t<LOW>\t<CLOSE>\t<TICKVOL>\t<VOL>\t<SPREAD>\n2024.01.01\t01:00:00\t1\t2\t0.5\t1.5\t77\t0\t3\n");
        assert_eq!((m[0].t, m[0].o, m[0].c, m[0].v), (1_704_067_200_000 + 3_600_000, 1.0, 1.5, 77.0));
        let mt4 = parse_csv("2024.01.01,01:00,1,2,0.5,1.5,9\n");
        assert_eq!((mt4[0].t, mt4[0].v), (1_704_067_200_000 + 3_600_000, 9.0));
        // 時差つきの日時は UTC に直す
        let z = parse_csv("time,open,high,low,close\n2024-01-01T09:00:00+09:00,1,2,0.5,1.5\n2024-01-01T01:00:00Z,1,2,0.5,1.5\n");
        assert_eq!((z[0].t, z[1].t), (1_704_067_200_000, 1_704_067_200_000 + 3_600_000));
    }
}
