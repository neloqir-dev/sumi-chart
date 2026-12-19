//! 組み込み指標の一覧と計算。

use crate::ta::{self, NAN};
use crate::{Bar, IndicatorOutput, Plot, Rgba};

pub const SHU: Rgba = [226, 88, 62, 255]; // 朱
pub const AI: Rgba = [63, 127, 191, 255]; // 藍
pub const YAMABUKI: Rgba = [224, 165, 38, 255]; // 山吹
pub const WAKATAKE: Rgba = [79, 168, 139, 255]; // 若竹
pub const FUJI: Rgba = [155, 127, 201, 255]; // 藤
pub const MOMO: Rgba = [217, 119, 155, 255]; // 桃
pub const ASAGI: Rgba = [63, 166, 184, 255]; // 浅葱
pub const NEZU: Rgba = [140, 140, 140, 255]; // 鼠
pub const PALETTE: [Rgba; 8] = [YAMABUKI, AI, FUJI, WAKATAKE, MOMO, ASAGI, SHU, NEZU];

fn alpha(c: Rgba, a: u8) -> Rgba {
    [c[0], c[1], c[2], a]
}

#[derive(Clone, Copy, Debug)]
pub struct ParamDef {
    pub name: &'static str,
    pub default: f64,
    pub min: f64,
    pub max: f64,
    pub step: f64,
}

const fn p(name: &'static str, default: f64, min: f64, max: f64, step: f64) -> ParamDef {
    ParamDef { name, default, min, max, step }
}
const fn len(default: f64) -> ParamDef {
    p("期間", default, 1.0, 2000.0, 1.0)
}
/// 計算に使う値: 0=終値 1=始値 2=高値 3=安値 4=HL2 5=HLC3 6=OHLC4
pub const SRC: ParamDef = p("ソース", 0.0, 0.0, 6.0, 1.0);
pub const SRC_NAMES: [&str; 7] = ["終値", "始値", "高値", "安値", "HL2", "HLC3", "OHLC4"];

#[derive(Clone, Copy, Debug)]
pub struct IndicatorDef {
    pub id: &'static str,
    pub name: &'static str,
    pub jp: &'static str,
    /// true なら価格の上に重ねる。false なら下に別枠を作る
    pub overlay: bool,
    pub params: &'static [ParamDef],
}

const fn d(id: &'static str, name: &'static str, jp: &'static str, overlay: bool, params: &'static [ParamDef]) -> IndicatorDef {
    IndicatorDef { id, name, jp, overlay, params }
}

