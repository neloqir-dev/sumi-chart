//! 1枚のチャート(価格枠+指標の別枠+軸)の描画と操作。

use crate::data::{self, Feed, Status};
use crate::model::*;
use crate::theme::{c32, ink, LINE_MIN, TEXT_MIN, Theme};
use crate::t;
use egui::{pos2, vec2, Align2, Color32, FontId, Pos2, Rect, Sense, Shape, Stroke, StrokeKind, Ui};
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use sumi_core::script::{InputDef, Script};
use sumi_core::{indicators, timefmt, Bar, IndicatorOutput, Plot, PlotKind};

pub const AXIS_W: f32 = 68.0;

/// 範囲に収める。画面がとても狭くて下限と上限が逆転しても落ちない(そのときは下限を返す)
fn fit<T: PartialOrd + Copy>(v: T, lo: T, hi: T) -> T {
    if !(lo <= hi) || v < lo {
        lo
    } else if v > hi {
        hi
    } else {
        v
    }
}
const TIME_H: f32 = 22.0;

pub struct Cached {
    key: u64,
    pub name: String,
    pub overlay: bool,
    pub out: IndicatorOutput,
    pub err: Option<String>,
    pub inputs: Vec<InputDef>,
    pub backtest: Option<sumi_core::script::Backtest>,
    /// 線ごとの見た目(太さは out の方に入れてある)
    looks: Vec<PlotLook>,
    /// 上げ・下げなどで、足ごとに色が変わる線か
    pub toned: Vec<bool>,
    /// 指標がもともと出す水平線(設定の窓に並べる)
    pub levels: Vec<(f64, [u8; 4])>,
}

impl Cached {
    pub fn hidden(&self, k: usize) -> bool {
        self.looks.get(k).is_some_and(|l| l.hide)
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Drag {
    None,
    Pan,
    ScaleY,
    ScaleX,
    Handle(usize),
    Move,
    Draw,
}

pub struct Pane {
    pub cfg: PaneCfg,
    /// 最新の足より右に空ける本数(マイナスなら過去へさかのぼっている)
    pub right_off: f64,
    /// 足1本の幅(ピクセル)
    pub bw: f32,
    pub y_manual: Option<(f64, f64)>,
    pub cache: HashMap<u64, Cached>,
    ha: (u64, Vec<Bar>),
    drag: Drag,
    grab: Option<(f64, f64)>,
    ctx_price: f64,
    ctx_time: i64,
    /// 描画を動かし始めたときの、もとの点
    grab_pts: Vec<(i64, f64)>,
    /// 前に描いたときの最後の足(過去を見ているあいだに新しい足が来ても、見ている場所を動かさないため)
    tail: Option<(u64, i64)>,
    /// 指で押して開いた凡例の行(目・歯車・×を出しておく)
    legend_open: Option<u64>,
    /// 次に描くとき、右端からこの長さ(ミリ秒)が収まるように幅を合わせる
    pub want_range: Option<i64>,
}

pub struct Cx<'a> {
    pub th: Theme,
    pub tz_min: i32,
    pub tool: &'a mut Tool,
    pub pending: &'a mut Vec<(i64, f64)>,
    pub drawings: &'a mut HashMap<String, Vec<Drawing>>,
    pub selected: &'a mut Option<(String, usize)>,
    pub alerts: &'a mut Vec<Alert>,
    pub scripts: &'a [ScriptDoc],
    pub compiled: &'a mut HashMap<String, (u64, Result<Script, String>)>,
    /// ほかのチャートで指している時刻(十字線の連動)
    pub cross_in: Option<i64>,
    pub cross_out: &'a mut Option<i64>,
    pub magnet: bool,
    pub now_ms: i64,
    pub active: bool,
    pub multi: bool,
    pub draw_color: [u8; 4],
    /// 道具ごとに決めた見た目
    pub presets: &'a Presets,
    /// この足では隠す設定の描画も、薄く出す
    pub reveal: bool,
    /// すべての画面で共通の指標
    pub global: &'a mut Vec<IndCfg>,
    /// リプレイ中は、この時刻より後に起きたことを隠す(最後に見えている足が閉じた時刻)
    pub replay_end: Option<i64>,
    /// 別ウィンドウの中のチャートか
    pub pop: bool,
    /// リプレイを始められるか(ブラウザ版の、チャート1つだけの窓では始められない)
    pub can_replay: bool,
    /// 比較する銘柄の足を引くための全データ
    pub feeds: &'a HashMap<(String, data::Tf), Feed>,
    /// 描いたあとも同じ道具のままにする
    pub keep_tool: bool,
    /// 描画を動かせないようにする
    pub lock: bool,
    pub hide_draw: bool,
    pub hide_legend: bool,
    /// ポジションの描画に、pips とロット数を添えるための計算のもと
    pub sizer: Option<&'a Sizer>,
}

/// 銘柄ごとの、pips とロット数の計算のもと
#[derive(Clone, Default, PartialEq, Debug)]
pub struct Sizer {
    /// 1 pip の値幅(決まりが無ければ 0)
    pub pip: f64,
    /// 値段が 1 動いたときの、1ロットあたりの損益(口座の通貨)。換算できないあいだは None
    pub per_unit: Option<f64>,
    /// スプレッド・すべり・手数料
    pub cost: sumi_core::lot::Cost,
    pub step: f64,
    /// 許せる損失(口座の通貨)。決めていなければ None
    pub risk: Option<f64>,
    pub unit: String,
}

impl Sizer {
    /// 値幅を pips の文字にする(決まりの無い銘柄では空)
    fn pips(&self, dist: f64) -> String {
        if self.pip > 0.0 { format!("  {:.1} pips", dist.abs() / self.pip) } else { String::new() }
    }

    /// 損切りの位置に合うロット数の文字
    fn lots(&self, entry: f64, stop: f64) -> Option<String> {
        if entry == stop {
            return None;
        }
        let n = sumi_core::lot::lots_for(self.risk?, self.cost.loss(entry, stop, self.per_unit?), self.step)?;
        let min = || format!("{} {}", crate::model::fmt_qty(self.step, self.step), self.unit);
        Some(if n > 0.0 { format!("{} {}", crate::model::fmt_qty(n, self.step), self.unit) } else { format!("{} {}", min(), t("でも損失の枠をこえます", "already exceeds your risk")) })
    }
}

#[derive(Default)]
pub struct PaneOut {
    pub activate: bool,
    pub want_more: bool,
    pub retry: bool,
    pub settings: Option<u64>,
    /// 右クリックした位置からリプレイを始める
    pub replay_from: Option<i64>,
    /// このチャートを別ウィンドウに出す
    pub pop_out: bool,
    /// 選んだ描画の設定の窓を開く
    pub draw_settings: bool,
}

#[derive(Clone, Copy)]
struct XMap {
    right: f32,
    end: f64,
    bw: f32,
}

impl XMap {
    fn x(&self, idx: f64) -> f32 {
        self.right - ((self.end - idx) as f32) * self.bw
    }
    fn idx(&self, x: f32) -> f64 {
        self.end - ((self.right - x) / self.bw) as f64
    }
}

#[derive(Clone, Copy)]
struct YMap {
    top: f32,
    bot: f32,
    lo: f64,
    hi: f64,
    log: bool,
}

impl YMap {
    fn tr(&self, v: f64) -> f64 {
        if self.log { v.max(1e-12).ln() } else { v }
    }
    fn y(&self, v: f64) -> f32 {
        let u = (self.tr(v) - self.lo) / (self.hi - self.lo);
        (self.bot as f64 - u * (self.bot - self.top) as f64).clamp(-1e5, 1e5) as f32
    }
    fn inv(&self, y: f32) -> f64 {
        let u = self.lo + ((self.bot - y) / (self.bot - self.top)) as f64 * (self.hi - self.lo);
        if self.log { u.exp() } else { u }
    }
}

fn hash_of(x: impl Hash) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    x.hash(&mut h);
    h.finish()
}

fn small() -> FontId {
    FontId::proportional(11.5)
}
fn mono() -> FontId {
    FontId::monospace(11.0)
}

/// 右の目盛りの文字。桁の多い値段は、はみ出さない大きさにする
fn axis_font(text: &str) -> FontId {
    FontId::monospace(11.0 * (9.0 / text.chars().count().max(9) as f32).max(0.6))
}

fn dashed(shapes: &mut Vec<Shape>, a: Pos2, b: Pos2, stroke: Stroke) {
    shapes.extend(Shape::dashed_line(&[a, b], stroke, 4.0, 3.0));
}

fn tag(p: &egui::Painter, right_center: Pos2, text: &str, bg: Color32, fg: Color32) {
    let g = p.layout_no_wrap(text.to_string(), axis_font(text), fg);
    let r = Rect::from_min_size(pos2(right_center.x - AXIS_W + 1.0, right_center.y - 8.0), vec2(AXIS_W - 1.0, 16.0));
    p.rect_filled(r, 1.0, bg);
    p.galley(pos2(r.left() + 5.0, r.center().y - g.size().y / 2.0), g, fg);
}

/// 1・2・5 の倍数で、きりのよい目盛り幅を選ぶ
fn nice_step(raw: f64) -> f64 {
    if !(raw > 0.0) || !raw.is_finite() {
        return 1.0;
    }
    let mag = 10f64.powf(raw.log10().floor());
    let n = raw / mag;
    mag * if n <= 1.0 { 1.0 } else if n <= 2.0 { 2.0 } else if n <= 5.0 { 5.0 } else { 10.0 }
}

fn ticks(ym: &YMap) -> Vec<f64> {
    let h = (ym.bot - ym.top).max(1.0);
    let mut out = Vec::new();
    if ym.log {
        let (lo, hi) = (ym.lo.exp(), ym.hi.exp());
        let mut last_y = f32::MAX;
        // 幅が狭いときは 1・2・3・5 の刻みでは1つも入らないので、ふつうの目盛りと同じ、きりのよい幅で刻む
        if hi / lo.max(1e-300) < 8.0 {
            let step = nice_step((hi - lo) / (h as f64 / 46.0).max(1.0) / 2.0);
            let mut v = (lo / step).ceil() * step;
            for _ in 0..400 {
                if v > hi {
                    break;
                }
                let y = ym.y(v);
                if (last_y - y).abs() >= 34.0 {
                    out.push(v);
                    last_y = y;
                }
                v += step;
            }
            return out;
        }
        let mut d = lo.log10().floor() as i32;
        while 10f64.powi(d) <= hi && out.len() < 60 {
            for m in [1.0, 1.5, 2.0, 3.0, 5.0, 7.0] {
                let v = m * 10f64.powi(d);
                if v < lo || v > hi {
                    continue;
                }
                let y = ym.y(v);
                if (last_y - y).abs() >= 34.0 {
                    out.push(v);
                    last_y = y;
                }
            }
            d += 1;
        }
    } else {
        let step = nice_step((ym.hi - ym.lo) / (h as f64 / 46.0).max(1.0));
        let mut v = (ym.lo / step).ceil() * step;
        while v <= ym.hi && out.len() < 60 {
            out.push(v);
            v += step;
        }
    }
    out
}

/// 画面の高さに見合った細かさに丸める(右クリックした場所の値段に、意味のない端数を残さない)
fn round_to(v: f64, span: f64) -> f64 {
    if !(span > 0.0) || !span.is_finite() {
        return v;
    }
    let d = (4.0 - span.log10().ceil()).clamp(0.0, 14.0) as i32;
    let k = 10f64.powi(d);
    (v * k).round() / k
}

/// 値の幅が無い(または値が無い)とき、目盛りが細かくなりすぎないよう幅を持たせる
fn spread_flat(lo: f64, hi: f64) -> (f64, f64) {
    if lo > hi || (lo == 0.0 && hi == 0.0) {
        (0.0, 1.0)
    } else if hi - lo <= lo.abs().max(hi.abs()) * 1e-9 {
        let w = lo.abs() * 0.01;
        (lo - w, hi + w)
    } else {
        (lo, hi)
    }
}

fn fmt_axis(v: f64, span: f64) -> String {
    if v.abs() >= 1e6 && span >= 1e5 {
        return fmt_compact(v);
    }
    let d = if span >= 500.0 { 0 } else if span >= 20.0 { 1 } else if span >= 1.0 { 2 } else if span >= 0.05 { 3 } else if span >= 0.0005 { 5 } else { ((-span.max(1e-12).log10()).ceil() as usize + 2).min(14) };
    // 0 に丸まる値が「-0」にならないようにする
    let v = if v.abs() < 0.5 * 10f64.powi(-(d as i32)) { 0.0 } else { v };
    let s = format!("{v:.d$}");
    if s.len() > 9 && v.abs() >= 1000.0 { fmt_compact(v) } else { s }
}

enum Step {
    Ms(i64),
    Months(i64),
}

fn time_step(tf_ms: i64, bw: f32) -> Step {
    const M: i64 = 60_000;
    let need = (96.0 / bw.max(0.01)) as f64 * tf_ms as f64;
    for s in [M, 5 * M, 15 * M, 30 * M, 60 * M, 120 * M, 240 * M, 360 * M, 720 * M, 1440 * M, 2880 * M, 10_080 * M, 20_160 * M] {
        if s as f64 >= need {
            return Step::Ms(s);
        }
    }
    for k in [1, 3, 6, 12, 24, 60, 120] {
        if (k * 43_200 * M) as f64 >= need {
            return Step::Months(k);
        }
    }
    Step::Months(240)
}

/// 日足より長い足の日付。データ元によって足の時刻が前の日の 21〜23 時(UTC)になるので、その分を送って数える。
/// 表示の時差では動かさない(日付は取引所の日付)
fn day_of(ms: i64) -> timefmt::DateTime {
    timefmt::to_datetime(ms + 3 * 3_600_000, 0)
}

/// リプレイで、end の時点までに見えていた足。
/// 途中までしか進んでいない足は、細かい足から作り直す。細かい足が無ければ出さない(先の高値・安値を見せないため)
pub fn replay_bars(all: &[Bar], tf: data::Tf, end: i64, sym: &str, feeds: &HashMap<(String, data::Tf), Feed>) -> Vec<Bar> {
    let k = all.partition_point(|b| b.t < end);
    if k == 0 {
        return Vec::new();
    }
    let last = all[k - 1];
    let close = all.get(k).map(|b| b.t).unwrap_or(i64::MAX).min(tf.end(last.t));
    if close <= end {
        return all[..k].to_vec();
    }
    let mut out = all[..k - 1].to_vec();
    // 足が閉じた時刻が end までの、いちばん細かい足を探す
    let fine = data::Tf::ALL.iter().filter(|t| t.ms() < tf.ms()).filter_map(|t| feeds.get(&(sym.to_string(), *t)).map(|f| (*t, f))).find_map(|(t, f)| {
        let part: Vec<Bar> = f.bars.iter().skip(f.bars.partition_point(|b| b.t < last.t)).take_while(|b| t.end(b.t) <= end).copied().collect();
        // 足の始まりから揃っているものだけを使う
        (part.first().is_some_and(|b| b.t < last.t + t.ms()) && f.coarse_before.is_none_or(|c| c <= last.t)).then_some(part)
    });
    if let Some(part) = fine {
        out.extend(sumi_core::aggregate_by(&part, |_| last.t));
    }
    out
}