pub static ALL: &[IndicatorDef] = &[
    d("sma", "SMA", "単純移動平均", true, &[len(20.0), SRC]),
    d("ema", "EMA", "指数移動平均", true, &[len(20.0), SRC]),
    d("wma", "WMA", "加重移動平均", true, &[len(20.0), SRC]),
    d("rma", "RMA (SMMA)", "平滑移動平均", true, &[len(14.0), SRC]),
    d("vwma", "VWMA", "出来高加重移動平均", true, &[len(20.0), SRC]),
    d("hma", "HMA", "ハル移動平均", true, &[len(21.0), SRC]),
    d("dema", "DEMA", "二重指数移動平均", true, &[len(20.0), SRC]),
    d("tema", "TEMA", "三重指数移動平均", true, &[len(20.0), SRC]),
    d("linreg", "LSMA", "線形回帰線", true, &[len(25.0), SRC]),
    d("ribbon", "MA Ribbon", "移動平均リボン(EMA×6)", true, &[p("最短", 10.0, 1.0, 500.0, 1.0), p("間隔", 10.0, 1.0, 200.0, 1.0)]),
    d("bb", "Bollinger Bands", "ボリンジャーバンド", true, &[len(20.0), p("σ", 2.0, 0.1, 10.0, 0.1), SRC]),
    d("keltner", "Keltner Channels", "ケルトナーチャネル", true, &[len(20.0), p("倍率", 2.0, 0.1, 10.0, 0.1), p("ATR期間", 10.0, 1.0, 500.0, 1.0)]),
    d("donchian", "Donchian Channels", "ドンチャンチャネル", true, &[len(20.0)]),
    d("envelope", "Envelope", "エンベロープ", true, &[len(20.0), p("乖離%", 2.5, 0.01, 50.0, 0.1)]),
    d("ichimoku", "Ichimoku Cloud", "一目均衡表", true, &[p("転換線", 9.0, 1.0, 500.0, 1.0), p("基準線", 26.0, 1.0, 500.0, 1.0), p("先行スパンB", 52.0, 1.0, 500.0, 1.0)]),
    d("psar", "Parabolic SAR", "パラボリックSAR", true, &[p("開始", 0.02, 0.001, 1.0, 0.01), p("加速", 0.02, 0.001, 1.0, 0.01), p("最大", 0.2, 0.01, 1.0, 0.01)]),
    d("supertrend", "Supertrend", "スーパートレンド", true, &[p("ATR期間", 10.0, 1.0, 500.0, 1.0), p("倍率", 3.0, 0.1, 20.0, 0.1)]),
    d("vwap", "VWAP", "出来高加重平均価格(日次)", true, &[p("区切り(UTCの時)", 0.0, 0.0, 23.0, 1.0)]),
    d("pivot", "Pivot High/Low", "高値・安値の節目", true, &[p("左右の本数", 5.0, 1.0, 100.0, 1.0)]),
    d("volume", "Volume", "出来高", false, &[p("MA期間", 20.0, 1.0, 500.0, 1.0)]),
    d("delta", "Volume Delta", "売り買いの差(Binance だけ)", false, &[p("MA期間", 20.0, 1.0, 500.0, 1.0)]),
    d("cvd", "CVD", "売り買いの差の積み上げ(Binance だけ)", false, &[]),
    d("rsi", "RSI", "相対力指数", false, &[len(14.0), SRC]),
    d("macd", "MACD", "MACD", false, &[p("短期", 12.0, 1.0, 500.0, 1.0), p("長期", 26.0, 1.0, 500.0, 1.0), p("シグナル", 9.0, 1.0, 500.0, 1.0)]),
    d("stoch", "Stochastic", "ストキャスティクス", false, &[p("%K", 14.0, 1.0, 500.0, 1.0), p("平滑", 3.0, 1.0, 100.0, 1.0), p("%D", 3.0, 1.0, 100.0, 1.0)]),
    d("stochrsi", "Stochastic RSI", "ストキャスティクスRSI", false, &[p("RSI期間", 14.0, 1.0, 500.0, 1.0), p("ストキャス期間", 14.0, 1.0, 500.0, 1.0), p("%K", 3.0, 1.0, 100.0, 1.0), p("%D", 3.0, 1.0, 100.0, 1.0)]),
    d("cci", "CCI", "商品チャネル指数", false, &[len(20.0)]),
    d("atr", "ATR", "平均真の値幅", false, &[len(14.0)]),
    d("adx", "ADX / DMI", "方向性指数", false, &[len(14.0)]),
    d("obv", "OBV", "オンバランスボリューム", false, &[]),
    d("mfi", "MFI", "マネーフロー指数", false, &[len(14.0)]),
    d("willr", "Williams %R", "ウィリアムズ%R", false, &[len(14.0)]),
    d("roc", "ROC", "変化率", false, &[len(9.0), SRC]),
    d("mom", "Momentum", "モメンタム", false, &[len(10.0), SRC]),
    d("ao", "Awesome Oscillator", "オーサムオシレーター", false, &[]),
    d("cmf", "Chaikin Money Flow", "チャイキンマネーフロー", false, &[len(20.0)]),
    d("trix", "TRIX", "TRIX", false, &[len(18.0)]),
    d("aroon", "Aroon", "アルーン", false, &[len(14.0)]),
    d("cmo", "Chande Momentum", "シャンデモメンタム", false, &[len(9.0), SRC]),
    d("tsi", "TSI", "トゥルーストレングス指数", false, &[p("長期", 25.0, 1.0, 500.0, 1.0), p("短期", 13.0, 1.0, 500.0, 1.0), p("シグナル", 13.0, 1.0, 500.0, 1.0)]),
    d("uo", "Ultimate Oscillator", "アルティメットオシレーター", false, &[p("短", 7.0, 1.0, 500.0, 1.0), p("中", 14.0, 1.0, 500.0, 1.0), p("長", 28.0, 1.0, 500.0, 1.0)]),
    d("bbw", "BB Width", "ボリンジャーバンド幅", false, &[len(20.0), p("σ", 2.0, 0.1, 10.0, 0.1)]),
    d("bbp", "BB %B", "ボリンジャー%B", false, &[len(20.0), p("σ", 2.0, 0.1, 10.0, 0.1)]),
    d("stdev", "Std Deviation", "標準偏差", false, &[len(20.0), SRC]),
    d("hv", "Historical Volatility", "ヒストリカルボラティリティ", false, &[len(20.0)]),
    d("dpo", "DPO", "トレンド除去オシレーター", false, &[len(21.0)]),
    d("chop", "Choppiness Index", "チョピネス指数", false, &[len(14.0)]),
];

pub fn find(id: &str) -> Option<&'static IndicatorDef> {
    ALL.iter().find(|d| d.id == id)
}

pub fn defaults(def: &IndicatorDef) -> Vec<f64> {
    def.params.iter().map(|p| p.default).collect()
}

pub struct Series {
    pub o: Vec<f64>,
    pub h: Vec<f64>,
    pub l: Vec<f64>,
    pub c: Vec<f64>,
    pub v: Vec<f64>,
}

impl Series {
    pub fn new(bars: &[Bar]) -> Self {
        Series {
            o: bars.iter().map(|b| b.o).collect(),
            h: bars.iter().map(|b| b.h).collect(),
            l: bars.iter().map(|b| b.l).collect(),
            c: bars.iter().map(|b| b.c).collect(),
            v: bars.iter().map(|b| b.v).collect(),
        }
    }
    pub fn hl2(&self) -> Vec<f64> {
        self.h.iter().zip(&self.l).map(|(a, b)| (a + b) / 2.0).collect()
    }
    pub fn hlc3(&self) -> Vec<f64> {
        (0..self.c.len()).map(|i| (self.h[i] + self.l[i] + self.c[i]) / 3.0).collect()
    }
    pub fn ohlc4(&self) -> Vec<f64> {
        (0..self.c.len()).map(|i| (self.o[i] + self.h[i] + self.l[i] + self.c[i]) / 4.0).collect()
    }
    pub fn src(&self, k: f64) -> Vec<f64> {
        match k as i32 {
            1 => self.o.clone(),
            2 => self.h.clone(),
            3 => self.l.clone(),
            4 => self.hl2(),
            5 => self.hlc3(),
            6 => self.ohlc4(),
            _ => self.c.clone(),
        }
    }
}

fn zip2(a: &[f64], b: &[f64], f: impl Fn(f64, f64) -> f64) -> Vec<f64> {
    a.iter().zip(b).map(|(x, y)| f(*x, *y)).collect()
}