/// 上位の足。いまの足(raw)をまとめ、それより前は上位の足のデータ(older)でつなぐ。
/// 返すのは (足, raw の各足が入る上位の足の番号)
fn higher_bars(raw: &[Bar], tf: data::Tf, older: &[Bar]) -> (Vec<Bar>, Vec<usize>) {
    let groups = sumi_core::aggregate_by(raw, |t| tf.start(t));
    // いちばん古いまとまりは途中から始まっているかもしれないので、上位の足があればそちらを使う
    let shift = if tf == data::Tf::W1 || tf == data::Tf::Mo1 { 24 } else if tf == data::Tf::D1 { 3 } else { 0 } * 3_600_000;
    let first = groups.get(1).or(groups.first()).map(|b| b.t).unwrap_or(0);
    let mut out: Vec<Bar> = if groups.len() > 1 { older.iter().filter(|b| tf.start(b.t + shift) < first).copied().collect() } else { Vec::new() };
    let skip = (!out.is_empty()) as usize;
    let base = out.len();
    out.extend_from_slice(&groups[skip.min(groups.len())..]);
    let mut g = 0;
    let at = raw.iter().map(|b| {
        let st = tf.start(b.t);
        while g + 1 < groups.len() && groups[g].t != st {
            g += 1;
        }
        (base + g).saturating_sub(skip)
    }).collect();
    (out, at)
}

/// 上位の足で計算した指標を、いまの足に並べ直す。
/// まだ閉じていない上位の足の値は出さず、閉じたところで新しい値に変わる(最新の足だけは、いまの途中の値)
fn spread(out: &mut IndicatorOutput, at: &[usize]) {
    let n = at.len();
    let last = |i: usize| i + 1 == n || at[i + 1] != at[i];
    let pick = |i: usize| if last(i) { Some(at[i]) } else { at[i].checked_sub(1) };
    let per = (n as f64 / (at.last().zip(at.first()).map(|(b, a)| b - a + 1).unwrap_or(1)) as f64).round() as i32;
    for pl in &mut out.plots {
        let mark = matches!(pl.kind, PlotKind::MarkAbove | PlotKind::MarkBelow);
        pl.values = (0..n).map(|i| pick(i).filter(|_| !mark || last(i)).and_then(|k| pl.values.get(k)).copied().unwrap_or(f64::NAN)).collect();
        if let Some(c) = &pl.colors {
            pl.colors = Some((0..n).map(|i| pick(i).and_then(|k| c.get(k)).copied().unwrap_or([0, 0, 0, 0])).collect());
        }
        pl.offset *= per.max(1);
    }
    if let Some(bg) = &out.bg {
        out.bg = Some((0..n).map(|i| pick(i).and_then(|k| bg.get(k)).copied().unwrap_or([0, 0, 0, 0])).collect());
    }
}

/// 荒い足(日足)が coarse 本つないであるとき、指標をどこで分けて計算するか(0 は分けない)
fn split_at(coarse: usize, n: usize, htf: Option<data::Tf>) -> usize {
    if coarse < n && htf.is_none_or(|t| t.ms() < data::Tf::D1.ms()) { coarse } else { 0 }
}

/// 前半と後半で別々に計算した指標をつなぐ(n は前半の本数)
fn join(a: IndicatorOutput, mut b: IndicatorOutput, n: usize) -> IndicatorOutput {
    if a.bg.is_some() || b.bg.is_some() {
        let m = b.plots.first().map(|p| p.values.len()).or(b.bg.as_ref().map(|g| g.len())).unwrap_or(0);
        let mut g = a.bg.unwrap_or_default();
        g.resize(n, [0; 4]);
        g.append(&mut b.bg.take().unwrap_or_else(|| vec![[0; 4]; m]));
        b.bg = Some(g);
    }
    for (k, pb) in b.plots.iter_mut().enumerate() {
        let pa = a.plots.get(k);
        let mut v: Vec<f64> = pa.map(|p| p.values.clone()).unwrap_or_default();
        v.resize(n, f64::NAN);
        v.append(&mut pb.values);
        pb.values = v;
        if let Some(cb) = &mut pb.colors {
            let mut c = pa.and_then(|p| p.colors.clone()).unwrap_or_default();
            c.resize(n, pb.color);
            c.append(cb);
            *cb = c;
        }
    }
    b
}

/// 描画の点が入る足の番号。時間足を長くしたときに、次の足の側へずれないよう、その時刻を含む足に付ける
fn bar_idx(bars: &[Bar], t: i64, tf_ms: i64) -> f64 {
    (time_to_idx(bars, t, tf_ms) + 1e-6).floor()
}

fn seg_dist(p: Pos2, a: Pos2, b: Pos2) -> f32 {
    let ab = b - a;
    let l2 = ab.length_sq();
    let tt = if l2 < 1e-6 { 0.0 } else { ((p - a).dot(ab) / l2).clamp(0.0, 1.0) };
    (p - (a + ab * tt)).length()
}

/// 線分のうち、枠の中に入っている所(0〜1)
fn clip_seg(a: Pos2, b: Pos2, r: Rect) -> Option<(f64, f64)> {
    let (mut t0, mut t1) = (0.0f64, 1.0f64);
    for (p, d, lo, hi) in [(a.x, b.x - a.x, r.left(), r.right()), (a.y, b.y - a.y, r.top(), r.bottom())] {
        let (p, d, lo, hi) = (p as f64, d as f64, lo as f64, hi as f64);
        if d.abs() < 1e-9 {
            if p < lo || p > hi {
                return None;
            }
            continue;
        }
        let (u, v) = ((lo - p) / d, (hi - p) / d);
        t0 = t0.max(u.min(v));
        t1 = t1.min(u.max(v));
    }
    (t0 < t1).then_some((t0, t1))
}

/// つながった線分を、線の種類どおりに描く。
/// 破線・点線は、画面に入る所だけを刻む(延長線は何千ピクセルも先まであるため)
fn stroke_segs(sh: &mut Vec<Shape>, segs: &[[Pos2; 2]], st: Stroke, dash: Dash, area: Rect) {
    let w = st.width as f64;
    let (on, gap) = match dash {
        Dash::Solid => {
            sh.extend(segs.iter().map(|s| Shape::line_segment(*s, st)));
            return;
        }
        Dash::Dash => ((w * 3.5).max(6.0), (w * 2.0).max(4.0)),
        Dash::Dot => (w.max(1.0), (w * 1.8).max(2.5)),
    };
    let area = area.expand(st.width + 1.0);
    let (mut run, mut prev) = (0.0f64, None);
    for [a, b] in segs {
        if prev != Some(*a) {
            run = 0.0;
        }
        prev = Some(*b);
        let len = (*b - *a).length() as f64;
        if !len.is_finite() || len <= 0.0 {
            continue;
        }
        if let Some((t0, t1)) = clip_seg(*a, *b, area) {
            let (from, to) = (run + t0 * len, run + t1 * len);
            let at = |s: f64| *a + (*b - *a) * ((s - run) / len) as f32;
            let mut k = (from / (on + gap)).floor() * (on + gap);
            while k < to {
                let (s, e) = (k.max(from), (k + on).min(to));
                if e > s {
                    sh.push(Shape::line_segment([at(s), at(e)], st));
                }
                k += on + gap;
            }
        }
        run += len;
    }
}

/// 文字の描画が占める、おおよその枠
fn text_box(d: &Drawing, at: Pos2) -> Rect {
    let s = d.text_size();
    let w: f32 = d.text.chars().map(|c| if c.is_ascii() { 0.58 } else { 1.0 }).sum::<f32>().max(1.5) * s;
    Rect::from_min_size(at - vec2(3.0, s * 1.25), vec2(w + 6.0, s * 1.35))
}

/// ポジションの、利確と損切りの既定の色
pub const POS_WIN: [u8; 4] = [79, 168, 139, 255];
pub const POS_LOSE: [u8; 4] = [214, 84, 62, 255];

fn fib_price(d: &Drawing, l: f64) -> f64 {
    d.pts[1].1 + (d.pts[0].1 - d.pts[1].1) * l
}

/// 描画を、線分の集まりにする(当たり判定と線描きの両方で使う)
fn geom(d: &Drawing, sp: &[Pos2], main: Rect, ym: &YMap) -> Vec<[Pos2; 2]> {
    let mut v = Vec::new();
    if sp.is_empty() {
        return v;
    }
    let boxed = |v: &mut Vec<[Pos2; 2]>, r: Rect| {
        v.push([r.left_top(), r.right_top()]);
        v.push([r.right_top(), r.right_bottom()]);
        v.push([r.right_bottom(), r.left_bottom()]);
        v.push([r.left_bottom(), r.left_top()]);
    };
    match d.kind {
        Tool::HLine => v.push([pos2(main.left(), sp[0].y), pos2(main.right(), sp[0].y)]),
        Tool::VLine => v.push([pos2(sp[0].x, main.top()), pos2(sp[0].x, main.bottom())]),
        Tool::Text => boxed(&mut v, text_box(d, sp[0])),
        Tool::Brush => v.extend(sp.windows(2).map(|w| [w[0], w[1]])),
        _ if sp.len() < 2 => {}
        Tool::Trend => v.push([sp[0], sp[1]]),
        Tool::Xabcd => v.extend(sp.windows(2).map(|w| [w[0], w[1]])),
        Tool::Position => {
            let (y0, y1) = sp.iter().fold((f32::MAX, f32::MIN), |a, q| (a.0.min(q.y), a.1.max(q.y)));
            boxed(&mut v, Rect::from_min_max(pos2(sp[0].x.min(sp[1].x), y0), pos2(sp[0].x.max(sp[1].x), y1)));
        }
        Tool::ExtLine => {
            let dir = sp[1] - sp[0];
            if dir.length() < 0.5 {
                v.push([sp[0], sp[1]]);
            } else {
                let far = dir * (6000.0 / dir.length());
                v.push([sp[0] - far, sp[0] + far]);
            }
        }
        Tool::Arrow => {
            v.push([sp[0], sp[1]]);
            let dir = sp[1] - sp[0];
            if dir.length() > 2.0 {
                let u = dir / dir.length();
                let n = vec2(-u.y, u.x);
                v.push([sp[1], sp[1] - u * 11.0 + n * 5.0]);
                v.push([sp[1], sp[1] - u * 11.0 - n * 5.0]);
            }
        }
        Tool::Ellipse => {
            let r = Rect::from_two_pos(sp[0], sp[1]);
            let pt = |k: usize| {
                let a = std::f32::consts::TAU * k as f32 / 48.0;
                r.center() + vec2(a.cos() * r.width() / 2.0, a.sin() * r.height() / 2.0)
            };
            v.extend((0..48).map(|k| [pt(k), pt(k + 1)]));
        }
        Tool::Ray => {
            let dir = sp[1] - sp[0];
            let far = if dir.length() < 0.5 { sp[1] } else { sp[0] + dir * (6000.0 / dir.length()) };
            v.push([sp[0], far]);
        }
        Tool::Rect | Tool::Measure => boxed(&mut v, Rect::from_two_pos(sp[0], sp[1])),
        Tool::Channel => {
            v.push([sp[0], sp[1]]);
            if sp.len() > 2 {
                v.push([sp[2], sp[2] + (sp[1] - sp[0])]);
            }
        }
        Tool::Fib => {
            let x0 = sp[0].x.min(sp[1].x);
            let x1 = if d.look.short { sp[0].x.max(sp[1].x) } else { main.right() };
            for (l, _) in d.look.shown_levels() {
                let y = ym.y(fib_price(d, l));
                v.push([pos2(x0, y), pos2(x1, y)]);
            }
        }
        _ => {}
    }
    v
}

fn draw_icon(p: &egui::Painter, r: Rect, kind: u8, col: Color32) {
    let c = r.center();
    let s = Stroke::new(1.2, col);
    match kind {
        0 => {
            // 目(表示切替)
            p.circle_stroke(c, 4.2, s);
            p.circle_filled(c, 1.6, col);
        }
        1 => {
            // 歯車(設定)
            p.circle_stroke(c, 2.6, s);
            for k in 0..6 {
                let a = k as f32 * std::f32::consts::PI / 3.0;
                let d = vec2(a.cos(), a.sin());
                p.line_segment([c + d * 3.6, c + d * 5.4], s);
            }
        }
        _ => {
            p.line_segment([c + vec2(-3.5, -3.5), c + vec2(3.5, 3.5)], s);
            p.line_segment([c + vec2(-3.5, 3.5), c + vec2(3.5, -3.5)], s);
        }
    }
}

impl Pane {
    pub fn new(cfg: PaneCfg) -> Self {
        Pane { cfg, right_off: 8.0, bw: 7.0, y_manual: None, cache: HashMap::new(), ha: (0, Vec::new()), drag: Drag::None, grab: None, ctx_price: 0.0, ctx_time: 0, grab_pts: Vec::new(), tail: None, legend_open: None, want_range: None }
    }

    pub fn reset_view(&mut self) {
        self.right_off = 8.0;
        self.y_manual = None;
    }

    fn compute(ind: &IndCfg, raw: &[Bar], higher: Option<(Vec<Bar>, Vec<usize>)>, cx: &mut Cx, key: u64) -> Cached {
        let bars = higher.as_ref().map(|h| &h.0[..]).unwrap_or(raw);
        let mut c = Cached { key, name: String::new(), overlay: false, out: IndicatorOutput::default(), err: None, inputs: Vec::new(), backtest: None, looks: ind.look.plots.clone(), toned: Vec::new(), levels: Vec::new() };
        match &ind.kind {
            IndKind::Builtin(id) => {
                let Some(def) = indicators::find(id) else {
                    c.err = Some(format!("'{id}' は不明な指標です"));
                    return c;
                };
                let ps: Vec<String> = def.params.iter().zip(&ind.params).filter(|(d, v)| d.name != indicators::SRC.name && !(id == "vwap" && **v == 0.0)).map(|(_, v)| format!("{}", (v * 1000.0).round() / 1000.0)).collect();
                c.name = if ps.is_empty() { def.name.to_string() } else { format!("{} {}", def.name, ps.join(",")) };
                c.overlay = def.overlay;
                c.out = indicators::compute(id, &ind.params, bars, ind.look.up.unwrap_or(cx.th.up.to_array()), ind.look.down.unwrap_or(cx.th.down.to_array()));
            }
            IndKind::Script(name) => {
                c.name = name.clone();
                let Some(doc) = cx.scripts.iter().find(|s| s.name == *name) else {
                    c.err = Some(t("スクリプトが見つかりません", "Script not found").into());
                    return c;
                };
                let h = hash_of(&doc.src);
                let entry = cx.compiled.entry(name.clone()).or_insert_with(|| (0, Err(String::new())));
                if entry.0 != h {
                    *entry = (h, sumi_core::script::compile(&doc.src));
                }
                match &entry.1 {
                    // 売買の検証は、約定をいまの足で数えるので、上位の足では計算しない
                    Ok(sc) => match sc.run(bars, &ind.params).and_then(|r| if r.backtest.is_some() && higher.is_some() { sc.run(raw, &ind.params) } else { Ok(r) }) {
                        Ok(r) => {
                            c.name = r.name;
                            c.overlay = r.overlay;
                            c.out = r.output;
                            c.inputs = r.inputs;
                            c.backtest = r.backtest;
                        }
                        Err(e) => c.err = Some(e),
                    },
                    Err(e) => c.err = Some(e.clone()),
                }
            }
        }
        if let Some((_, at)) = higher.as_ref().filter(|_| c.backtest.is_none()) {
            spread(&mut c.out, at);
            if let Some(tf) = ind.tf {
                c.name = format!("{} · {}", c.name, tf.label());
            }
        }
        c.toned = c.out.plots.iter().map(|p| p.colors.is_some()).collect();
        for (k, pl) in c.out.plots.iter_mut().enumerate() {
            if let Some(Some(col)) = ind.colors.get(k) {
                pl.color = *col;
                pl.colors = None;
            }
            if ind.width > 0.0 && pl.kind == PlotKind::Line {
                pl.width = ind.width;
            }
            if let Some(l) = ind.look.plots.get(k).filter(|l| l.width > 0.0) {
                pl.width = l.width;
            }
        }
        // 水平線は、もともとの色なら控えめに出す
        for (_, col) in &mut c.out.hlines {
            col[3] = (col[3] as f32 * 0.6) as u8;
        }
        c.levels = c.out.hlines.clone();
        let mut k = 0;
        c.out.hlines.retain_mut(|(v, col)| {
            let l = ind.look.levels.get(k).copied().unwrap_or_default();
            k += 1;
            *v = l.v.unwrap_or(*v);
            *col = l.color.unwrap_or(*col);
            !l.hide
        });
        for (f, over) in c.out.fills.iter_mut().zip(&ind.look.fills) {
            f.2 = over.unwrap_or(f.2);
        }
        c
    }

    /// 共通の指標とこの画面だけの指標を合わせて描き、終わったら元のリストへ戻す
    pub fn show(&mut self, ui: &mut Ui, rect: Rect, feed: Option<&Feed>, cx: &mut Cx, pane_idx: usize) -> PaneOut {
        let mut inds: Vec<IndCfg> = Vec::with_capacity(cx.global.len() + self.cfg.inds.len());
        for mut i in cx.global.drain(..) {
            i.global = true;
            inds.push(i);
        }
        for mut i in self.cfg.inds.drain(..) {
            i.global = false;
            inds.push(i);
        }
        let out = self.show_inner(ui, rect, feed, cx, pane_idx, &mut inds);
        for i in inds {
            if i.global { cx.global.push(i) } else { self.cfg.inds.push(i) }
        }
        out
    }