/// 指標を計算する。params は ALL の定義順。足りない分は既定値で補う。
/// up / down は上げ・下げを表す色(ローソク足と同じ色を渡す)。
pub fn compute(id: &str, params: &[f64], bars: &[Bar], up: Rgba, down: Rgba) -> IndicatorOutput {
    let Some(def) = find(id) else { return IndicatorOutput::default() };
    let g = |i: usize| params.get(i).copied().filter(|x| x.is_finite()).unwrap_or_else(|| def.params.get(i).map(|p| p.default).unwrap_or(0.0));
    let u = |i: usize| g(i).max(1.0) as usize;
    let s = Series::new(bars);
    let n = bars.len();
    let mut out = IndicatorOutput::default();
    let one = |name: &str, v: Vec<f64>, c: Rgba| IndicatorOutput { plots: vec![Plot::line(name, v, c)], ..Default::default() };

    match id {
        "sma" => return one("SMA", ta::sma(&s.src(g(1)), u(0)), YAMABUKI),
        "ema" => return one("EMA", ta::ema(&s.src(g(1)), u(0)), AI),
        "wma" => return one("WMA", ta::wma(&s.src(g(1)), u(0)), FUJI),
        "rma" => return one("RMA", ta::rma(&s.src(g(1)), u(0)), WAKATAKE),
        "vwma" => return one("VWMA", ta::vwma(&s.src(g(1)), &s.v, u(0)), MOMO),
        "hma" => return one("HMA", ta::hma(&s.src(g(1)), u(0)), ASAGI),
        "dema" => return one("DEMA", ta::dema(&s.src(g(1)), u(0)), YAMABUKI),
        "tema" => return one("TEMA", ta::tema(&s.src(g(1)), u(0)), FUJI),
        "linreg" => return one("LSMA", ta::linreg(&s.src(g(1)), u(0)), ASAGI),
        "ribbon" => {
            for k in 0..6 {
                let l = u(0) + k * u(1);
                out.plots.push(Plot::line(&format!("EMA{l}"), ta::ema(&s.c, l), PALETTE[k]));
            }
        }
        "bb" => {
            let src = s.src(g(2));
            let (m, sd) = (ta::sma(&src, u(0)), ta::stdev(&src, u(0)));
            let k = g(1);
            out.plots.push(Plot::line("中心", m.clone(), YAMABUKI));
            out.plots.push(Plot::line("上", zip2(&m, &sd, |a, b| a + k * b), AI));
            out.plots.push(Plot::line("下", zip2(&m, &sd, |a, b| a - k * b), AI));
            out.fills.push((1, 2, alpha(AI, 22)));
        }
        "keltner" => {
            let m = ta::ema(&s.c, u(0));
            let a = ta::atr(&s.h, &s.l, &s.c, u(2));
            let k = g(1);
            out.plots.push(Plot::line("中心", m.clone(), YAMABUKI));
            out.plots.push(Plot::line("上", zip2(&m, &a, |x, y| x + k * y), ASAGI));
            out.plots.push(Plot::line("下", zip2(&m, &a, |x, y| x - k * y), ASAGI));
            out.fills.push((1, 2, alpha(ASAGI, 20)));
        }
        "donchian" => {
            let (hi, lo) = (ta::highest(&s.h, u(0)), ta::lowest(&s.l, u(0)));
            out.plots.push(Plot::line("中心", zip2(&hi, &lo, |a, b| (a + b) / 2.0), YAMABUKI));
            out.plots.push(Plot::line("上", hi, WAKATAKE));
            out.plots.push(Plot::line("下", lo, WAKATAKE));
            out.fills.push((1, 2, alpha(WAKATAKE, 20)));
        }
        "envelope" => {
            let m = ta::sma(&s.c, u(0));
            let k = g(1) / 100.0;
            out.plots.push(Plot::line("中心", m.clone(), YAMABUKI));
            out.plots.push(Plot::line("上", m.iter().map(|x| x * (1.0 + k)).collect(), FUJI));
            out.plots.push(Plot::line("下", m.iter().map(|x| x * (1.0 - k)).collect(), FUJI));
        }
        "ichimoku" => {
            let mid = |len: usize| zip2(&ta::highest(&s.h, len), &ta::lowest(&s.l, len), |a, b| (a + b) / 2.0);
            let (tenkan, kijun) = (mid(u(0)), mid(u(1)));
            // いまの足も1本目と数えるので、ずらすのは期間より1本少ない(26 なら 25 本)
            let disp = (u(1) as i32 - 1).max(0);
            let span_a = zip2(&tenkan, &kijun, |a, b| (a + b) / 2.0);
            out.plots.push(Plot::line("転換線", tenkan, AI));
            out.plots.push(Plot::line("基準線", kijun, SHU));
            out.plots.push(Plot::line("遅行スパン", s.c.clone(), WAKATAKE).with_offset(-disp));
            out.plots.push(Plot::line("先行スパンA", span_a, alpha(WAKATAKE, 170)).with_offset(disp));
            out.plots.push(Plot::line("先行スパンB", mid(u(2)), alpha(MOMO, 170)).with_offset(disp));
            out.fills.push((3, 4, alpha(FUJI, 30)));
        }
        "psar" => {
            out.plots.push(Plot::dots("SAR", ta::psar(&s.h, &s.l, g(0), g(1), g(2)), FUJI));
        }
        "supertrend" => {
            let (line, dir) = ta::supertrend(&s.h, &s.l, &s.c, u(0), g(1));
            let colors = dir.iter().map(|rising| if *rising { up } else { down }).collect();
            let mut pl = Plot::line("Supertrend", line, up).with_colors(colors);
            pl.width = 2.0;
            out.plots.push(pl);
        }
        "vwap" => {
            let mut v = vec![NAN; n];
            let (mut pv, mut vol, mut day) = (0.0, 0.0, i64::MIN);
            for i in 0..n {
                let dnow = (bars[i].t - g(0) as i64 * 3_600_000).div_euclid(86_400_000);
                if dnow != day {
                    day = dnow;
                    pv = 0.0;
                    vol = 0.0;
                }
                pv += (s.h[i] + s.l[i] + s.c[i]) / 3.0 * s.v[i];
                vol += s.v[i];
                if vol > 0.0 {
                    v[i] = pv / vol;
                }
            }
            return one("VWAP", v, AI);
        }
        "pivot" => {
            let w = u(0);
            let (mut hi, mut lo) = (vec![NAN; n], vec![NAN; n]);
            for i in w..n.saturating_sub(w) {
                if (i - w..=i + w).all(|k| s.h[k] <= s.h[i]) {
                    hi[i] = s.h[i];
                }
                if (i - w..=i + w).all(|k| s.l[k] >= s.l[i]) {
                    lo[i] = s.l[i];
                }
            }
            out.plots.push(Plot { kind: crate::PlotKind::MarkAbove, ..Plot::line("高値", hi, SHU) });
            out.plots.push(Plot { kind: crate::PlotKind::MarkBelow, ..Plot::line("安値", lo, AI) });
        }
        "volume" => {
            let colors = bars.iter().map(|b| if b.c >= b.o { alpha(up, 200) } else { alpha(down, 200) }).collect();
            // FX など出来高のない銘柄では、0 の線を引かずに空欄にする
            let has_volume = s.v.iter().any(|v| *v > 0.0);
            let vol = if has_volume { s.v.clone() } else { vec![NAN; n] };
            out.plots.push(Plot::hist("出来高", vol.clone(), NEZU).with_colors(colors));
            out.plots.push(Plot::line("MA", ta::sma(&vol, u(0)), YAMABUKI));
        }
        "delta" => {
            let v: Vec<f64> = bars.iter().map(|b| b.delta().unwrap_or(NAN)).collect();
            let colors = v.iter().map(|x| if *x >= 0.0 { alpha(up, 200) } else { alpha(down, 200) }).collect();
            out.plots.push(Plot::hist("差", v.clone(), NEZU).with_colors(colors));
            out.plots.push(Plot::line("MA", ta::sma(&v, u(0)), YAMABUKI));
            out.hlines.push((0.0, alpha(NEZU, 90)));
        }
        "cvd" => {
            // データの無い足では積み上げを止めず、そこだけ空ける
            let mut acc = 0.0;
            let v = bars.iter().map(|b| b.delta().map(|d| { acc += d; acc }).unwrap_or(NAN)).collect();
            return one("CVD", v, ASAGI);
        }
        "rsi" => {
            out = one("RSI", ta::rsi(&s.src(g(1)), u(0)), FUJI);
            out.hlines = vec![(70.0, NEZU), (50.0, alpha(NEZU, 90)), (30.0, NEZU)];
        }
        "macd" => {
            let (m, sig, h) = ta::macd(&s.c, u(0), u(1), u(2));
            let colors = (0..n)
                .map(|i| {
                    let rising = i > 0 && h[i] >= h[i - 1];
                    match (h[i] >= 0.0, rising) {
                        (true, true) => up,
                        (true, false) => alpha(up, 120),
                        (false, false) => down,
                        (false, true) => alpha(down, 120),
                    }
                })
                .collect();
            out.plots.push(Plot::hist("ヒストグラム", h, NEZU).with_colors(colors));
            out.plots.push(Plot::line("MACD", m, AI));
            out.plots.push(Plot::line("シグナル", sig, YAMABUKI));
            out.hlines.push((0.0, alpha(NEZU, 90)));
        }
        "stoch" => {
            let k = ta::sma(&ta::stoch(&s.c, &s.h, &s.l, u(0)), u(1));
            let dd = ta::sma(&k, u(2));
            out.plots.push(Plot::line("%K", k, AI));
            out.plots.push(Plot::line("%D", dd, YAMABUKI));
            out.hlines = vec![(80.0, NEZU), (20.0, NEZU)];
        }
        "stochrsi" => {
            let r = ta::rsi(&s.c, u(0));
            let k = ta::sma(&ta::stoch(&r, &r, &r, u(1)), u(2));
            let dd = ta::sma(&k, u(3));
            out.plots.push(Plot::line("%K", k, AI));
            out.plots.push(Plot::line("%D", dd, YAMABUKI));
            out.hlines = vec![(80.0, NEZU), (20.0, NEZU)];
        }
        "cci" => {
            out = one("CCI", ta::cci(&s.hlc3(), u(0)), ASAGI);
            out.hlines = vec![(100.0, NEZU), (-100.0, NEZU)];
        }
        "atr" => return one("ATR", ta::atr(&s.h, &s.l, &s.c, u(0)), SHU),
        "adx" => {
            let len = u(0);
            let (mut pdm, mut mdm) = (vec![NAN; n], vec![NAN; n]);
            for i in 1..n {
                let (up, dn) = (s.h[i] - s.h[i - 1], s.l[i - 1] - s.l[i]);
                pdm[i] = if up > dn && up > 0.0 { up } else { 0.0 };
                mdm[i] = if dn > up && dn > 0.0 { dn } else { 0.0 };
            }
            let tr = ta::rma(&ta::true_range(&s.h, &s.l, &s.c), len);
            let plus = zip2(&ta::rma(&pdm, len), &tr, |a, b| 100.0 * a / b);
            let minus = zip2(&ta::rma(&mdm, len), &tr, |a, b| 100.0 * a / b);
            let dx = zip2(&plus, &minus, |a, b| if a + b == 0.0 { 0.0 } else { 100.0 * (a - b).abs() / (a + b) });
            out.plots.push(Plot::line("ADX", ta::rma(&dx, len), YAMABUKI));
            out.plots.push(Plot::line("+DI", plus, up));
            out.plots.push(Plot::line("-DI", minus, down));
            out.hlines.push((25.0, alpha(NEZU, 120)));
        }
        "obv" => return one("OBV", ta::obv(&s.c, &s.v), AI),
        "mfi" => {
            out = one("MFI", ta::mfi(&s.hlc3(), &s.v, u(0)), WAKATAKE);
            out.hlines = vec![(80.0, NEZU), (20.0, NEZU)];
        }
        "willr" => {
            let (hh, ll) = (ta::highest(&s.h, u(0)), ta::lowest(&s.l, u(0)));
            let v = (0..n).map(|i| if hh[i] == ll[i] { -50.0 } else { -100.0 * (hh[i] - s.c[i]) / (hh[i] - ll[i]) }).collect();
            out = one("%R", v, FUJI);
            out.hlines = vec![(-20.0, NEZU), (-80.0, NEZU)];
        }
        "roc" => {
            out = one("ROC", ta::roc(&s.src(g(1)), u(0)), AI);
            out.hlines.push((0.0, alpha(NEZU, 120)));
        }
        "mom" => {
            out = one("Mom", ta::change(&s.src(g(1)), u(0)), AI);
            out.hlines.push((0.0, alpha(NEZU, 120)));
        }
        "ao" => {
            let m = s.hl2();
            let v = zip2(&ta::sma(&m, 5), &ta::sma(&m, 34), |a, b| a - b);
            let colors = (0..n).map(|i| if i > 0 && v[i] < v[i - 1] { down } else { up }).collect();
            out.plots.push(Plot::hist("AO", v, NEZU).with_colors(colors));
        }
        "cmf" => {
            let mfv: Vec<f64> = (0..n)
                .map(|i| {
                    let r = s.h[i] - s.l[i];
                    if r == 0.0 { 0.0 } else { ((s.c[i] - s.l[i]) - (s.h[i] - s.c[i])) / r * s.v[i] }
                })
                .collect();
            out = one("CMF", zip2(&ta::sum(&mfv, u(0)), &ta::sum(&s.v, u(0)), |a, b| a / b), WAKATAKE);
            out.hlines.push((0.0, alpha(NEZU, 120)));
        }
        "trix" => {
            let ln: Vec<f64> = s.c.iter().map(|x| x.ln()).collect();
            let e = ta::ema(&ta::ema(&ta::ema(&ln, u(0)), u(0)), u(0));
            out = one("TRIX", ta::change(&e, 1).iter().map(|x| x * 10_000.0).collect(), SHU);
            out.hlines.push((0.0, alpha(NEZU, 120)));
        }
        "aroon" => {
            let len = u(0);
            let (mut up, mut dn) = (vec![NAN; n], vec![NAN; n]);
            for i in len..n {
                let (mut hi, mut lo) = (i - len, i - len);
                for k in i - len..=i {
                    if s.h[k] >= s.h[hi] {
                        hi = k;
                    }
                    if s.l[k] <= s.l[lo] {
                        lo = k;
                    }
                }
                up[i] = 100.0 * (len - (i - hi)) as f64 / len as f64;
                dn[i] = 100.0 * (len - (i - lo)) as f64 / len as f64;
            }
            out.plots.push(Plot::line("Up", up, YAMABUKI));
            out.plots.push(Plot::line("Down", dn, AI));
        }
        "cmo" => {
            let ch = ta::change(&s.src(g(1)), 1);
            let up: Vec<f64> = ch.iter().map(|x| if x.is_nan() { NAN } else { x.max(0.0) }).collect();
            let dn: Vec<f64> = ch.iter().map(|x| if x.is_nan() { NAN } else { (-x).max(0.0) }).collect();
            let v = zip2(&ta::sum(&up, u(0)), &ta::sum(&dn, u(0)), |a, b| if a + b == 0.0 { 0.0 } else { 100.0 * (a - b) / (a + b) });
            out = one("CMO", v, ASAGI);
            out.hlines.push((0.0, alpha(NEZU, 120)));
        }
        "tsi" => {
            let ch = ta::change(&s.c, 1);
            let abs: Vec<f64> = ch.iter().map(|x| x.abs()).collect();
            let ds = |v: &[f64]| ta::ema(&ta::ema(v, u(0)), u(1));
            let tsi = zip2(&ds(&ch), &ds(&abs), |a, b| 100.0 * a / b);
            out.plots.push(Plot::line("シグナル", ta::ema(&tsi, u(2)), YAMABUKI));
            out.plots.push(Plot::line("TSI", tsi, AI));
            out.hlines.push((0.0, alpha(NEZU, 120)));
        }
        "uo" => {
            let (mut bp, mut tr) = (vec![NAN; n], vec![NAN; n]);
            for i in 1..n {
                let (lo, hi) = (s.l[i].min(s.c[i - 1]), s.h[i].max(s.c[i - 1]));
                bp[i] = s.c[i] - lo;
                tr[i] = hi - lo;
            }
            let avg = |len: usize| zip2(&ta::sum(&bp, len), &ta::sum(&tr, len), |a, b| a / b);
            let (a, b, c) = (avg(u(0)), avg(u(1)), avg(u(2)));
            out = one("UO", (0..n).map(|i| 100.0 * (4.0 * a[i] + 2.0 * b[i] + c[i]) / 7.0).collect(), SHU);
            out.hlines = vec![(70.0, NEZU), (30.0, NEZU)];
        }
        "bbw" | "bbp" => {
            let (m, sd) = (ta::sma(&s.c, u(0)), ta::stdev(&s.c, u(0)));
            let k = g(1);
            if id == "bbw" {
                return one("BBW", zip2(&m, &sd, |a, b| 2.0 * k * b / a), ASAGI);
            }
            let v = (0..n).map(|i| (s.c[i] - (m[i] - k * sd[i])) / (2.0 * k * sd[i])).collect();
            out = one("%B", v, ASAGI);
            out.hlines = vec![(1.0, NEZU), (0.0, NEZU)];
        }
        "stdev" => return one("StdDev", ta::stdev(&s.src(g(1)), u(0)), AI),
        "hv" => {
            let r: Vec<f64> = (0..n).map(|i| if i == 0 { NAN } else { (s.c[i] / s.c[i - 1]).ln() }).collect();
            let per_year = if n > 1 { (365.25 * 86_400_000.0) / ((bars[n - 1].t - bars[0].t) as f64 / (n - 1) as f64).max(1.0) } else { 365.0 };
            return one("HV", ta::stdev(&r, u(0)).iter().map(|x| 100.0 * x * per_year.sqrt()).collect(), AI);
        }
        "dpo" => {
            let len = u(0);
            let m = ta::sma(&s.c, len);
            let sh = len / 2 + 1;
            let v = (0..n).map(|i| if i >= sh { s.c[i - sh] - m[i] } else { NAN }).collect();
            out = one("DPO", v, WAKATAKE).tap_offset(-(sh as i32));
            out.hlines.push((0.0, alpha(NEZU, 120)));
        }
        "chop" => {
            let len = u(0);
            let tr = ta::sum(&ta::true_range(&s.h, &s.l, &s.c), len);
            let (hh, ll) = (ta::highest(&s.h, len), ta::lowest(&s.l, len));
            let v = (0..n).map(|i| 100.0 * (tr[i] / (hh[i] - ll[i])).log10() / (len as f64).log10()).collect();
            out = one("CHOP", v, YAMABUKI);
            out.hlines = vec![(61.8, NEZU), (38.2, NEZU)];
        }
        _ => {}
    }
    out
}