    fn show_inner(&mut self, ui: &mut Ui, rect: Rect, feed: Option<&Feed>, cx: &mut Cx, pane_idx: usize, inds: &mut Vec<IndCfg>) -> PaneOut {
        let th = cx.th;
        let mut out = PaneOut::default();
        let p = ui.painter_at(rect);
        p.rect_filled(rect, 0.0, th.bg);
        let id = ui.scope_id().with(("pane", pane_idx));
        let resp = ui.interact(rect, id, Sense::click_and_drag());
        if resp.clicked() || resp.drag_started() || resp.secondary_clicked() {
            out.activate = true;
        }

        let all: &[Bar] = feed.map(|f| &f.bars[..]).unwrap_or(&[]);
        let cut_bars = cx.replay_end.map(|end| replay_bars(all, self.cfg.tf, end, &self.cfg.symbol, cx.feeds));
        let raw: &[Bar] = cut_bars.as_deref().unwrap_or(all);
        let data_key = hash_of((&self.cfg.symbol, self.cfg.tf, feed.map(|f| f.version).unwrap_or(0), raw.len(), raw.last().map(|b| (b.c.to_bits(), b.v.to_bits())), cx.th.up, cx.th.down));
        let tf_ms = self.cfg.tf.ms();
        let sym = self.cfg.symbol.clone();

        // ── 指標の計算(足や設定が変わったときだけ) ──
        let coarse = feed.and_then(|f| f.coarse_before).map(|t| raw.partition_point(|b| b.t < t)).unwrap_or(0);
        for ind in inds.iter() {
            let src_hash = match &ind.kind {
                IndKind::Script(n) => cx.scripts.iter().find(|s| s.name == *n).map(|s| hash_of(&s.src)).unwrap_or(0),
                _ => 0,
            };
            let key = hash_of((data_key, ind.params.iter().map(|x| x.to_bits()).collect::<Vec<_>>(), src_hash, &ind.colors, ind.width.to_bits(), format!("{:?}", ind.look)));
            let htf = ind.tf.filter(|t| t.ms() > tf_ms);
            // 古い側が荒い足(日足)でつないであるときは、分けて計算する。混ぜると、境目のあとの平均などがずれ、
            // 売買の検証も日足の上で売買してしまう。日足より長い足にまとめるときは、混ざっていても正しい
            let cut = split_at(coarse, raw.len(), htf);
            let (head, body) = raw.split_at(cut);
            let older: &[Bar] = htf.and_then(|t| cx.feeds.get(&(sym.clone(), t))).map(|f| &f.bars[..]).unwrap_or(&[]);
            // 上位の足は、いまの足より前の分しか使わないので、古い方が増えたときだけ計算し直す
            let key = hash_of((key, htf, older.first().map(|b| b.t), htf.map(|t| older.partition_point(|b| b.t < t.start(body.first().map(|b| b.t).unwrap_or(0)))), cut));
            if self.cache.get(&ind.uid).map(|c| c.key) != Some(key) {
                let higher = htf.filter(|_| !body.is_empty()).map(|t| higher_bars(body, t, older));
                let plain = higher.is_none();
                let mut c = Self::compute(ind, body, higher, cx, key);
                if cut > 0 {
                    // 荒い側は、上位の足の指標と売買の検証では空けておく
                    let a = if plain && c.backtest.is_none() && c.err.is_none() { Self::compute(ind, head, None, cx, key).out } else { IndicatorOutput::default() };
                    c.out = join(a, std::mem::take(&mut c.out), cut);
                }
                self.cache.insert(ind.uid, c);
            }
        }
        let uids: Vec<u64> = inds.iter().map(|i| i.uid).collect();
        self.cache.retain(|k, _| uids.contains(k));

        let ha_store;
        let bars: &[Bar] = if self.cfg.kind == ChartKind::HeikinAshi {
            if self.ha.0 != data_key {
                self.ha = (data_key, sumi_core::heikin_ashi(raw));
            }
            ha_store = std::mem::take(&mut self.ha.1);
            &ha_store
        } else {
            ha_store = Vec::new();
            raw
        };
        let n = bars.len();

        // ── 枠の割り付け ──
        let subs: Vec<u64> = inds.iter().filter(|i| i.shown(self.cfg.tf) && self.cache.get(&i.uid).is_some_and(|c| !c.overlay && c.err.is_none())).map(|i| i.uid).collect();
        let avail_h = rect.height() - TIME_H;
        let sub_h = if subs.is_empty() { 0.0 } else { (avail_h * 0.24).min(avail_h * 0.62 / subs.len() as f32).max(34.0) };
        let main = Rect::from_min_max(rect.left_top(), pos2(rect.right() - AXIS_W, rect.top() + avail_h - sub_h * subs.len() as f32));
        let plot_w = main.width().max(10.0);

        if n == 0 {
            let (msg, err) = match feed.map(|f| &f.status) {
                Some(Status::Error(e)) => (e.clone(), true),
                _ if cx.replay_end.is_some() && !all.is_empty() => (t("リプレイのこの時点では、まだ足がありません", "No bars yet at this point of the replay").to_string(), false),
                _ if sym.is_empty() => (t("銘柄を入力してください", "Enter a symbol").to_string(), false),
                _ => (t("読み込み中…", "Loading…").to_string(), false),
            };
            p.text(rect.center() - vec2(0.0, 14.0), Align2::CENTER_CENTER, data::display(&sym), FontId::proportional(20.0), th.dim);
            p.text(rect.center() + vec2(0.0, 12.0), Align2::CENTER_CENTER, msg, FontId::proportional(13.0), if err { th.up } else { th.dim });
            if err {
                let br = Rect::from_center_size(rect.center() + vec2(0.0, 44.0), vec2(96.0, 26.0));
                if ui.put(br, egui::Button::new(t("もう一度", "Retry"))).clicked() {
                    out.retry = true;
                }
            }
            self.frame(&p, rect, cx);
            self.ha.1 = ha_store;
            return out;
        }

        // 過去を見ているあいだに新しい足が来ても、見ている場所を動かさない
        let series = hash_of((&sym, self.cfg.tf, cx.replay_end.is_some()));
        if let Some((_, t0)) = self.tail.filter(|(k, _)| *k == series && self.right_off < 0.0) {
            self.right_off -= (n - bars.partition_point(|b| b.t <= t0)) as f64;
        }
        self.tail = Some((series, bars[n - 1].t));
        if let Some(span) = self.want_range.take() {
            let from = bars[n - 1].t.saturating_sub(span);
            let cnt = (n - bars.partition_point(|b| b.t < from)).max(5);
            self.bw = (plot_w / (cnt as f32 + 4.0)).clamp(0.15, 90.0);
            self.right_off = 3.0;
            self.y_manual = None;
        }

        // ── 横方向の操作 ──
        let ptr = resp.hover_pos().or_else(|| resp.interact_pointer_pos());
        let end_of = |ro: f64| (n as f64 - 1.0) + ro + 0.5;
        if resp.hovered() {
            let (sd, zd) = ui.input(|i| (i.smooth_scroll_delta, i.zoom_delta()));
            let factor = zd * (sd.y * 0.004).exp();
            if (factor - 1.0).abs() > 1e-4 {
                let px = ptr.map(|q| q.x.min(main.right())).unwrap_or(main.right());
                let xm = XMap { right: main.right(), end: end_of(self.right_off), bw: self.bw };
                let idx_c = xm.idx(px);
                self.bw = (self.bw * factor).clamp(0.15, 90.0);
                self.right_off = idx_c + ((main.right() - px) / self.bw) as f64 - (n as f64 - 1.0) - 0.5;
            }
            if sd.x.abs() > 0.0 {
                self.right_off -= (sd.x / self.bw) as f64;
            }
        }
        let press = resp.interact_pointer_pos();
        if resp.drag_started() {
            self.drag = Drag::Pan;
            if let Some(q) = press {
                if q.x > main.right() {
                    self.drag = Drag::ScaleY;
                } else if q.y > rect.bottom() - TIME_H {
                    self.drag = Drag::ScaleX;
                }
            }
        }
        let dd = resp.drag_delta();
        if resp.dragged() {
            match self.drag {
                Drag::ScaleX => self.bw = (self.bw * (-dd.x * 0.006).exp()).clamp(0.15, 90.0),
                Drag::Pan if *cx.tool == Tool::Cursor => self.right_off -= (dd.x / self.bw) as f64,
                _ => {}
            }
        }
        let mut on_empty = false;
        if resp.double_clicked() {
            match press {
                Some(q) if q.x > main.right() => self.y_manual = None,
                // 線の上なら、その線の設定を開く(下の「選択と移動」で)
                _ if *cx.tool == Tool::Cursor => on_empty = true,
                _ => {}
            }
        }
        // 過去へは、最初の足が画面の右寄り(幅の6割あたり)に来るところまで。それ以上行くと何も映らなくなる
        let keep = ((plot_w / self.bw) as f64 * 0.4).clamp(3.0, (n as f64).max(3.0));
        self.right_off = fit(self.right_off, -(n as f64) + keep, (plot_w / self.bw) as f64 - 3.0);
        let xm = XMap { right: main.right(), end: end_of(self.right_off), bw: self.bw };
        let i_lo = (xm.idx(main.left()).floor().max(0.0)) as usize;
        let i_hi = (xm.idx(main.right()).ceil().max(0.0) as usize).min(n - 1);
        if i_lo < 40 {
            out.want_more = true;
        }

        // ── 縦の範囲 ──
        let log = self.cfg.log;
        let (mut lo, mut hi) = (f64::MAX, f64::MIN);
        for b in &bars[i_lo.min(n - 1)..=i_hi] {
            lo = lo.min(b.l);
            hi = hi.max(b.h);
        }
        if lo > hi {
            lo = bars[n - 1].l;
            hi = bars[n - 1].h;
        }
        if log {
            lo = lo.max(1e-12).ln();
            hi = hi.max(1e-12).ln();
        }
        let pad = ((hi - lo) * 0.08).max(hi.abs() * 1e-6).max(1e-9);
        // 上の見出しの行(銘柄・四本値)にローソク足が重ならないよう、上を少し広く空ける
        let room = (30.0 / (main.height() as f64).max(60.0)).min(0.2);
        let auto = (lo - pad, hi + pad.max((hi - lo + pad) * room / (1.0 - room)));
        let (ylo, yhi) = self.y_manual.unwrap_or(auto);
        let mut ym = YMap { top: main.top() + 4.0, bot: main.bottom() - 4.0, lo: ylo, hi: yhi, log };
        if resp.dragged() {
            let h = (ym.bot - ym.top) as f64;
            match self.drag {
                Drag::ScaleY => {
                    let k = (dd.y as f64 * 0.006).exp();
                    let mid = (ym.lo + ym.hi) / 2.0;
                    let half = (ym.hi - ym.lo) / 2.0 * k;
                    self.y_manual = Some((mid - half, mid + half));
                }
                Drag::Pan if *cx.tool == Tool::Cursor && self.y_manual.is_some() => {
                    let dv = dd.y as f64 / h * (ym.hi - ym.lo);
                    self.y_manual = Some((ym.lo + dv, ym.hi + dv));
                }
                _ => {}
            }
            if let Some((a, b)) = self.y_manual {
                ym.lo = a;
                ym.hi = b;
            }
        }

        // ── 描画ツールの操作 ──
        let cx_tool = &cx.tool.clone();
        let to_point = |q: Pos2, magnet: bool| -> (i64, f64) {
            // 点は足の上に置く(ブラシだけは、なぞったとおり)
            let idx = if *cx_tool == Tool::Brush { xm.idx(q.x) } else { xm.idx(q.x).round() };
            let mut price = ym.inv(q.y);
            if magnet {
                let k = idx;
                if k >= 0.0 && (k as usize) < n {
                    let b = &bars[k as usize];
                    let best = [b.o, b.h, b.l, b.c].into_iter().min_by(|a, c| (ym.y(*a) - q.y).abs().total_cmp(&(ym.y(*c) - q.y).abs())).unwrap();
                    if (ym.y(best) - q.y).abs() < 14.0 {
                        price = best;
                    }
                }
            }
            (idx_to_time(bars, idx, tf_ms), price)
        };
        let to_screen = |pt: &(i64, f64)| pos2(xm.x(bar_idx(bars, pt.0, tf_ms)), ym.y(pt.1));
        let brush_screen = |pt: &(i64, f64)| pos2(xm.x(time_to_idx(bars, pt.0, tf_ms)), ym.y(pt.1));
        let screen_of = |d: &Drawing| -> Vec<Pos2> { if d.kind == Tool::Brush { d.pts.iter().map(brush_screen).collect() } else { d.pts.iter().map(to_screen).collect() } };
        // 指はマウスより太いので、つかめる範囲を広げる
        let touch = ui.input(|i| i.any_touches());
        let (grab_r, hit_r) = if touch { (18.0, 13.0) } else { (9.0, 6.0) };
        let in_main = |q: Pos2| main.contains(q);
        // この足では隠す描画。選んでいるあいだと「隠れている描画も出す」のときは、薄く出して触れるようにする
        let tf = self.cfg.tf;
        let reveal = cx.reveal;
        let gone = move |d: &Drawing, picked: bool| d.hide_tf.contains(&tf) && !reveal && !picked;
        let tool = *cx.tool;
        let mut commit: Option<Drawing> = None;

        if tool != Tool::Cursor {
            if tool == Tool::Brush {
                if resp.drag_started() {
                    cx.pending.clear();
                    self.drag = Drag::Draw;
                }
                if resp.dragged() && self.drag == Drag::Draw {
                    if let Some(q) = press.filter(|q| in_main(*q)) {
                        let pt = to_point(q, false);
                        if cx.pending.last().map(|l| (brush_screen(l) - q).length() > 2.5).unwrap_or(true) {
                            cx.pending.push(pt);
                        }
                    }
                }
                if resp.drag_stopped() && cx.pending.len() > 1 {
                    commit = Some(Drawing::new(cx.presets, cx.draw_color, self.cfg.tf, tool, std::mem::take(cx.pending), String::new()));
                }
            } else {
                let need = tool.points();
                let mut add = None;
                if resp.clicked() || resp.drag_started() {
                    add = press.filter(|q| in_main(*q));
                    if resp.drag_started() {
                        self.drag = Drag::Draw;
                    }
                } else if resp.drag_stopped() && self.drag == Drag::Draw && !cx.pending.is_empty() {
                    // 押したまま引いて離した場合は、離した場所を次の点にする
                    add = ptr.filter(|q| in_main(*q) && (to_screen(cx.pending.last().unwrap()) - *q).length() > 6.0);
                }
                if let Some(q) = add {
                    cx.pending.push(to_point(q, cx.magnet));
                    if cx.pending.len() >= need {
                        let text = if tool == Tool::Text { t("テキスト", "Text").to_string() } else { String::new() };
                        commit = Some(Drawing::new(cx.presets, cx.draw_color, self.cfg.tf, tool, std::mem::take(cx.pending), text));
                    }
                }
            }
            if let Some(mut d) = commit.take() {
                if d.kind == Tool::Position && d.pts.len() == 2 {
                    // 損切りは、まず利確幅の半分(損益比 2)に置く
                    let (e, tg) = (d.pts[0].1, d.pts[1].1);
                    d.pts.push((d.pts[1].0, e - (tg - e) / 2.0));
                }
                let list = cx.drawings.entry(sym.clone()).or_default();
                list.push(d);
                *cx.selected = Some((sym.clone(), list.len() - 1));
                if !cx.keep_tool {
                    *cx.tool = Tool::Cursor;
                }
                self.drag = Drag::None;
            }
        } else if !cx.lock && !cx.hide_draw {
            // 選択と移動
            // 描画の無い銘柄に空の入れ物を作らない(作ると「変わった」と見なされ、やり直しが消える)
            let mut none = Vec::new();
            let list = cx.drawings.get_mut(&sym).unwrap_or(&mut none);
            let picked = cx.selected.as_ref().filter(|s| s.0 == sym).map(|s| s.1);
            let hit_body = |q: Pos2, list: &Vec<Drawing>| -> Option<usize> {
                (0..list.len()).rev().filter(|&k| !gone(&list[k], picked == Some(k))).find(|&k| {
                    let sp = screen_of(&list[k]);
                    geom(&list[k], &sp, main, &ym).iter().any(|s| seg_dist(q, s[0], s[1]) < hit_r)
                })
            };
            if resp.clicked() {
                if let Some(q) = press.filter(|q| in_main(*q)) {
                    *cx.selected = hit_body(q, list).map(|k| (sym.clone(), k));
                    if on_empty && cx.selected.is_some() {
                        on_empty = false;
                        out.draw_settings = true;
                    }
                }
            }
            // 右クリック(長押し)でも選ぶ。メニューから設定や削除ができるように
            if resp.secondary_clicked() || resp.long_touched() {
                if let Some(k) = ptr.filter(|q| in_main(*q)).and_then(|q| hit_body(q, list)) {
                    *cx.selected = Some((sym.clone(), k));
                }
            }
            if resp.drag_started() && self.drag == Drag::Pan {
                if let Some(q) = press.filter(|q| in_main(*q)) {
                    let sel = cx.selected.as_ref().filter(|s| s.0 == sym).map(|s| s.1).filter(|k| *k < list.len());
                    let handle = sel.and_then(|k| list[k].pts.iter().position(|pt| (to_screen(pt) - q).length() < grab_r));
                    if let (Some(h), true) = (handle, sel.is_some_and(|k| list[k].kind != Tool::Brush)) {
                        self.drag = Drag::Handle(h);
                        // 動かし始めで横スクロールした分を戻す
                        self.right_off += (dd.x / self.bw) as f64;
                    } else if let Some(k) = hit_body(q, list) {
                        *cx.selected = Some((sym.clone(), k));
                        self.drag = Drag::Move;
                        self.grab = Some((xm.idx(q.x), ym.inv(q.y)));
                        self.grab_pts = list[k].pts.clone();
                        // 動かし始めで横スクロールした分を戻す
                        self.right_off += (dd.x / self.bw) as f64;
                    }
                }
            }
            if resp.dragged() {
                if let (Some(q), Some(k)) = (press, cx.selected.as_ref().filter(|s| s.0 == sym).map(|s| s.1).filter(|k| *k < list.len())) {
                    match self.drag {
                        Drag::Handle(h) => list[k].pts[h] = to_point(q, cx.magnet),
                        Drag::Move => {
                            let (gi, gp) = self.grab.unwrap_or((xm.idx(q.x), ym.inv(q.y)));
                            let (ci, cp) = (xm.idx(q.x), ym.inv(q.y));
                            // もとの位置から、足の本数ぶんだけ動かす(少しずつ足すと、ずれがたまる)
                            let brush = list[k].kind == Tool::Brush;
                            let by = if brush { ci - gi } else { (ci - gi).round() };
                            let at = |t: i64| if brush { time_to_idx(bars, t, tf_ms) } else { bar_idx(bars, t, tf_ms) };
                            list[k].pts = self.grab_pts.iter().map(|o| (if by == 0.0 { o.0 } else { idx_to_time(bars, at(o.0) + by, tf_ms) }, if log { o.1 * (cp / gp) } else { o.1 + (cp - gp) })).collect();
                        }
                        _ => {}
                    }
                }
            }
        }
        if on_empty {
            self.reset_view();
        }
        if resp.drag_stopped() {
            self.drag = Drag::None;
            self.grab = None;
        }
        if resp.secondary_clicked() || resp.long_touched() {
            if let Some(q) = ptr {
                self.ctx_price = ym.inv(fit(q.y, main.top(), main.bottom()));
                self.ctx_time = idx_to_time(bars, fit(xm.idx(q.x).round(), 0.0, n as f64 - 1.0), tf_ms);
            }
        }
        if cx.active && !ui.ctx().egui_wants_keyboard_input() {
            let (del, esc, left, right) = ui.input(|i| (i.key_pressed(egui::Key::Delete) || i.key_pressed(egui::Key::Backspace), i.key_pressed(egui::Key::Escape), i.key_pressed(egui::Key::ArrowLeft), i.key_pressed(egui::Key::ArrowRight)));
            if del && !cx.lock && !cx.hide_draw {
                if let Some((s, k)) = cx.selected.take() {
                    if let Some(list) = cx.drawings.get_mut(&s) {
                        if k < list.len() {
                            list.remove(k);
                        }
                    }
                }
            }
            if esc {
                cx.pending.clear();
                *cx.tool = Tool::Cursor;
                *cx.selected = None;
                self.legend_open = None;
            }
            self.right_off += (right as i32 - left as i32) as f64 * 5.0;
        }

        // ── ここから描く ──
        let mp = p.with_clip_rect(main);
        let mut sh: Vec<Shape> = Vec::new();
        let grid = Stroke::new(1.0, th.grid);
        let span = if log { ym.hi.exp() - ym.lo.exp() } else { ym.hi - ym.lo };
        let yt = ticks(&ym);
        for v in &yt {
            let y = ym.y(*v).round() + 0.5;
            sh.push(Shape::line_segment([pos2(main.left(), y), pos2(main.right(), y)], grid));
        }
        // 時間の目盛り
        let step = time_step(tf_ms, self.bw);
        let mut tlabels: Vec<(f32, String, bool)> = Vec::new();
        let bucket = |ms: i64| -> (i64, timefmt::DateTime) {
            let daily = tf_ms >= 86_400_000;
            let d = if daily { day_of(ms) } else { timefmt::to_datetime(ms, cx.tz_min) };
            let local = if daily { ms + 3 * 3_600_000 } else { ms + cx.tz_min as i64 * 60_000 };
            (
                match step {
                    Step::Ms(s) if s >= 7 * 86_400_000 => (local.div_euclid(86_400_000) + 3).div_euclid(s / 86_400_000),
                    Step::Ms(s) => local.div_euclid(s),
                    Step::Months(k) => (d.year * 12 + d.month as i64 - 1).div_euclid(k),
                },
                d,
            )
        };
        let stride = ((1.0 / self.bw).ceil() as usize).max(1);
        let mut prev_b = if i_lo > 0 { Some(bucket(bars[i_lo - 1].t)) } else { None };
        for i in i_lo..=i_hi {
            let (b, d) = bucket(bars[i].t);
            if let Some((pb, pd)) = prev_b {
                if pb != b {
                    let x = xm.x(i as f64).round() + 0.5;
                    let new_day = (pd.year, pd.month, pd.day) != (d.year, d.month, d.day);
                    let (txt, strong) = match step {
                        Step::Months(_) if pd.year != d.year => (format!("{}", d.year), true),
                        Step::Months(_) => (if crate::is_ja() { format!("{}月", d.month) } else { format!("{:02}", d.month) }, false),
                        Step::Ms(s) if s >= 86_400_000 || new_day => (format!("{}/{:02}", d.month, d.day), pd.month != d.month),
                        Step::Ms(_) => (format!("{:02}:{:02}", d.hour, d.min), false),
                    };
                    sh.push(Shape::line_segment([pos2(x, main.top()), pos2(x, rect.bottom() - TIME_H)], grid));
                    tlabels.push((x, txt, strong));
                }
            }
            prev_b = Some((b, d));
        }
        mp.extend(sh.drain(..));

        // 指標の背景色・塗り(価格の下に敷く)
        let cached: Vec<(u64, bool)> = inds.iter().map(|i| (i.uid, i.shown(self.cfg.tf))).collect();
        for (uid, vis) in &cached {
            if let Some(c) = self.cache.get(uid).filter(|c| *vis && c.overlay && c.err.is_none()) {
                paint_under(&mut sh, &c.out, &xm, &ym, i_lo, i_hi, main);
            }
        }
        mp.extend(sh.drain(..));

        // 価格
        let body_w = (self.bw * 0.72).floor().max(1.0);
        match self.cfg.kind {
            ChartKind::Line | ChartKind::Area => {
                let pts: Vec<Pos2> = (i_lo..=i_hi).step_by(stride).map(|i| pos2(xm.x(i as f64), ym.y(bars[i].c))).collect();
                if self.cfg.kind == ChartKind::Area && pts.len() > 1 {
                    let mut mesh = egui::Mesh::default();
                    let top = th.accent.gamma_multiply(0.30);
                    for q in &pts {
                        mesh.colored_vertex(*q, top);
                        mesh.colored_vertex(pos2(q.x, main.bottom()), Color32::TRANSPARENT);
                    }
                    for k in 0..pts.len() as u32 - 1 {
                        mesh.add_triangle(2 * k, 2 * k + 1, 2 * k + 2);
                        mesh.add_triangle(2 * k + 1, 2 * k + 2, 2 * k + 3);
                    }
                    sh.push(Shape::mesh(mesh));
                }
                sh.push(Shape::line(pts, Stroke::new(1.6, th.accent)));
            }
            _ if self.bw < 1.0 => {
                // 足が1ピクセルより細いときは、同じ列の高値・安値をまとめて描く
                let mut i = i_lo;
                while i <= i_hi {
                    let x = xm.x(i as f64).round();
                    let (mut l, mut h, o) = (bars[i].l, bars[i].h, bars[i].o);
                    let mut c = bars[i].c;
                    i += 1;
                    while i <= i_hi && xm.x(i as f64).round() == x {
                        l = l.min(bars[i].l);
                        h = h.max(bars[i].h);
                        c = bars[i].c;
                        i += 1;
                    }
                    sh.push(Shape::line_segment([pos2(x + 0.5, ym.y(h)), pos2(x + 0.5, ym.y(l) + 1.0)], Stroke::new(1.0, if c >= o { th.up } else { th.down })));
                }
            }
            kind => {
                for i in i_lo..=i_hi {
                    let b = &bars[i];
                    let col = if b.c >= b.o { th.up } else { th.down };
                    let x = xm.x(i as f64).round() + 0.5;
                    let (yo, yc) = (ym.y(b.o), ym.y(b.c));
                    sh.push(Shape::line_segment([pos2(x, ym.y(b.h)), pos2(x, ym.y(b.l))], Stroke::new(1.0, col)));
                    if kind == ChartKind::Bar {
                        let w = (self.bw * 0.4).max(1.0);
                        sh.push(Shape::line_segment([pos2(x - w, yo), pos2(x, yo)], Stroke::new(1.0, col)));
                        sh.push(Shape::line_segment([pos2(x, yc), pos2(x + w, yc)], Stroke::new(1.0, col)));
                    } else if body_w >= 2.0 {
                        let r = Rect::from_min_max(pos2(x - body_w / 2.0, yo.min(yc)), pos2(x + body_w / 2.0, yo.max(yc).max(yo.min(yc) + 1.0)));
                        sh.push(Shape::rect_filled(r, 0.0, col));
                    }
                }
            }
        }
        mp.extend(sh.drain(..));

        // 重ねる指標
        for (uid, vis) in &cached {
            if let Some(c) = self.cache.get(uid).filter(|c| *vis && c.overlay && c.err.is_none()) {
                paint_plots(&mut sh, c, &xm, &ym, i_lo, i_hi, n, self.bw, None, th.bg);
            }
        }
        mp.extend(sh.drain(..));

        // 価格帯別出来高(いま見えている範囲)
        if self.cfg.vp {
            const BINS: usize = 48;
            let vis = &bars[i_lo.min(n - 1)..=i_hi];
            let (plo, phi) = vis.iter().fold((f64::MAX, f64::MIN), |a, b| (a.0.min(b.l), a.1.max(b.h)));
            if phi > plo {
                let mut vol = [[0.0f64; 2]; BINS];
                let bin = |v: f64| (((v - plo) / (phi - plo) * BINS as f64) as usize).min(BINS - 1);
                for b in vis {
                    let (a, z) = (bin(b.l), bin(b.h));
                    let share = b.v / (z - a + 1) as f64;
                    for slot in &mut vol[a..=z] {
                        slot[(b.c < b.o) as usize] += share;
                    }
                }
                let max = vol.iter().map(|v| v[0] + v[1]).fold(0.0, f64::max);
                if max > 0.0 {
                    let full = (main.width() * 0.24).min(220.0);
                    let step = (phi - plo) / BINS as f64;
                    let mut poc = 0;
                    for (k, v) in vol.iter().enumerate() {
                        if v[0] + v[1] > vol[poc][0] + vol[poc][1] {
                            poc = k;
                        }
                        let (y1, y0) = (ym.y(plo + step * k as f64), ym.y(plo + step * (k + 1) as f64));
                        let wu = (v[0] / max) as f32 * full;
                        let wd = (v[1] / max) as f32 * full;
                        let r = main.right();
                        sh.push(Shape::rect_filled(Rect::from_min_max(pos2(r - wu, y0 + 0.5), pos2(r, y1 - 0.5)), 0.0, th.up.gamma_multiply(0.32)));
                        sh.push(Shape::rect_filled(Rect::from_min_max(pos2(r - wu - wd, y0 + 0.5), pos2(r - wu, y1 - 0.5)), 0.0, th.down.gamma_multiply(0.32)));
                    }
                    let py = ym.y(plo + step * (poc as f64 + 0.5));
                    dashed(&mut sh, pos2(main.left(), py), pos2(main.right(), py), Stroke::new(1.0, th.accent.gamma_multiply(0.8)));
                    mp.text(pos2(main.right() - full - 6.0, py - 2.0), Align2::RIGHT_BOTTOM, format!("POC {}", fmt_price(plo + step * (poc as f64 + 0.5))), small(), th.accent);
                }
            }
            mp.extend(sh.drain(..));
        }

        // 比較する銘柄。見えている左端の値をそろえて、そこからの動きを重ねる
        let mut cmp_legend: Vec<(String, Color32, Option<f64>)> = Vec::new();
        for (k, csym) in self.cfg.compare.iter().enumerate() {
            let pal = indicators::PALETTE;
            let col = ink(pal[(k + 4) % pal.len()], th.bg, TEXT_MIN);
            let cb: &[Bar] = cx.feeds.get(&(csym.clone(), self.cfg.tf)).map(|f| &f.bars[..]).unwrap_or(&[]);
            let cb_cut = cx.replay_end.map(|end| replay_bars(cb, self.cfg.tf, end, csym, cx.feeds));
            let cb = cb_cut.as_deref().unwrap_or(cb);
            let i0 = i_lo.min(n - 1);
            let j0 = cb.partition_point(|b| b.t <= bars[i0].t);
            if cb.is_empty() || j0 == 0 {
                cmp_legend.push((csym.clone(), col, None));
                continue;
            }
            let (mut j, base_c, base_m) = (j0 - 1, cb[j0 - 1].c, raw[i0].c);
            let mut pts = Vec::with_capacity(i_hi - i0 + 1);
            for i in i0..=i_hi {
                while j + 1 < cb.len() && cb[j + 1].t <= bars[i].t {
                    j += 1;
                }
                pts.push(pos2(xm.x(i as f64), ym.y(base_m * cb[j].c / base_c)));
            }
            cmp_legend.push((csym.clone(), col, Some(100.0 * (cb[j].c / base_c - 1.0))));
            sh.push(Shape::line(pts, Stroke::new(1.6, col)));
        }
        mp.extend(sh.drain(..));

        // アラートの線
        for a in cx.alerts.iter().filter(|a| a.symbol == sym && a.active) {
            let y = ym.y(a.price);
            dashed(&mut sh, pos2(main.left(), y), pos2(main.right(), y), Stroke::new(1.0, th.accent));
            let label = match a.cond {
                AlertCond::Above => t("以上で通知", "alert ≥"),
                AlertCond::Below => t("以下で通知", "alert ≤"),
                AlertCond::Cross => t("到達で通知", "alert ×"),
            };
            mp.text(pos2(main.right() - 6.0, y - 3.0), Align2::RIGHT_BOTTOM, format!("{label}  {}", fmt_price(a.price)), small(), th.accent);
        }
        mp.extend(sh.drain(..));

        // 描画
        let sel_here = cx.selected.as_ref().filter(|s| s.0 == sym).map(|s| s.1);
        if let Some(list) = cx.drawings.get(&sym).filter(|_| !cx.hide_draw) {
            for (k, d) in list.iter().enumerate().filter(|(k, d)| !gone(d, sel_here == Some(*k))) {
                let sp = screen_of(d);
                let mut mp = mp.clone();
                if d.hide_tf.contains(&tf) {
                    mp.multiply_opacity(0.35);
                }
                paint_drawing(&mp, d, &sp, main, &ym, &th, sel_here == Some(k), bars, tf_ms, cx.sizer);
            }
        }
        if tool != Tool::Cursor && !cx.pending.is_empty() {
            let mut pts = cx.pending.clone();
            if let (Some(q), true) = (ptr.filter(|q| in_main(*q)), tool != Tool::Brush) {
                pts.push(to_point(q, cx.magnet));
            }
            let d = Drawing::new(cx.presets, cx.draw_color, self.cfg.tf, tool, pts, String::new());
            let sp = screen_of(&d);
            paint_drawing(&mp, &d, &sp, main, &ym, &th, true, bars, tf_ms, cx.sizer);
        }

        // ── 軸 ──
        let axis_x = main.right();
        p.line_segment([pos2(axis_x + 0.5, rect.top()), pos2(axis_x + 0.5, rect.bottom())], Stroke::new(1.0, th.line));
        let ty = rect.bottom() - TIME_H;
        p.line_segment([pos2(rect.left(), ty + 0.5), pos2(rect.right(), ty + 0.5)], Stroke::new(1.0, th.line));
        let mut last_x = f32::MIN;
        for (x, txt, strong) in &tlabels {
            if *x - last_x > 46.0 && *x < axis_x - 20.0 {
                p.text(pos2(*x, ty + TIME_H / 2.0), Align2::CENTER_CENTER, txt, small(), if *strong { th.text } else { th.dim });
                last_x = *x;
            }
        }

        // 現在値
        let last = bars[n - 1];
        let last_col = if last.c >= last.o { th.up } else { th.down };
        let ly = ym.y(last.c);
        if ly > main.top() && ly < main.bottom() {
            let mut d = Vec::new();
            dashed(&mut d, pos2(main.left(), ly), pos2(main.right(), ly), Stroke::new(1.0, last_col.gamma_multiply(0.7)));
            mp.extend(d);
        }
        let ly_c = fit(ly, main.top() + 8.0, main.bottom() - 8.0);
        tag(&p, pos2(rect.right(), ly_c), &fmt_price(last.c), last_col, Color32::WHITE);
        // 値段の札と残り時間が使う高さ。目盛りの数字は、ここにかかるものを出さない
        let mut taken = (ly_c - 14.0, ly_c + 14.0);
        let stale = feed.and_then(|f| f.stale.as_ref().map(|e| (e.clone(), f.updated_ms))).filter(|_| cx.replay_end.is_none());
        let live = cx.replay_end.is_none() && stale.is_none() && matches!(feed.map(|f| &f.status), Some(Status::Live | Status::Polling));
        if live {
            let rem = (raw[n - 1].t + tf_ms - cx.now_ms) / 1000;
            if rem > 0 && rem < tf_ms / 1000 + 1 {
                let s = if rem >= 86_400 { format!("{}d {}h", rem / 86_400, rem % 86_400 / 3600) } else if rem >= 3600 { format!("{}:{:02}:{:02}", rem / 3600, rem % 3600 / 60, rem % 60) } else { format!("{:02}:{:02}", rem / 60, rem % 60) };
                // 値段の札の下(入らなければ上)に
                let y = if ly_c + 24.0 > main.bottom() { ly_c - 16.0 } else { ly_c + 16.0 };
                taken = (taken.0.min(y - 13.0), taken.1.max(y + 13.0));
                p.text(pos2(axis_x + 6.0, y), Align2::LEFT_CENTER, s, mono(), th.dim);
            }
        }

        for v in &yt {
            let y = ym.y(*v);
            if y < taken.0 || y > taken.1 {
                let txt = fmt_axis(*v, span);
                p.text(pos2(axis_x + 6.0, y), Align2::LEFT_CENTER, &txt, axis_font(&txt), th.dim);
            }
        }

        // ── データの始まりと、粗さが変わる境目 ──
        if let Some(f) = feed.filter(|_| cx.replay_end.is_none()) {
            let bw = self.bw;
            let note = |idx: f64, txt: &str| {
                let x = xm.x(idx) - bw * 0.5;
                if x > main.left() + 2.0 && x < main.right() - 2.0 {
                    p.extend(Shape::dashed_line(&[pos2(x, main.top()), pos2(x, main.bottom())], Stroke::new(1.0, th.dim), 4.0, 4.0));
                    let g = p.layout_no_wrap(txt.to_string(), small(), th.dim);
                    // 線の左に空きがあれば左へ、なければ右へ書く
                    let left = x - 6.0 - g.size().x;
                    let pos = pos2(if left >= main.left() + 2.0 { left } else { fit(x + 6.0, main.left() + 2.0, main.right() - g.size().x - 4.0) }, main.bottom() - g.size().y - 6.0);
                    p.rect_filled(Rect::from_min_size(pos - vec2(3.0, 1.0), g.size() + vec2(6.0, 2.0)), 2.0, th.bg);
                    p.galley(pos, g, th.dim);
                }
            };
            if f.loading_more {
                note(0.0, t("過去を読み込み中…", "Loading older bars…"));
            } else if f.capped {
                note(0.0, t("細かい足は直近1か月だけ取っています(設定 → データ で過去も取れます)", "Fine timeframes keep only the last month (Settings → Data to fetch all)"));
            } else if f.no_more {
                note(0.0, t("データの始まり(これより前はデータ元にありません)", "Start of data (nothing older at the source)"));
            }
            if let Some(tm) = f.coarse_before {
                let k = bars.partition_point(|b| b.t < tm);
                if k > 0 {
                    note(k as f64, t("ここより前は日足(データ元が時間足を出さない期間)", "Daily bars before this line (no intraday data at the source)"));
                }
            }
        }

        // ── 別枠の指標 ──
        let hover_idx = ptr.filter(|q| q.x < axis_x && rect.contains(*q)).map(|q| xm.idx(q.x).round()).filter(|k| *k >= 0.0).map(|k| (k as usize).min(n - 1));
        let cross_idx = hover_idx.or_else(|| cx.cross_in.map(|tm| time_to_idx(raw, tm, tf_ms).round()).filter(|k| *k >= 0.0 && (*k as usize) < n).map(|k| k as usize));
        let read_idx = cross_idx.unwrap_or(n - 1);
        let mut legend_rows: Vec<(u64, Pos2)> = Vec::new();
        let mut row_y = main.top() + 31.0;
        for ind in inds.iter() {
            let Some(c) = self.cache.get(&ind.uid) else { continue };
            if c.overlay || c.err.is_some() || !ind.shown(self.cfg.tf) {
                legend_rows.push((ind.uid, pos2(main.left() + 8.0, row_y)));
                row_y += 17.0;
            }
        }
        for (k, uid) in subs.iter().enumerate() {
            let r = Rect::from_min_max(pos2(rect.left(), main.bottom() + sub_h * k as f32), pos2(axis_x, main.bottom() + sub_h * (k + 1) as f32));
            p.line_segment([pos2(rect.left(), r.top() + 0.5), pos2(rect.right(), r.top() + 0.5)], Stroke::new(1.0, th.line));
            let Some(c) = self.cache.get(uid) else { continue };
            let (mut lo, mut hi) = (f64::MAX, f64::MIN);
            for (_, pl) in c.out.plots.iter().enumerate().filter(|(k, _)| !c.hidden(*k)) {
                for i in i_lo..=i_hi {
                    let j = i as i64 - pl.offset as i64;
                    if j >= 0 && (j as usize) < pl.values.len() {
                        let v = pl.values[j as usize];
                        if v.is_finite() && v.abs() < 1e200 {
                            lo = lo.min(v);
                            hi = hi.max(v);
                        }
                    }
                }
                if pl.kind == PlotKind::Histogram {
                    lo = lo.min(0.0);
                    hi = hi.max(0.0);
                }
            }
            for (v, _) in &c.out.hlines {
                lo = lo.min(*v);
                hi = hi.max(*v);
            }
            // 出来高の無い指数など、全部 0 のときは、目盛りは 0 だけにする
            let zero = lo == 0.0 && hi == 0.0;
            let (lo, hi) = spread_flat(lo, hi);
            let pad = (hi - lo) * 0.1;
            let sm = YMap { top: r.top() + 4.0, bot: r.bottom() - 3.0, lo: lo - pad, hi: hi + pad, log: false };
            let sp = p.with_clip_rect(r);
            for (x, _, _) in &tlabels {
                sh.push(Shape::line_segment([pos2(*x, r.top()), pos2(*x, r.bottom())], grid));
            }
            paint_under(&mut sh, &c.out, &xm, &sm, i_lo, i_hi, r);
            for (v, col) in &c.out.hlines {
                dashed(&mut sh, pos2(r.left(), sm.y(*v)), pos2(r.right(), sm.y(*v)), Stroke::new(1.0, c32(*col)));
            }
            paint_plots(&mut sh, c, &xm, &sm, i_lo, i_hi, n, self.bw, Some(sm.y(0.0)), th.bg);
            sp.extend(sh.drain(..));
            let st = nice_step((sm.hi - sm.lo) / (r.height() as f64 / 30.0).max(1.0));
            let mut v = (sm.lo / st).ceil() * st;
            // 値がどうであっても、ここで止まらなくなることがないよう回数を区切る
            for _ in 0..40 {
                if !(v <= sm.hi) || (zero && v > st * 0.5) {
                    break;
                }
                let y = sm.y(v);
                if y > r.top() + 8.0 && y < r.bottom() - 6.0 {
                    let txt = fmt_axis(v, sm.hi - sm.lo);
                    p.text(pos2(axis_x + 6.0, y), Align2::LEFT_CENTER, &txt, axis_font(&txt), th.dim);
                }
                v += st;
            }
            if let Some(q) = ptr.filter(|q| r.contains(*q)) {
                tag(&p, pos2(rect.right(), q.y), &fmt_axis(sm.inv(q.y), sm.hi - sm.lo), th.raised, th.text);
            }
            legend_rows.push((*uid, pos2(r.left() + 8.0, r.top() + 11.0)));
        }

        // ── 十字線 ──
        if let Some(k) = cross_idx {
            let x = xm.x(k as f64).round() + 0.5;
            let cs = Stroke::new(1.0, th.dim.gamma_multiply(0.8));
            let mut d = Vec::new();
            dashed(&mut d, pos2(x, rect.top()), pos2(x, ty), cs);
            if let Some(q) = ptr.filter(|q| q.x < axis_x && q.y < ty && rect.contains(*q)) {
                dashed(&mut d, pos2(rect.left(), q.y), pos2(axis_x, q.y), cs);
                if main.contains(q) {
                    tag(&p, pos2(rect.right(), q.y), &fmt_price(ym.inv(q.y)), th.raised, th.text);
                }
            }
            p.extend(d);
            let label = if tf_ms >= 86_400_000 {
                let dt = day_of(bars[k].t);
                format!("{}/{:02}/{:02}", dt.year, dt.month, dt.day)
            } else {
                timefmt::fmt_full(bars[k].t, cx.tz_min)
            };
            let g = p.layout_no_wrap(label, mono(), th.text);
            let w = g.size().x + 10.0;
            let lx = fit(x - w / 2.0, rect.left(), axis_x - w);
            p.rect_filled(Rect::from_min_size(pos2(lx, ty + 2.0), vec2(w, TIME_H - 4.0)), 1.0, th.raised);
            p.galley(pos2(lx + 5.0, ty + TIME_H / 2.0 - g.size().y / 2.0), g, th.text);
            if hover_idx.is_some() {
                *cx.cross_out = Some(raw[k].t);
            }
        }

        // ── 凡例 ──
        let b = bars[read_idx];
        let prev_c = if read_idx > 0 { bars[read_idx - 1].c } else { b.o };
        let chg = 100.0 * (b.c - prev_c) / prev_c;
        let col = if b.c >= b.o { th.up } else { th.down };
        let mut x = main.left() + 8.0;
        let y0 = main.top() + 6.0;
        // 文字の後ろに薄く背景色を敷いて、足と重なっても読めるようにする
        let veil = p.add(Shape::Noop);
        let under = |r: Rect| Shape::rect_filled(r, 2.0, th.bg.gamma_multiply(0.78));
        let head = p.text(pos2(x, y0), Align2::LEFT_TOP, data::display(&sym), FontId::proportional(14.0), th.text);
        x = head.right() + 6.0;
        let (dot, st_txt) = match feed.map(|f| &f.status) {
            Some(Status::Live) => (th.accent, t("リアルタイム", "live")),
            Some(Status::Polling) if data::source(&self.cfg.symbol) == "MT5" => (th.accent, "MT5"),
            Some(Status::Polling) => (th.dim, t("15秒更新", "15s")),
            Some(Status::Static) => (th.dim, "CSV"),
            _ => (th.dim, t("接続中", "…")),
        };
        let (dot, st_txt, st_col) = match (&stale, cx.replay_end) {
            // 止まっている値段を、動いているように見せない
            (Some((_, at)), _) if *at > 0 => {
                let d = timefmt::to_datetime(*at, cx.tz_min);
                let today = timefmt::to_datetime(cx.now_ms, cx.tz_min);
                let when = if (d.year, d.month, d.day) == (today.year, today.month, today.day) { format!("{:02}:{:02}", d.hour, d.min) } else { format!("{}/{} {:02}:{:02}", d.month, d.day, d.hour, d.min) };
                (th.up, format!("{} {when}", t("更新が止まっています 最後は", "not updating, last")), th.up)
            }
            (Some((e, _)), _) => (th.up, e.clone(), th.up),
            (None, Some(_)) => (th.dim, t("リプレイ", "replay").to_string(), th.dim),
            _ => (dot, st_txt.to_string(), th.dim),
        };
        let r2 = p.text(pos2(x, y0 + 2.5), Align2::LEFT_TOP, format!("{} · {}", self.cfg.tf.label(), st_txt), small(), st_col);
        if let Some((e, _)) = &stale {
            if ptr.is_some_and(|q| r2.expand(3.0).contains(q)) {
                let g = p.layout_no_wrap(e.clone(), small(), th.text);
                let at = r2.left_bottom() + vec2(0.0, 5.0);
                p.rect_filled(Rect::from_min_size(at, g.size()).expand(4.0), 2.0, th.raised);
                p.galley(at, g, th.text);
            }
        }
        p.circle_filled(pos2(r2.right() + 7.0, y0 + 9.0), 2.5, dot);
        x = r2.right() + 18.0;
        // 目盛りや右上のつまみにかからないところまで、入る分だけ出す
        let edge = main.right() - 8.0;
        let width = |s: &str, f: FontId| p.layout_no_wrap(s.to_string(), f, col).size().x;
        let ohlc = [b.o, b.h, b.l, b.c].map(fmt_price);
        let full: f32 = ohlc.iter().map(|s| width(s, mono()) + width(t("始", "O"), small()) + 11.0).sum();
        if x + full < edge {
            for (k, v) in [t("始", "O"), t("高", "H"), t("安", "L"), t("終", "C")].into_iter().zip(&ohlc) {
                let a = p.text(pos2(x, y0 + 2.5), Align2::LEFT_TOP, k, small(), th.dim);
                let bb = p.text(pos2(a.right() + 3.0, y0 + 2.5), Align2::LEFT_TOP, v, mono(), col);
                x = bb.right() + 8.0;
            }
        }
        let pct = format!("{chg:+.2}%");
        if x + width(&pct, mono()) < edge {
            x = p.text(pos2(x, y0 + 2.5), Align2::LEFT_TOP, pct, mono(), col).right() + 4.0;
        }
        p.set(veil, under(Rect::from_min_max(pos2(main.left() + 4.0, y0 - 1.0), pos2(x.min(main.right() - 2.0), y0 + 18.0))));
        if !cmp_legend.is_empty() {
            let i0 = i_lo.min(n - 1);
            let own = 100.0 * (bars[i_hi].c / raw[i0].c - 1.0);
            let mut x = p.text(pos2(main.left() + 8.0, row_y), Align2::LEFT_CENTER, t("比較(表示範囲の騰落)", "Compare (change in view)"), small(), th.dim).right() + 8.0;
            x = p.text(pos2(x, row_y), Align2::LEFT_CENTER, format!("{} {own:+.2}%", data::display(&sym)), mono(), th.text).right() + 10.0;
            for (cs, col, pct) in &cmp_legend {
                let txt = match pct {
                    Some(v) => format!("{} {v:+.2}%", data::display(cs)),
                    None => format!("{} …", data::display(cs)),
                };
                x = p.text(pos2(x, row_y), Align2::LEFT_CENTER, txt, mono(), *col).right() + 10.0;
            }
        }
        if cx.hide_legend {
            legend_rows.clear();
        }
        for (uid, pos) in legend_rows {
            let Some(ind) = inds.iter().position(|i| i.uid == uid) else { continue };
            let Some(c) = self.cache.get(&uid) else { continue };
            let visible = inds[ind].shown(self.cfg.tf);
            let name_col = if c.err.is_some() { th.up } else if visible { th.text } else { th.dim };
            let veil = p.add(Shape::Noop);
            let nr = p.text(pos, Align2::LEFT_CENTER, &c.name, small(), name_col);
            let mut x = nr.right() + 8.0;
            if inds[ind].global && cx.multi {
                x = p.text(pos2(nr.right() + 4.0, pos.y), Align2::LEFT_CENTER, t("共通", "all"), FontId::proportional(10.0), th.dim).right() + 8.0;
            }
            if let Some(e) = &c.err {
                x = p.text(pos2(x, pos.y), Align2::LEFT_CENTER, e, small(), th.up).right() + 8.0;
            } else if visible {
                for (_, pl) in c.out.plots.iter().enumerate().filter(|(k, _)| !c.hidden(*k)).take(6) {
                    let j = read_idx as i64 - pl.offset as i64;
                    let v = if j >= 0 { pl.values.get(j as usize).copied().unwrap_or(f64::NAN) } else { f64::NAN };
                    let pc = pl.colors.as_ref().and_then(|cs| cs.get(j.max(0) as usize)).copied().unwrap_or(pl.color);
                    if matches!(pl.kind, PlotKind::MarkAbove | PlotKind::MarkBelow) {
                        continue;
                    }
                    x = p.text(pos2(x, pos.y), Align2::LEFT_CENTER, if c.overlay { fmt_price(v) } else { fmt_compact(v) }, mono(), ink([pc[0], pc[1], pc[2], 255], th.bg, TEXT_MIN)).right() + 7.0;
                }
            }
            p.set(veil, under(Rect::from_min_max(pos2(pos.x - 4.0, pos.y - 8.0), pos2(x.min(main.right() - 2.0), pos.y + 8.0))));
            // 目・歯車・× は、マウスなら重ねたとき、指なら行を押したときに出す。画面の右にはみ出すなら内側へ寄せる
            let open = self.legend_open == Some(uid);
            let step = if open { 30.0 } else { 18.0 };
            let x = x.min(axis_x - 3.0 * step - 4.0);
            let row = Rect::from_min_max(pos2(pos.x - 4.0, pos.y - 8.5), pos2(x + 3.0 * step + 4.0, pos.y + 8.5));
            let label = Rect::from_min_max(row.min, pos2(x, row.max.y));
            if resp.clicked() && press.is_some_and(|q| label.contains(q)) {
                self.legend_open = if open { None } else { Some(uid) };
            }
            // アイコンに乗るとチャート自体は「乗っていない」ことになるので、行の中にあるかどうかで見る
            if open || ui.rect_contains_pointer(row) {
                if open {
                    p.rect_filled(Rect::from_min_size(pos2(x, pos.y - 12.0), vec2(3.0 * step, 24.0)), 3.0, th.panel);
                }
                for k in 0..3usize {
                    let br = if open { Rect::from_min_size(pos2(x + k as f32 * step, pos.y - 13.0), vec2(step, 26.0)) } else { Rect::from_min_size(pos2(x + k as f32 * step, pos.y - 8.0), vec2(16.0, 16.0)) };
                    let r = ui.interact(br, id.with(("lg", uid, k)), Sense::click());
                    if r.hovered() {
                        p.rect_filled(br, 2.0, th.raised);
                    }
                    draw_icon(&p, br, k as u8, if r.hovered() { th.text } else { th.dim });
                    if r.clicked() {
                        match k {
                            0 => {
                                inds[ind].visible = !visible;
                                if !visible {
                                    inds[ind].hide_tf.retain(|t| *t != self.cfg.tf);
                                }
                            }
                            1 => out.settings = Some(uid),
                            _ => {
                                inds.remove(ind);
                                break;
                            }
                        }
                    }
                }
            }
        }

        // 右クリックメニュー
        let ctx_price = self.ctx_price;
        resp.context_menu(|ui| {
            ui.set_min_width(210.0);
            let ctx_price = round_to(ctx_price, span);
            if ui.button(format!("{}  {}", t("ここにアラート", "Add alert at"), fmt_price(ctx_price))).clicked() {
                // リプレイ中や平均足では、画面の最後の足といまの値段が違う。鳴らすのはいまの値段なので、そちらで向きを決める
                let cond = if ctx_price >= all.last().map_or(last.c, |b| b.c) { AlertCond::Above } else { AlertCond::Below };
                cx.alerts.push(Alert { symbol: sym.clone(), price: ctx_price, cond, active: true, fired_at: None, last: None, id: crate::rand_id() });
                ui.close();
            }
            if ui.button(format!("{}  {}", t("ここに水平線", "Horizontal line at"), fmt_price(ctx_price))).clicked() {
                cx.drawings.entry(sym.clone()).or_default().push(Drawing::new(cx.presets, cx.draw_color, self.cfg.tf, Tool::HLine, vec![(last.t, ctx_price)], String::new()));
                ui.close();
            }
            if cx.can_replay && ui.button(t("ここからリプレイを始める", "Start replay from here")).clicked() {
                out.replay_from = Some(self.ctx_time);
                ui.close();
            }
            if !cx.pop && ui.button(t("別ウィンドウで開く(別のモニターへ)", "Open in a new window (other monitor)")).clicked() {
                out.pop_out = true;
                ui.close();
            }
            if ui.checkbox(&mut self.cfg.vp, t("価格帯別出来高", "Volume profile")).changed() {
                ui.close();
            }
            ui.separator();
            if ui.button(t("表示位置を元に戻す", "Reset view")).clicked() {
                self.reset_view();
                ui.close();
            }
            if ui.checkbox(&mut self.cfg.log, t("対数目盛", "Log scale")).changed() {
                self.y_manual = None;
                ui.close();
            }
            ui.separator();
            if sel_here.is_some() && ui.button(t("選択中の描画の設定(色・時間足)", "Drawing settings (colors, timeframes)")).clicked() {
                out.draw_settings = true;
                ui.close();
            }
            if sel_here.is_some() && ui.button(t("選択中の描画を消す", "Delete selected drawing")).clicked() {
                if let (Some(k), Some(list)) = (sel_here, cx.drawings.get_mut(&sym)) {
                    if k < list.len() {
                        list.remove(k);
                    }
                }
                *cx.selected = None;
                ui.close();
            }
            if ui.button(t("この銘柄の描画をすべて消す", "Remove all drawings")).clicked() {
                cx.drawings.remove(&sym);
                *cx.selected = None;
                ui.close();
            }
        });

        self.frame(&p, rect, cx);
        self.ha.1 = ha_store;
        out
    }

    fn frame(&self, p: &egui::Painter, rect: Rect, cx: &Cx) {
        if cx.multi {
            let col = if cx.active { cx.th.accent } else { cx.th.line };
            p.rect_stroke(rect, 0.0, Stroke::new(1.0, col), StrokeKind::Inside);
        }
    }
}

/// 背景色と、2本の線の間の塗り
fn paint_under(sh: &mut Vec<Shape>, out: &IndicatorOutput, xm: &XMap, ym: &YMap, i_lo: usize, i_hi: usize, area: Rect) {
    if let Some(bg) = &out.bg {
        let w = xm.bw.max(1.0);
        for i in i_lo..=i_hi.min(bg.len().saturating_sub(1)) {
            if bg.get(i).is_some_and(|c| c[3] > 0) {
                let x = xm.x(i as f64);
                sh.push(Shape::rect_filled(Rect::from_min_max(pos2(x - w / 2.0, area.top()), pos2(x + w / 2.0, area.bottom())), 0.0, c32(bg[i])));
            }
        }
    }
    for (a, b, col) in &out.fills {
        let (Some(pa), Some(pb)) = (out.plots.get(*a), out.plots.get(*b)) else { continue };
        let mut mesh = egui::Mesh::default();
        let c = c32(*col);
        let mut run = 0u32;
        let off = pa.offset as i64;
        let (lo, hi) = (i_lo as i64 - off.max(0) - 1, i_hi as i64 - off.min(0) + 1);
        for j in lo.max(0)..=hi {
            let (va, vb) = (pa.values.get(j as usize).copied().unwrap_or(f64::NAN), pb.values.get(j as usize).copied().unwrap_or(f64::NAN));
            if !va.is_finite() || !vb.is_finite() {
                run = 0;
                continue;
            }
            let x = xm.x((j + off) as f64);
            let base = mesh.vertices.len() as u32;
            mesh.colored_vertex(pos2(x, ym.y(va)), c);
            mesh.colored_vertex(pos2(x, ym.y(vb)), c);
            if run > 0 {
                mesh.add_triangle(base - 2, base - 1, base);
                mesh.add_triangle(base - 1, base, base + 1);
            }
            run += 1;
        }
        if !mesh.indices.is_empty() {
            sh.push(Shape::mesh(mesh));
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_plots(sh: &mut Vec<Shape>, c: &Cached, xm: &XMap, ym: &YMap, i_lo: usize, i_hi: usize, n: usize, bw: f32, zero_y: Option<f32>, back: Color32) {
    for (k, pl) in c.out.plots.iter().enumerate().filter(|(k, _)| !c.hidden(*k)) {
        let dash = c.looks.get(k).map(|l| l.dash).unwrap_or_default();
        paint_plot(sh, pl, dash, xm, ym, i_lo, i_hi, n, bw, zero_y, back);
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_plot(sh: &mut Vec<Shape>, pl: &Plot, dash: Dash, xm: &XMap, ym: &YMap, i_lo: usize, i_hi: usize, n: usize, bw: f32, zero_y: Option<f32>, back: Color32) {
    let off = pl.offset as i64;
    let lo = (i_lo as i64 - off - 1).max(0);
    let hi = (i_hi as i64 - off + 1).min(pl.values.len() as i64 - 1).min(n as i64 + 400);
    if hi < lo {
        return;
    }
    let col_at = |j: i64| ink(pl.colors.as_ref().and_then(|c| c.get(j as usize)).copied().unwrap_or(pl.color), back, LINE_MIN);
    let line = ink(pl.color, back, LINE_MIN);
    let stride = ((0.6 / bw).ceil() as i64).max(1);
    let area = Rect::from_min_max(pos2(xm.right - 20_000.0, ym.top - 8.0), pos2(xm.right, ym.bot + 8.0));
    let path = |sh: &mut Vec<Shape>, pts: Vec<Pos2>, c: Color32| {
        if dash == Dash::Solid {
            sh.push(Shape::line(pts, Stroke::new(pl.width, c)));
        } else {
            let segs: Vec<[Pos2; 2]> = pts.windows(2).map(|w| [w[0], w[1]]).collect();
            stroke_segs(sh, &segs, Stroke::new(pl.width, c), dash, area);
        }
    };
    match pl.kind {
        PlotKind::Line => {
            if pl.colors.is_some() {
                // 同じ色が続く所は、1本の線としてつなぐ
                let mut segs: Vec<[Pos2; 2]> = Vec::new();
                let mut seg_col = Color32::TRANSPARENT;
                let mut prev: Option<Pos2> = None;
                let mut j = lo;
                while j <= hi {
                    let v = pl.values[j as usize];
                    let cur = v.is_finite().then(|| pos2(xm.x((j + off) as f64), ym.y(v)));
                    if let (Some(a), Some(b)) = (prev, cur) {
                        let c = col_at(j);
                        if c != seg_col {
                            stroke_segs(sh, &segs, Stroke::new(pl.width, seg_col), dash, area);
                            segs.clear();
                            seg_col = c;
                        }
                        if c.a() > 0 {
                            segs.push([a, b]);
                        }
                    }
                    prev = cur;
                    j += stride;
                }
                stroke_segs(sh, &segs, Stroke::new(pl.width, seg_col), dash, area);
            } else {
                let mut pts: Vec<Pos2> = Vec::new();
                let mut j = lo;
                while j <= hi {
                    let v = pl.values[j as usize];
                    if v.is_finite() {
                        pts.push(pos2(xm.x((j + off) as f64), ym.y(v)));
                    } else if pts.len() > 1 {
                        path(sh, std::mem::take(&mut pts), line);
                    } else {
                        pts.clear();
                    }
                    j += stride;
                }
                if pts.len() > 1 {
                    path(sh, pts, line);
                }
            }
        }
        PlotKind::Histogram => {
            let zy = zero_y.unwrap_or(ym.bot);
            let w = (bw * 0.7).floor().max(1.0);
            let mut j = lo;
            while j <= hi {
                let v = pl.values[j as usize];
                if v.is_finite() {
                    let (x, y) = (xm.x((j + off) as f64).round(), ym.y(v));
                    sh.push(Shape::rect_filled(Rect::from_min_max(pos2(x - w / 2.0, y.min(zy)), pos2(x + w / 2.0, y.max(zy).max(y.min(zy) + 1.0))), 0.0, col_at(j)));
                }
                j += stride;
            }
        }
        PlotKind::Dots | PlotKind::MarkAbove | PlotKind::MarkBelow => {
            for j in lo..=hi {
                let v = pl.values[j as usize];
                if !v.is_finite() {
                    continue;
                }
                let (x, y) = (xm.x((j + off) as f64), ym.y(v));
                match pl.kind {
                    PlotKind::Dots => sh.push(Shape::circle_filled(pos2(x, y), (bw * 0.18).clamp(1.2, 2.6), col_at(j))),
                    PlotKind::MarkAbove => sh.push(Shape::convex_polygon(vec![pos2(x - 4.0, y - 13.0), pos2(x + 4.0, y - 13.0), pos2(x, y - 6.0)], col_at(j), Stroke::NONE)),
                    _ => sh.push(Shape::convex_polygon(vec![pos2(x, y + 6.0), pos2(x + 4.0, y + 13.0), pos2(x - 4.0, y + 13.0)], col_at(j), Stroke::NONE)),
                }
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_drawing(p: &egui::Painter, d: &Drawing, sp: &[Pos2], main: Rect, ym: &YMap, th: &Theme, selected: bool, bars: &[Bar], tf_ms: i64, sizer: Option<&Sizer>) {
    if sp.is_empty() {
        return;
    }
    // 背景を付けた文字は、その背景の上で読める色にする
    let back = d.look.fill.filter(|c| d.kind == Tool::Text && c[3] > 127).map(|c| c32([c[0], c[1], c[2], 255])).unwrap_or(th.bg);
    let col = ink(d.color, back, LINE_MIN);
    let stroke = Stroke::new(if selected { d.width + 0.8 } else { d.width }, col);
    let soft = d.look.fill.map(c32).unwrap_or(col.gamma_multiply(0.14));
    match d.kind {
        Tool::Rect if sp.len() > 1 => {
            p.rect_filled(Rect::from_two_pos(sp[0], sp[1]), 0.0, soft);
        }
        Tool::Ellipse if sp.len() > 1 && d.look.fill.is_some() => {
            p.add(Shape::convex_polygon(geom(d, sp, main, ym).iter().map(|s| s[0]).collect(), soft, Stroke::NONE));
        }
        Tool::Fib if sp.len() > 1 && d.look.fill.is_some_and(|c| c[3] > 0) => {
            // 段と段のあいだを、上の段の色で塗る(濃さは塗りの色に合わせる)
            let g = geom(d, sp, main, ym);
            for (k, (_, c)) in d.look.shown_levels().iter().enumerate().skip(1) {
                let band = c.map(|c| c32([c[0], c[1], c[2], soft.a()])).unwrap_or(soft);
                p.rect_filled(Rect::from_two_pos(g[k - 1][0], g[k][1]), 0.0, band);
            }
        }
        Tool::Xabcd if sp.len() > 2 => {
            // 2つの三角(XAB と BCD)を薄く塗り、点の名前と比率を書く
            p.add(Shape::convex_polygon(vec![sp[0], sp[1], sp[2]], soft, Stroke::NONE));
            if sp.len() > 4 {
                p.add(Shape::convex_polygon(vec![sp[2], sp[3], sp[4]], soft, Stroke::NONE));
            }
        }
        Tool::Channel if sp.len() > 2 => {
            let q = sp[2] + (sp[1] - sp[0]);
            p.add(Shape::convex_polygon(vec![sp[0], sp[1], q, sp[2]], soft, Stroke::NONE));
        }
        Tool::Measure if sp.len() > 1 => {
            let (a, b) = (d.pts[0], d.pts[1]);
            let up = b.1 >= a.1;
            let c = if up { d.look.win.map(c32).unwrap_or(th.up) } else { d.look.lose.map(c32).unwrap_or(th.down) };
            let r = Rect::from_two_pos(sp[0], sp[1]);
            p.rect_filled(r, 0.0, c.gamma_multiply(0.16));
            let nb = (time_to_idx(bars, b.0, tf_ms) - time_to_idx(bars, a.0, tf_ms)).round() as i64;
            let mins = (b.0 - a.0).abs() / 60_000;
            let dur = if mins >= 2880 { format!("{}d", mins / 1440) } else if mins >= 120 { format!("{}h", mins / 60) } else { format!("{mins}m") };
            let txt = format!("{}  ({:+.2}%)   {} {}  {}", fmt_price(b.1 - a.1), 100.0 * (b.1 - a.1) / a.1, nb.abs(), t("本", "bars"), dur);
            let g = p.layout_no_wrap(txt, small(), Color32::WHITE);
            let pos = pos2(r.center().x - g.size().x / 2.0, fit(if up { r.top() - 22.0 } else { r.bottom() + 5.0 }, main.top() + 2.0, main.bottom() - 20.0));
            p.rect_filled(Rect::from_min_size(pos - vec2(5.0, 2.0), g.size() + vec2(10.0, 4.0)), 2.0, c);
            p.galley(pos, g, Color32::WHITE);
            p.line_segment([sp[0], sp[1]], Stroke::new(1.0, c));
            return;
        }
        Tool::Position if sp.len() > 1 => {
            let (e, tg) = (d.pts[0].1, d.pts[1].1);
            let st = d.pts.get(2).map(|q| q.1).unwrap_or(e - (tg - e) / 2.0);
            let (x0, x1) = (sp[0].x.min(sp[1].x), sp[0].x.max(sp[1].x));
            let (ye, yt, ys) = (ym.y(e), ym.y(tg), ym.y(st));
            let (win, lose) = (c32(d.look.win.unwrap_or(POS_WIN)), c32(d.look.lose.unwrap_or(POS_LOSE)));
            p.rect_filled(Rect::from_two_pos(pos2(x0, ye), pos2(x1, yt)), 0.0, win.gamma_multiply(0.24));
            p.rect_filled(Rect::from_two_pos(pos2(x0, ye), pos2(x1, ys)), 0.0, lose.gamma_multiply(0.24));
            p.line_segment([pos2(x0, ye), pos2(x1, ye)], Stroke::new(1.2, th.text));
            let rr = if (e - st).abs() > 0.0 { (tg - e).abs() / (e - st).abs() } else { 0.0 };
            let side = if tg >= e { t("買い", "Long") } else { t("売り", "Short") };
            let lab = |y: f32, above: bool, txt: String, bg: Color32| {
                let g = p.layout_no_wrap(txt, small(), Color32::WHITE);
                // 右にはみ出すなら、左へずらして全部見せる(画面の外にある描画は、そのまま)
                let x = if x0 < main.right() { (x0 + 4.0).min(main.right() - g.size().x - 6.0).max(x0.min(main.left() + 6.0)) } else { x0 + 4.0 };
                let pos = pos2(x, if above { y - g.size().y - 5.0 } else { y + 4.0 });
                p.rect_filled(Rect::from_min_size(pos - vec2(4.0, 1.0), g.size() + vec2(8.0, 3.0)), 2.0, bg);
                p.galley(pos, g, Color32::WHITE);
            };
            let pips = |v: f64| sizer.map(|s| s.pips(v)).unwrap_or_default();
            lab(yt, yt < ye, format!("{} {}  ({:+.2}%){}", t("利確", "Target"), fmt_price(tg), 100.0 * (tg - e) / e, pips(tg - e)), win);
            lab(ys, ys < ye, format!("{} {}  ({:+.2}%){}", t("損切り", "Stop"), fmt_price(st), 100.0 * (st - e) / e, pips(st - e)), lose);
            p.text(pos2(x1 - 4.0, ye - 3.0), Align2::RIGHT_BOTTOM, format!("{side} {}   {} {rr:.2}", fmt_price(e), t("損益比", "R/R")), small(), th.text);
            // ロット数は、損切りの側に書く(損切りが上なら建値の文字のさらに上、下なら建値の線の下)
            if let Some(s) = sizer.and_then(|s| s.lots(e, st)) {
                let (y, al) = if ys < ye { (ye - 18.0, Align2::RIGHT_BOTTOM) } else { (ye + 3.0, Align2::RIGHT_TOP) };
                p.text(pos2(x1 - 4.0, y), al, s, small(), th.text);
            }
            if selected {
                for q in sp {
                    p.circle_filled(*q, 4.5, th.bg);
                    p.circle_stroke(*q, 4.5, Stroke::new(1.5, th.text));
                }
            }
            return;
        }
        Tool::Text => {
            let g = p.layout_no_wrap(d.text.clone(), FontId::proportional(d.text_size()), col);
            let at = sp[0] - vec2(0.0, g.size().y);
            if let Some(c) = d.look.fill.filter(|c| c[3] > 0) {
                p.rect_filled(Rect::from_min_size(at, g.size()).expand2(vec2(5.0, 2.0)), 2.0, c32(c));
            }
            p.galley(at, g, col);
            if selected {
                for s in geom(d, sp, main, ym) {
                    p.line_segment(s, Stroke::new(1.0, col.gamma_multiply(0.5)));
                }
            }
            return;
        }
        _ => {}
    }
    let segs = geom(d, sp, main, ym);
    let mut sh = Vec::new();
    let levels = if d.kind == Tool::Fib { d.look.shown_levels() } else { Vec::new() };
    let level_col = |c: &Option<[u8; 4]>| c.map(|c| ink(c, th.bg, LINE_MIN)).unwrap_or(col);
    if d.kind == Tool::Fib {
        for (s, (_, c)) in segs.iter().zip(&levels) {
            stroke_segs(&mut sh, &[*s], Stroke::new(stroke.width, level_col(c)), d.look.dash, main);
        }
    } else if d.kind == Tool::Arrow && segs.len() > 1 {
        // 矢じりは刻まない
        stroke_segs(&mut sh, &segs[..1], stroke, d.look.dash, main);
        stroke_segs(&mut sh, &segs[1..], stroke, Dash::Solid, main);
    } else {
        stroke_segs(&mut sh, &segs, stroke, d.look.dash, main);
    }
    p.extend(sh);
    let label = FontId { size: if d.look.size > 0.0 { d.look.size } else { small().size }, ..small() };
    match d.kind {
        Tool::HLine if !d.look.no_label => {
            p.text(pos2(main.right() - 6.0, sp[0].y - 3.0), Align2::RIGHT_BOTTOM, fmt_price(d.pts[0].1), label, col);
        }
        Tool::Xabcd => {
            let pr: Vec<f64> = d.pts.iter().map(|q| q.1).collect();
            for (k, q) in sp.iter().enumerate().take(5) {
                // 山の点は上に、谷の点は下に名前を書く
                let other = if k > 0 { pr[k - 1] } else { pr.get(1).copied().unwrap_or(pr[0]) };
                let above = pr[k] >= other;
                p.text(*q + vec2(0.0, if above { -6.0 } else { 6.0 }), if above { Align2::CENTER_BOTTOM } else { Align2::CENTER_TOP }, ["X", "A", "B", "C", "D"][k], FontId::proportional(12.5), col);
            }
            // (線を結ぶ2点, 比率の分子の区間, 分母の区間)
            for (a, b, num, den) in [(0usize, 2usize, (1usize, 2usize), (0usize, 1usize)), (1, 3, (2, 3), (1, 2)), (2, 4, (3, 4), (2, 3)), (0, 4, (1, 4), (0, 1))] {
                if sp.len() <= b || d.look.no_label {
                    continue;
                }
                let base = (pr[den.1] - pr[den.0]).abs();
                if base <= 0.0 {
                    continue;
                }
                let ratio = (pr[num.1] - pr[num.0]).abs() / base;
                p.extend(Shape::dashed_line(&[sp[a], sp[b]], Stroke::new(1.0, col.gamma_multiply(0.55)), 4.0, 4.0));
                let mid = sp[a] + (sp[b] - sp[a]) * 0.5;
                let g = p.layout_no_wrap(format!("{ratio:.3}"), small(), col);
                let pos = mid - g.size() / 2.0;
                p.rect_filled(Rect::from_min_size(pos - vec2(3.0, 1.0), g.size() + vec2(6.0, 2.0)), 2.0, th.bg);
                p.galley(pos, g, col);
            }
        }
        Tool::Fib if sp.len() > 1 => {
            let x0 = sp[0].x.min(sp[1].x);
            for (l, c) in levels.iter().filter(|_| !d.look.no_label) {
                let price = fib_price(d, *l);
                p.text(pos2(x0 + 4.0, ym.y(price) - 2.0), Align2::LEFT_BOTTOM, format!("{l}  {}", fmt_price(price)), label.clone(), level_col(c));
            }
            p.line_segment([sp[0], sp[1]], Stroke::new(1.0, col.gamma_multiply(0.4)));
        }
        _ => {}
    }
    if selected && d.kind != Tool::Brush {
        for q in sp {
            p.circle_filled(*q, 4.5, th.bg);
            p.circle_stroke(*q, 4.5, Stroke::new(1.5, col));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use data::Tf;

    #[test]
    fn dashes_stay_on_screen() {
        let area = Rect::from_min_max(pos2(0.0, 0.0), pos2(1000.0, 600.0));
        let st = Stroke::new(1.5, Color32::WHITE);
        let count = |segs: &[[Pos2; 2]], d: Dash| {
            let mut v = Vec::new();
            stroke_segs(&mut v, segs, st, d, area);
            v.len()
        };
        // 画面のはるか外まで伸びる線でも、刻むのは画面の中だけ
        let long = [[pos2(-6e6, 300.0), pos2(6e6, 301.0)]];
        assert_eq!(count(&long, Dash::Solid), 1);
        assert!((90..=102).contains(&count(&long, Dash::Dash)), "{}", count(&long, Dash::Dash));
        assert_eq!(count(&[[pos2(0.0, 900.0), pos2(1000.0, 900.0)]], Dash::Dot), 0);
        assert_eq!(count(&[[pos2(5.0, 5.0), pos2(5.0, 5.0)], [pos2(f32::NAN, 0.0), pos2(1.0, 1.0)]], Dash::Dot), 0);
        // 短い線をつないだものも、1本の線と同じように間があく
        let chain: Vec<[Pos2; 2]> = (0..300).map(|i| [pos2(i as f32, 10.0), pos2(i as f32 + 1.0, 10.0)]).collect();
        let drawn: f32 = { let mut v = Vec::new(); stroke_segs(&mut v, &chain, st, Dash::Dash, area); v.iter().map(|s| if let Shape::LineSegment { points, .. } = s { (points[1] - points[0]).length() } else { 0.0 }).sum() };
        assert!((170.0..=190.0).contains(&drawn), "{drawn}");
    }

    #[test]
    fn fib_levels_can_be_changed() {
        let mut d = Drawing::new(&Presets::new(), [255; 4], Tf::H1, Tool::Fib, vec![(0, 200.0), (1, 100.0)], String::new());
        let ym = YMap { top: 0.0, bot: 100.0, lo: 0.0, hi: 400.0, log: false };
        let main = Rect::from_min_max(pos2(0.0, 0.0), pos2(500.0, 100.0));
        let sp = [pos2(10.0, 50.0), pos2(60.0, 75.0)];
        let g = geom(&d, &sp, main, &ym);
        assert_eq!((g.len(), g[0][0].x, g[0][1].x), (7, 10.0, 500.0));
        assert_eq!((fib_price(&d, 0.0), fib_price(&d, 1.0), fib_price(&d, 1.618)), (100.0, 200.0, 261.8));
        d.look.levels = vec![Level { v: 0.5, on: true, color: None }, Level { v: 1.0, on: false, color: None }];
        d.look.short = true;
        let g = geom(&d, &sp, main, &ym);
        assert_eq!((g.len(), g[0][1].x), (1, 60.0));
    }

    #[test]
    fn indicator_looks_apply() {
        let bars: Vec<Bar> = (0..60).map(|i| bar(i * H, 100.0 + (i % 7) as f64)).collect();
        let mut ind = IndCfg::new(1, IndKind::Builtin("rsi".into()), vec![14.0, 0.0]);
        let (mut tool, mut pending, mut dr, mut sel, mut al, mut comp, mut out, mut gl) = (Tool::Cursor, vec![], HashMap::new(), None, vec![], HashMap::new(), None, vec![]);
        let (presets, feeds) = (Presets::new(), HashMap::new());
        let mut cx = Cx { th: Theme::new(crate::theme::ThemeKind::Sumi, true), tz_min: 0, tool: &mut tool, pending: &mut pending, drawings: &mut dr, selected: &mut sel, alerts: &mut al, scripts: &[], compiled: &mut comp, cross_in: None, cross_out: &mut out, magnet: false, now_ms: 0, active: true, multi: false, draw_color: [255; 4], presets: &presets, reveal: false, global: &mut gl, replay_end: None, pop: false, can_replay: false, feeds: &feeds, keep_tool: false, lock: false, hide_draw: false, hide_legend: false, sizer: None };
        let plain = Pane::compute(&ind, &bars, None, &mut cx, 0);
        assert_eq!((plain.levels.len(), plain.out.hlines.len()), (3, 3));
        slot(&mut ind.look.levels, 1).hide = true;
        slot(&mut ind.look.levels, 2).v = Some(25.0);
        *slot(&mut ind.look.plots, 0) = PlotLook { width: 4.0, dash: Dash::Dot, hide: false };
        let c = Pane::compute(&ind, &bars, None, &mut cx, 0);
        // 設定の窓には3本とも並び、チャートには消していない2本だけが出る
        assert_eq!((c.levels.len(), c.out.hlines.iter().map(|h| h.0).collect::<Vec<_>>()), (3, vec![70.0, 25.0]));
        assert_eq!((c.out.plots[0].width, c.hidden(0)), (4.0, false));
        // 上げ・下げの色は、その指標だけ変えられる
        let mut vol = IndCfg::new(2, IndKind::Builtin("volume".into()), vec![20.0]);
        vol.look.up = Some([1, 2, 3, 255]);
        let c = Pane::compute(&vol, &bars, None, &mut cx, 0);
        assert!(c.toned[0] && c.out.plots[0].colors.as_ref().unwrap().contains(&[1, 2, 3, 200]));
    }

    const H: i64 = 3_600_000;
    fn bar(t: i64, c: f64) -> Bar {
        Bar { t, o: c, h: c + 1.0, l: c - 1.0, c, v: 1.0, buy: None }
    }

    #[test]
    fn log_axis_always_has_labels() {
        for (lo, hi) in [(42_500.0f64, 48_500.0f64), (1.05, 1.09), (0.00001, 0.000012), (10.0, 9000.0), (100.0, 101.0)] {
            let ym = YMap { top: 0.0, bot: 500.0, lo: lo.ln(), hi: hi.ln(), log: true };
            let v = ticks(&ym);
            assert!(v.len() >= 3 && v.iter().all(|x| *x >= lo * 0.999 && *x <= hi * 1.001), "{lo}..{hi}: {v:?}");
        }
    }

    #[test]
    fn flat_panes_get_a_sane_scale() {
        assert_eq!((spread_flat(0.0, 0.0), spread_flat(f64::MAX, f64::MIN)), ((0.0, 1.0), (0.0, 1.0)));
        assert_eq!((spread_flat(50.0, 50.0), spread_flat(-2.0, 3.0)), ((49.5, 50.5), (-2.0, 3.0)));
        // とても小さい値でも、動いていればそのまま
        assert_eq!(spread_flat(1e-12, 3e-12), (1e-12, 3e-12));
    }

    #[test]
    fn axis_has_no_minus_zero() {
        assert_eq!(fmt_axis(-1e-12, 1000.0), "0");
        assert_eq!(fmt_axis(-0.001, 30.0), "0.0");
        assert_eq!(fmt_axis(0.0000123, 0.00001), "0.0000123");
    }

    #[test]
    fn replay_never_shows_the_future() {
        // 1時間足 0..8、4時間足はその全部を知っている
        let h1: Vec<Bar> = (0..8).map(|i| bar(i * H, 100.0 + i as f64)).collect();
        let h4 = sumi_core::aggregate_by(&h1, |t| Tf::H4.start(t));
        let mut feeds = HashMap::new();
        feeds.insert(("X".to_string(), Tf::H1), Feed::of(h1.clone()));
        // 6時(5時の足が閉じた時点)まで進めたところ: 2本目の4時間足は、4時と5時の足だけでできている
        let r = replay_bars(&h4, Tf::H4, 6 * H, "X", &feeds);
        assert_eq!((r.len(), r[1].h, r[1].c), (2, 106.0, 105.0));
        assert!(h4[1].h > r[1].h);
        // 細かい足が無ければ、閉じていない足は出さない
        assert_eq!(replay_bars(&h4, Tf::H4, 6 * H, "X", &HashMap::new()).len(), 1);
        // ちょうど閉じたところでは、全部そろう
        assert_eq!(replay_bars(&h4, Tf::H4, 8 * H, "X", &feeds), h4);
        assert_eq!(replay_bars(&h1, Tf::H1, 3 * H, "X", &feeds).len(), 3);
        assert!(replay_bars(&h4, Tf::H4, 0, "X", &feeds).is_empty());
    }

    #[test]
    fn higher_timeframe_values_wait_for_the_close() {
        let h1: Vec<Bar> = (0..10).map(|i| bar(i * H, i as f64)).collect();
        let (hi, at) = higher_bars(&h1, Tf::H4, &[]);
        assert_eq!((hi.len(), at.clone()), (3, vec![0, 0, 0, 0, 1, 1, 1, 1, 2, 2]));
        let mut o = IndicatorOutput { plots: vec![Plot::line("c", hi.iter().map(|b| b.c).collect(), [0; 4]).with_offset(1)], ..Default::default() };
        spread(&mut o, &at);
        let v = &o.plots[0].values;
        assert!(v[0].is_nan() && v[2].is_nan());
        // 4時間足が閉じる3時の足で 3 になり、次が閉じるまでそのまま。最新の足は途中の値
        assert_eq!(v[3..].to_vec(), vec![3.0, 3.0, 3.0, 3.0, 7.0, 7.0, 9.0]);
        assert_eq!(o.plots[0].offset, 3);
        // 前の分は、上位の足のデータでつなぐ。途中から始まる古いまとまりは置き換える
        let late: Vec<Bar> = (2..10).map(|i| bar(i * H, i as f64)).collect();
        let older: Vec<Bar> = (-5..2).map(|i| bar(i * 4 * H, 50.0)).collect();
        let (hi, at) = higher_bars(&late, Tf::H4, &older);
        assert_eq!(hi.iter().map(|b| b.t / H).collect::<Vec<_>>(), vec![-20, -16, -12, -8, -4, 0, 4, 8]);
        assert_eq!((at[0], at[2], *at.last().unwrap()), (5, 6, 7));
        assert_eq!(hi[5].c, 50.0);
    }

    #[test]
    fn coarse_bars_do_not_leak_into_fine_averages() {
        let bars: Vec<Bar> = (0..10).map(|i| bar(i * H, if i < 5 { 1000.0 } else { 10.0 })).collect();
        let run = |b: &[Bar]| indicators::compute("sma", &[3.0, 0.0], b, [1; 4], [2; 4]);
        let o = join(run(&bars[..5]), run(&bars[5..]), 5);
        let v = &o.plots[0].values;
        assert_eq!((v.len(), v[4]), (10, 1000.0));
        assert!(v[5].is_nan() && v[6].is_nan());
        assert_eq!(v[7], 10.0);
        let vol = |b: &[Bar]| indicators::compute("volume", &[3.0], b, [1; 4], [2; 4]);
        assert_eq!(join(vol(&bars[..5]), vol(&bars[5..]), 5).plots[0].colors.as_ref().map(|c| c.len()), Some(10));
    }

    #[test]
    fn coarse_bars_stay_out_of_higher_timeframes() {
        // 4時間足の指標は分ける。週足にまとめるときは、日足が混ざっていてもよい。全部が荒い足なら分けない
        assert_eq!((split_at(5, 10, None), split_at(5, 10, Some(Tf::H4))), (5, 5));
        assert_eq!((split_at(5, 10, Some(Tf::W1)), split_at(10, 10, None)), (0, 0));
        let bg = |n: usize, c: u8| IndicatorOutput { bg: Some(vec![[c; 4]; n]), ..Default::default() };
        assert_eq!(join(IndicatorOutput::default(), bg(2, 9), 3).bg, Some(vec![[0; 4], [0; 4], [0; 4], [9; 4], [9; 4]]));
    }

    #[test]
    fn anchors_stay_on_the_bar_that_contains_them() {
        let h4: Vec<Bar> = (0..5).map(|i| bar(i * 4 * H, 1.0)).collect();
        assert_eq!(bar_idx(&h4, 7 * H, 4 * H), 1.0);
        assert_eq!(bar_idx(&h4, 8 * H, 4 * H), 2.0);
        assert_eq!(day_of(1_704_067_200_000 - 3 * H).day, 1);
    }
}