impl IndicatorOutput {
    fn tap_offset(mut self, o: i32) -> Self {
        for p in &mut self.plots {
            p.offset = o;
        }
        self
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn ichimoku_shift_counts_the_current_bar() {
        let b: Vec<crate::Bar> = (0..80).map(|i| crate::Bar { t: i, o: 1.0, h: 2.0, l: 0.5, c: 1.0, v: 1.0, buy: None }).collect();
        let o = super::compute("ichimoku", &[9.0, 26.0, 52.0], &b, [0; 4], [0; 4]);
        assert_eq!(o.plots.iter().map(|p| p.offset).collect::<Vec<_>>(), vec![0, 0, -25, 25, 25]);
    }

    use super::*;

    fn sample(n: usize) -> Vec<Bar> {
        (0..n)
            .map(|i| {
                let x = i as f64;
                let c = 100.0 + (x * 0.3).sin() * 10.0 + x * 0.1;
                Bar { t: i as i64 * 3_600_000, o: c - 0.5, h: c + 1.0, l: c - 1.5, c, v: 10.0 + (x * 0.7).cos().abs() * 5.0, buy: Some(5.0 + (x * 0.9).sin() * 4.0) }
            })
            .collect()
    }

    #[test]
    fn every_indicator_runs_and_has_values() {
        let bars = sample(400);
        for def in ALL {
            let out = compute(def.id, &defaults(def), &bars, WAKATAKE, SHU);
            assert!(!out.plots.is_empty(), "{} が系列を返さない", def.id);
            for pl in &out.plots {
                assert_eq!(pl.values.len(), bars.len(), "{} の長さ", def.id);
                assert!(pl.values.iter().any(|v| v.is_finite()), "{} / {} が全部 NaN", def.id, pl.name);
                assert!(!pl.values.iter().any(|v| v.is_infinite()), "{} / {} に無限大", def.id, pl.name);
            }
            for (a, b, _) in &out.fills {
                assert!(*a < out.plots.len() && *b < out.plots.len());
            }
        }
        // 足が少なくても落ちない
        for def in ALL {
            for k in 0..4 {
                compute(def.id, &defaults(def), &bars[..k], WAKATAKE, SHU);
            }
        }
    }

    #[test]
    fn rsi_range() {
        let out = compute("rsi", &[14.0, 0.0], &sample(200), WAKATAKE, SHU);
        assert!(out.plots[0].values.iter().filter(|v| v.is_finite()).all(|v| (0.0..=100.0).contains(v)));
    }
}
