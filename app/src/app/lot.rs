//! ロット計算の窓。許せる損失と損切りの位置から、ロット数・pips・損益を出す。注文はしない。

use super::looks::{half, note};
use super::*;
use crate::chart::Sizer;
use std::collections::BTreeMap;
use sumi_core::lot::{self, Cost, Kind, Spec, FIAT};
use sumi_core::Bar as Candle;

/// 口座の通貨に選べるもの
const ACCOUNTS: [&str; 8] = ["JPY", "USD", "EUR", "GBP", "AUD", "NZD", "CAD", "CHF"];

/// 使う人が直した、銘柄の決まり。None は初めの値のまま
#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Over {
    contract: Option<f64>,
    pip: Option<f64>,
    step: Option<f64>,
    lev: Option<f64>,
    quote: Option<String>,
    /// 手数料。株と暗号資産は片道の %、ほかは1ロットの往復の金額(口座の通貨)
    fee: Option<f64>,
}

/// 銘柄ごとのスプレッドとすべり(値幅)。FX でも通貨の組ごとに違う
#[derive(Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Width {
    spread: f64,
    slip: f64,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct LotCfg {
    ccy: String,
    balance: f64,
    /// 許せる損失を、残高の % ではなく金額で決める
    fixed: bool,
    risk_pct: f64,
    risk_amount: f64,
    /// ロット数を自分で入れて、損益を見る
    by_lots: bool,
    /// チャートのポジションにロット数を出さない
    off_chart: bool,
    /// 直した決まり。FX はどの通貨の組でも同じなので "FX" の1つ、ほかは銘柄ごと
    over: BTreeMap<String, Over>,
    width: BTreeMap<String, Width>,
}

impl Default for LotCfg {
    fn default() -> Self {
        LotCfg { ccy: "JPY".into(), balance: 0.0, fixed: false, risk_pct: 1.0, risk_amount: 0.0, by_lots: false, off_chart: false, over: BTreeMap::new(), width: BTreeMap::new() }
    }
}

impl LotCfg {
    fn risk(&self) -> Option<f64> {
        let r = if self.fixed { self.risk_amount } else { self.balance * self.risk_pct / 100.0 };
        (r > 0.0 && r.is_finite()).then_some(r)
    }

    fn cost(&self, sym: &str, kind: Kind) -> Cost {
        let ok = |v: f64| if v.is_finite() && v > 0.0 { v } else { 0.0 };
        let w = self.width.get(sym).copied().unwrap_or_default();
        let fee = ok(self.over.get(&over_key(kind, sym)).and_then(|o| o.fee).unwrap_or(0.0));
        let (fee, pct) = if by_pct(kind) { (0.0, fee) } else { (fee, 0.0) };
        Cost { spread: ok(w.spread), slip: ok(w.slip), fee, pct }
    }
}

/// 窓に入れている値(保存しない)
#[derive(Default)]
pub(super) struct LotState {
    sym: String,
    /// 値段が入っているか(足が届くまでは入れられない)
    ready: bool,
    entry: f64,
    stop: f64,
    target: f64,
    lots: f64,
    /// 換算の値を取れないときに、手で入れたもの(通貨の組, 値)
    hand: (String, f64),
}

/// 換算の値
#[derive(Clone, Copy, PartialEq, Debug)]
enum Rate {
    Ok(f64),
    /// 取れないので、手で入れてもらった値
    Hand(f64),
    Wait,
    /// 取れない。手で入れてもらう
    Fail,
    /// 値段の通貨が分からない
    Unknown,
}

impl Rate {
    fn get(self) -> Option<f64> {
        match self {
            Rate::Ok(v) | Rate::Hand(v) => Some(v),
            _ => None,
        }
    }
}

fn over_key(kind: Kind, sym: &str) -> String {
    if kind == Kind::Fx { "FX".into() } else { sym.into() }
}

/// 決まりの初めの値に、使う人が直した分を重ねる
fn apply(mut s: Spec, o: Option<&Over>) -> Spec {
    let Some(o) = o else { return s };
    let pos = |v: Option<f64>, d: f64| v.filter(|v| v.is_finite() && *v > 0.0).unwrap_or(d);
    s.contract = pos(o.contract, s.contract);
    s.step = pos(o.step, s.step);
    s.check &= o.contract.is_none();
    if s.kind != Kind::Fx {
        s.pip = o.pip.filter(|v| v.is_finite() && *v >= 0.0).unwrap_or(s.pip);
        if let Some(q) = &o.quote {
            s.quote = q.clone();
        }
    }
    s
}

/// 手数料を、売買した金額の % で数える種類か
fn by_pct(k: Kind) -> bool {
    matches!(k, Kind::Share | Kind::Coin)
}

fn base_lev(k: Kind) -> f64 {
    if k == Kind::Fx { 25.0 } else { 1.0 }
}

/// 数える単位
fn unit(s: &Spec) -> String {
    match s.kind {
        Kind::Share => t("株", "shares").into(),
        Kind::Coin if s.contract == 1.0 => s.base.clone(),
        _ => t("ロット", "lots").into(),
    }
}

fn money(v: f64, ccy: &str) -> String {
    if !v.is_finite() {
        return "—".into();
    }
    if ccy == "JPY" {
        // -0 と出さない
        let v = if v.abs() < 0.5 { 0.0 } else { v };
        format!("{}{}", group(&format!("{v:.0}")), t("円", " JPY"))
    } else {
        format!("{} {ccy}", group(&format!("{v:.2}")))
    }
}

fn signed(v: f64, ccy: &str) -> String {
    format!("{}{}", if v > 0.0 { "+" } else { "" }, money(v, ccy))
}

/// 「1,000,000」や全角の数字も読む
fn parse_num(s: &str) -> Option<f64> {
    let s: String = s.chars().filter_map(|c| match c {
        '0'..='9' | '.' | '-' => Some(c),
        '０'..='９' => char::from_digit(c as u32 - '０' as u32, 10),
        '．' => Some('.'),
        _ => None,
    }).collect();
    s.parse().ok().filter(|v: &f64| v.is_finite())
}

/// 数の欄。変わったら true
fn num(ui: &mut Ui, v: &mut f64, w: f32, speed: f64, max: f64, show: impl Fn(f64) -> String) -> bool {
    let d = egui::DragValue::new(v).range(0.0..=max).speed(speed).custom_formatter(|x, _| show(x)).custom_parser(parse_num);
    ui.add_sized([w, ui.spacing().interact_size.y], d).changed()
}

/// 桁区切りつきで、要る桁だけ
fn plain(v: f64) -> String {
    let s = format!("{v:.8}");
    group(s.trim_end_matches('0').trim_end_matches('.'))
}

impl App {
    fn lot_spec(&self, sym: &str, price: f64) -> Spec {
        let s = lot::spec(sym, price);
        let o = self.s.lot.over.get(&over_key(s.kind, sym));
        apply(s, o)
    }

    /// いま見えている最後の足(リプレイ中は、先の値段を使わない)
    fn lot_bar(&self, sym: &str, tf: Tf) -> Option<Candle> {
        let end = self.replay.as_ref().map(|r| r.end);
        let f = self.hub.feeds.get(&(sym.to_string(), tf))?;
        f.bars.iter().rev().find(|b| end.is_none_or(|e| tf.end(b.t) <= e)).copied()
    }

    /// from の通貨を口座の通貨に直す値。要る銘柄の足は、ここで取り寄せる
    fn lot_rate(&mut self, from: &str, now: f64) -> Rate {
        let Some((mut k, syms)) = lot::legs(from, &self.s.lot.ccy) else { return Rate::Unknown };
        let mut res = Rate::Ok(1.0);
        for s in syms {
            let key = (s, Tf::D1);
            self.hub.ensure(&key, now);
            let f = &self.hub.feeds[&key];
            match f.bars.last().map(|b| b.c).filter(|c| c.is_finite() && *c > 0.0) {
                Some(c) => k *= c,
                None if matches!(f.status, data::Status::Error(_)) => res = Rate::Fail,
                None if res != Rate::Fail => res = Rate::Wait,
                None => {}
            }
        }
        if res == Rate::Ok(1.0) {
            return Rate::Ok(k);
        }
        if self.lot.hand.0 == format!("{from}{}", self.s.lot.ccy) && self.lot.hand.1 > 0.0 { Rate::Hand(self.lot.hand.1) } else { res }
    }

    /// ポジションの描画が見えている銘柄について、チャートに出すロット数の計算のもとを作る
    pub(super) fn sizers_tick(&mut self, now: f64) {
        let mut want: Vec<(String, Tf)> = Vec::new();
        for c in self.panes.iter().filter(|_| !self.solo).map(|p| &p.cfg).chain(self.pops.iter().map(|p| &p.1.cfg)) {
            let drawing = self.tool == Tool::Position || self.s.drawings.get(&c.symbol).is_some_and(|l| l.iter().any(|d| d.kind == Tool::Position));
            if drawing && !want.iter().any(|w| w.0 == c.symbol) {
                want.push((c.symbol.clone(), c.tf));
            }
        }
        self.sizers.clear();
        for (sym, tf) in want {
            let s = self.lot_spec(&sym, self.lot_bar(&sym, tf).map(|b| b.c).unwrap_or(f64::NAN));
            let risk = self.s.lot.risk().filter(|_| !self.s.lot.off_chart);
            let per_unit = if risk.is_some() { self.lot_rate(&s.quote, now).get().map(|r| r * s.contract) } else { None };
            let sym_key = sym.clone();
            self.sizers.insert(sym, Sizer { pip: s.pip, per_unit, cost: self.s.lot.cost(&sym_key, s.kind), step: s.step, risk, unit: unit(&s) });
        }
    }

    /// 選んでいるポジションの描画(銘柄, 何番目)
    fn lot_link(&self) -> Option<(String, usize)> {
        let (sym, k) = self.selected.as_ref()?;
        let d = self.s.drawings.get(sym)?.get(*k)?;
        (d.kind == Tool::Position && d.pts.len() > 1).then(|| (sym.clone(), *k))
    }

    pub(super) fn lot_window(&mut self, ctx: &egui::Context, th: &Theme, now: f64) {
        if !self.show_lot {
            return;
        }
        let link = self.lot_link();
        let sym = link.as_ref().map(|l| l.0.clone()).unwrap_or_else(|| self.active().cfg.symbol.clone());
        let tf = self.sel_tf(&sym);
        let last = self.lot_bar(&sym, tf);
        let spec = self.lot_spec(&sym, last.map(|b| b.c).unwrap_or(f64::NAN));
        if self.lot.sym != sym {
            let hand = std::mem::take(&mut self.lot.hand);
            self.lot = LotState { sym: sym.clone(), hand, ..Default::default() };
        }
        if let Some(d) = link.as_ref().and_then(|(s, k)| self.s.drawings.get(s)?.get(*k)) {
            let (e, tg) = (d.pts[0].1, d.pts[1].1);
            (self.lot.entry, self.lot.target, self.lot.stop) = (e, tg, d.pts.get(2).map(|q| q.1).unwrap_or(e - (tg - e) / 2.0));
            self.lot.ready = true;
        } else if let Some(b) = last.filter(|_| !self.lot.ready) {
            // 初めは、いまの値段から 20 pips(決まりの無い銘柄は 1%)下に損切りを置く
            let w = if spec.kind == Kind::Fx { 20.0 * spec.pip } else { b.c * 0.01 };
            (self.lot.entry, self.lot.stop, self.lot.target, self.lot.ready) = (b.c, b.c - w, b.c + 2.0 * w, true);
        }
        let rate = self.lot_rate(&spec.quote, now);
        let before = (self.lot.entry, self.lot.stop, self.lot.target);
        let (mut open, mut place) = (true, false);
        let locked = link.is_some() && self.s.lock_draw;
        let win = egui::Window::new(t("ロット計算", "Lot size")).id(egui::Id::unique("lotwin")).open(&mut open).collapsible(false).resizable(false);
        half(ctx, win, 324.0, |ui| {
            // 入れる欄と押すところが分かるように、地の色を付ける
            ui.visuals_mut().widgets.inactive.weak_bg_fill = th.raised;
            let name = data::display(&sym).to_string();
            ui.horizontal_wrapped(|ui| {
                ui.label(egui::RichText::new(name).strong());
                note(ui, th, if link.is_some() { t("選んだポジションとつながっています", "Linked to the selected position") } else { t("いまのチャートの銘柄", "Symbol of this chart") });
            });
            ui.horizontal_wrapped(|ui| {
                ui.selectable_value(&mut self.s.lot.by_lots, false, t("ロット数を出す", "Find lot size"));
                ui.selectable_value(&mut self.s.lot.by_lots, true, t("損益を出す", "Find P/L"));
            });
            ui.separator();
            self.lot_account(ui);
            ui.separator();
            if !self.lot.ready {
                note(ui, th, t("この銘柄の値段がまだ届いていません", "No prices for this symbol yet"));
                return;
            }
            ui.add_enabled_ui(!locked, |ui| self.lot_prices(ui, &spec, last));
            if locked {
                note(ui, th, t("描画が固定されているので、値段は変えられません", "Drawings are locked, so prices can't be changed"));
            }
            let cost = self.lot_costs(ui, th, &sym, &spec);
            ui.add_space(4.0);
            self.lot_result(ui, th, &spec, rate, cost);
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                if link.is_none() && ui.add_enabled(last.is_some() && !self.s.lock_draw, egui::Button::new(t("チャートに置く", "Put on chart"))).on_hover_text(t("この建値・損切り・利確で、ポジションの描画を作ります(注文ではありません)", "Adds a Position drawing with these prices (not an order)")).clicked() {
                    place = true;
                }
                let mut on = !self.s.lot.off_chart;
                if ui.checkbox(&mut on, t("チャートにもロット数を出す", "Show lots on chart")).changed() {
                    self.s.lot.off_chart = !on;
                }
            });
            self.lot_rules(ui, th, &sym, &spec);
            note(ui, th, if cost == Cost::default() { t("目安の計算です。費用が 0 のままです。「かかる費用」に、お使いの業者の値を入れてください。注文はしません。", "An estimate. Costs are still 0: enter your broker's values under “Costs”. No orders are sent.") } else { t("目安の計算です。荒れた相場では、すべりがもっと大きくなることがあります。注文はしません。", "An estimate. Slippage can be larger in fast markets. No orders are sent.") });
        });
        self.show_lot = open;
        let now_v = (self.lot.entry, self.lot.stop, self.lot.target);
        if let Some((s, k)) = link.filter(|_| now_v != before && !locked) {
            if let Some(d) = self.s.drawings.get_mut(&s).and_then(|l| l.get_mut(k)) {
                d.pts[0].1 = now_v.0;
                d.pts[1].1 = now_v.2;
                let at = d.pts[1].0;
                d.pts.truncate(3);
                if d.pts.len() < 3 {
                    d.pts.push((at, now_v.1));
                }
                d.pts[2].1 = now_v.1;
            }
        }
        if let Some(b) = last.filter(|_| place) {
            // 最後の足までの20本ぶんの幅に置く
            let from = b.t - 20 * tf.ms();
            let d = Drawing::new(&self.s.presets, self.s.draw_color, tf, Tool::Position, vec![(from, now_v.0), (b.t, now_v.2), (b.t, now_v.1)], String::new());
            let list = self.s.drawings.entry(sym.clone()).or_default();
            list.push(d);
            self.selected = Some((sym, list.len() - 1));
            self.sel_pop = None;
            self.s.hide_draw = false;
        }
    }

    /// 口座の残高と、許せる損失(またはロット数)
    fn lot_account(&mut self, ui: &mut Ui) {
        let c = &mut self.s.lot;
        let yen = if c.ccy == "JPY" { 1.0 } else { 0.01 };
        egui::Grid::new("lotacc").num_columns(2).spacing([10.0, 6.0]).show(ui, |ui| {
            ui.label(t("口座の残高", "Balance"));
            ui.horizontal(|ui| {
                num(ui, &mut c.balance, 120.0, 1000.0 * yen, 1e13, plain);
                egui::ComboBox::from_id_salt("lotccy").width(58.0).selected_text(&c.ccy).show_ui(ui, |ui| {
                    for a in ACCOUNTS {
                        ui.selectable_value(&mut c.ccy, a.into(), a);
                    }
                });
            });
            ui.end_row();
            if c.by_lots {
                return;
            }
            ui.label(t("許せる損失", "Risk"));
            ui.horizontal(|ui| {
                if c.fixed {
                    num(ui, &mut c.risk_amount, 120.0, 100.0 * yen, 1e13, plain);
                } else {
                    num(ui, &mut c.risk_pct, 120.0, 0.02, 100.0, plain);
                }
                let ccy = if c.ccy == "JPY" { t("円", "JPY").to_string() } else { c.ccy.clone() };
                ui.selectable_value(&mut c.fixed, false, "%");
                ui.selectable_value(&mut c.fixed, true, ccy);
            });
            ui.end_row();
        });
    }

    /// 建値・損切り・利確。値段でも、建値からの幅(pips)でも入れられる
    fn lot_prices(&mut self, ui: &mut Ui, spec: &Spec, last: Option<Candle>) {
        let v = &mut self.lot;
        let long = v.stop <= v.entry;
        let speed = if spec.pip > 0.0 { spec.pip * 0.1 } else { (v.entry * 1e-4).max(1e-9) };
        ui.horizontal(|ui| {
            let mut side = long;
            ui.selectable_value(&mut side, true, t("買い", "Long"));
            ui.selectable_value(&mut side, false, t("売り", "Short"));
            if side != long {
                // 建値をはさんで、損切りと利確をひっくり返す
                v.stop = (2.0 * v.entry - v.stop).max(0.0);
                v.target = (2.0 * v.entry - v.target).max(0.0);
            }
            if let Some(b) = last {
                if ui.button(t("いまの値段で", "At last price")).on_hover_text(t("建値を今の値段にし、損切りと利確も同じ幅でずらします", "Move the entry to the last price, keeping the distances")).clicked() {
                    let d = b.c - v.entry;
                    (v.entry, v.stop, v.target) = (b.c, (v.stop + d).max(0.0), (v.target + d).max(0.0));
                }
            }
        });
        let (scale, word) = if spec.pip > 0.0 { (spec.pip, "pips") } else { (1.0, t("値幅", "width")) };
        egui::Grid::new("lotpx").num_columns(4).spacing([8.0, 6.0]).show(ui, |ui| {
            ui.label(t("建値", "Entry"));
            num(ui, &mut v.entry, 96.0, speed, 1e12, fmt_price);
            ui.end_row();
            let e = v.entry;
            // 建値と同じ値のときに幅を入れたら、買いなら損切りは下・利確は上
            let rows = [(t("損切り", "Stop"), &mut v.stop, if long { -1.0 } else { 1.0 }), (t("利確", "Target"), &mut v.target, if long { 1.0 } else { -1.0 })];
            for (label, p, way) in rows {
                ui.label(label);
                num(ui, p, 96.0, speed, 1e12, fmt_price);
                let mut d = (*p - e).abs() / scale;
                let side = if *p == e { way } else { (*p - e).signum() };
                let show = |x: f64| if spec.pip > 0.0 { group(&format!("{x:.1}")) } else { fmt_price(x) };
                if num(ui, &mut d, 68.0, speed / scale, 1e12, show) {
                    *p = (e + side * d * scale).max(0.0);
                }
                ui.label(word);
                ui.end_row();
            }
        });
    }

    /// スプレッド・すべり・手数料の欄
    fn lot_costs(&mut self, ui: &mut Ui, th: &Theme, sym: &str, spec: &Spec) -> Cost {
        let key = over_key(spec.kind, sym);
        let was = self.s.lot.cost(sym, spec.kind);
        let mut c = was;
        let pct = by_pct(spec.kind);
        let (scale, word) = if spec.pip > 0.0 { (spec.pip, "pips") } else { (1.0, t("値幅", "width")) };
        let speed = if spec.pip > 0.0 { 0.02 } else { (self.lot.entry * 1e-5).max(1e-9) };
        let ccy = if self.s.lot.ccy == "JPY" { t("円", "JPY").to_string() } else { self.s.lot.ccy.clone() };
        egui::CollapsingHeader::new(t("かかる費用", "Costs")).id_salt("lotcost").default_open(!self.narrow).show(ui, |ui| {
            egui::Grid::new("lotcosts").num_columns(3).spacing([10.0, 6.0]).show(ui, |ui| {
                for (label, tip, v) in [
                    (t("スプレッド", "Spread"), t("買値と売値の差。損切りでも利確でもかかります。この銘柄だけの値です", "Bid–ask difference, paid at both stop and target. For this symbol only"), &mut c.spread),
                    (t("すべり", "Slippage"), t("損切りが、決めた値段から悪い方へずれる分。利確には入れません", "How far the stop may fill beyond its price. Not applied to the target"), &mut c.slip),
                ] {
                    ui.label(label).on_hover_text(tip);
                    let mut x = (*v / scale * 1e6).round() / 1e6;
                    if num(ui, &mut x, 84.0, speed, 1e12, plain) {
                        *v = x * scale;
                    }
                    ui.label(word);
                    ui.end_row();
                }
                ui.label(t("手数料", "Fee")).on_hover_text(if pct { t("売買した金額に対する割合。買うときと売るときの両方にかかります", "Share of the traded amount, charged on entry and on exit") } else { t("1ロットを建てて閉じるまでの合計を、口座の通貨で入れます", "Total for opening and closing one lot, in the account currency") });
                num(ui, if pct { &mut c.pct } else { &mut c.fee }, 84.0, if pct { 0.002 } else if self.s.lot.ccy == "JPY" { 5.0 } else { 0.05 }, if pct { 100.0 } else { 1e9 }, plain);
                ui.label(if pct { t("%(片道)", "% per side").to_string() } else { format!("{ccy}{}", t("/ロット(往復)", " per lot (round trip)")) });
                ui.end_row();
            });
            note(ui, th, if spec.kind == Kind::Fx { t("スプレッドとすべりは通貨の組ごと、手数料は FX 全体で覚えます。", "Spread and slippage are kept per pair; the fee is shared by all FX pairs.") } else { t("この銘柄の値として覚えます。", "Kept for this symbol.") });
        });
        if c != was {
            let w = Width { spread: c.spread, slip: c.slip };
            if w == Width::default() {
                self.s.lot.width.remove(sym);
            } else {
                self.s.lot.width.insert(sym.into(), w);
            }
            let fee = if pct { c.pct } else { c.fee };
            let mut o = self.s.lot.over.get(&key).cloned().unwrap_or_default();
            o.fee = (fee > 0.0).then_some(fee);
            if o == Over::default() {
                self.s.lot.over.remove(&key);
            } else {
                self.s.lot.over.insert(key, o);
            }
        }
        c
    }

    fn lot_result(&mut self, ui: &mut Ui, th: &Theme, spec: &Spec, rate: Rate, cost: Cost) {
        let ccy = self.s.lot.ccy.clone();
        let warn = |ui: &mut Ui, s: &str| {
            ui.label(egui::RichText::new(s).color(th.accent).size(12.0));
        };
        let pair = format!("{}{ccy}", spec.quote);
        match rate {
            Rate::Unknown => return warn(ui, t("この銘柄の値段の通貨が分かりません。下の「銘柄の決まり」で選んでください", "Unknown price currency. Choose it under “Symbol rules” below")),
            Rate::Wait => return warn(ui, t("為替の値を読み込んでいます…", "Loading the exchange rate…")),
            _ => {}
        }
        // 取れないときだけ、手で入れる欄を出す
        if matches!(rate, Rate::Fail | Rate::Hand(_)) {
            ui.horizontal_wrapped(|ui| {
                ui.label(format!("1 {} = ", spec.quote));
                let mut x = if self.lot.hand.0 == pair { self.lot.hand.1 } else { 0.0 };
                if num(ui, &mut x, 90.0, 0.01, 1e9, plain) {
                    self.lot.hand = (pair.clone(), x);
                }
                ui.label(&ccy);
            });
        }
        let Some(rate) = rate.get() else { return warn(ui, t("為替の値を取れませんでした。上の欄に入れてください", "Could not get the rate. Enter it above")) };
        let (e, st, tg) = (self.lot.entry, self.lot.stop, self.lot.target);
        let value = spec.contract * rate;
        let loss1 = cost.loss(e, st, value);
        let u = unit(spec);
        let risk = self.s.lot.risk();
        let mut min_over = false;
        let lots = if self.s.lot.by_lots {
            if self.lot.lots <= 0.0 {
                self.lot.lots = spec.step;
            }
            ui.horizontal(|ui| {
                ui.label(t("数量", "Size"));
                num(ui, &mut self.lot.lots, 96.0, spec.step, 1e12, plain);
                ui.label(&u);
            });
            self.lot.lots
        } else {
            if e == st {
                return warn(ui, t("損切りを、建値と違う値段にしてください", "Set the stop away from the entry"));
            }
            let Some(risk) = risk else { return warn(ui, if self.s.lot.fixed { t("許せる損失を入れてください", "Enter the risk") } else { t("口座の残高を入れると、ロット数が出ます", "Enter your balance to get the lot size") }) };
            let Some(n) = lot::lots_for(risk, loss1, spec.step) else { return warn(ui, t("計算できません。値を確かめてください", "Cannot compute. Check the values")) };
            min_over = n <= 0.0;
            if min_over { spec.step } else { n }
        };
        let lev = self.s.lot.over.get(&over_key(spec.kind, &self.lot.sym)).and_then(|o| o.lev).filter(|v| *v > 0.0).unwrap_or(base_lev(spec.kind));
        let units = lots * spec.contract;
        let margin = units * e * rate / lev;
        let bal = self.s.lot.balance;
        let of_bal = |v: f64| if bal > 0.0 { format!("  ({:+.2}%)", 100.0 * v / bal) } else { String::new() };
        egui::Frame::new().fill(th.bg).corner_radius(3.0).inner_margin(10.0).show(ui, |ui| {
            ui.set_width(ui.available_width());
            if min_over {
                warn(ui, &format!("{} {u} {}", fmt_qty(spec.step, spec.step), t("(いちばん小さい数量)でも、許せる損失をこえます。", "(the minimum) already exceeds your risk.")));
            } else if !self.s.lot.by_lots {
                ui.horizontal_wrapped(|ui| {
                    ui.label(egui::RichText::new(format!("{} {u}", fmt_qty(lots, spec.step))).size(22.0).strong());
                    if spec.kind == Kind::Fx {
                        ui.label(egui::RichText::new(format!("{} {}", plain(units.round()), t("通貨", "units"))).color(th.dim).size(12.0));
                    }
                });
            }
            let sign = if tg == e { 0.0 } else if (tg > e) == (st <= e) { 1.0 } else { -1.0 };
            let gain = cost.gain(e, tg, sign * (tg - e).abs(), value) * lots;
            let loss = -loss1 * lots;
            let free = cost == Cost::default();
            egui::Grid::new("lotres").num_columns(2).spacing([14.0, 4.0]).show(ui, |ui| {
                let mut row = |a: &str, b: String| {
                    ui.label(egui::RichText::new(a).color(th.dim).size(12.0));
                    ui.label(b);
                    ui.end_row();
                };
                row(t("損切りで", "At stop"), format!("{}{}", signed(loss, &ccy), of_bal(loss)));
                row(t("利確で", "At target"), format!("{}{}", signed(gain, &ccy), of_bal(gain)));
                if e != st {
                    row(if free { t("損益比", "R/R") } else { t("損益比(費用こみ)", "R/R after costs") }, format!("{:.2}", gain / -loss));
                }
                if !free {
                    // 損切りになったときの、値動きのほかにかかる分
                    row(t("うち費用", "Costs at stop"), signed(loss + (e - st).abs() * value * lots, &ccy));
                }
                if spec.pip > 0.0 {
                    let one = spec.pip * units * rate;
                    row("1 pip", if one.abs() < 10.0 && ccy == "JPY" { format!("{one:.2}{}", t("円", " JPY")) } else { money(one, &ccy) });
                }
                row(t("必要な証拠金", "Margin"), format!("{}  ({}{})", money(margin, &ccy), plain(lev), t("倍", "x")));
                if spec.quote != ccy {
                    row(t("換算", "Rate"), format!("1 {} = {} {ccy}", spec.quote, fmt_price(rate)));
                }
            });
            if sign > 0.0 && gain <= 0.0 {
                warn(ui, t("利確しても、費用の方が大きくなります", "Costs are larger than the gain at the target"));
            }
            if sign < 0.0 {
                warn(ui, t("利確と損切りが、建値の同じ側にあります", "Target and stop are on the same side"));
            }
            if self.s.lot.by_lots && risk.is_some_and(|r| -loss > r * (1.0 + 1e-9)) {
                warn(ui, t("許せる損失をこえています", "Exceeds your risk"));
            }
            if bal > 0.0 && margin > bal {
                warn(ui, t("証拠金が残高をこえるので、この数量は建てられません", "Margin exceeds your balance"));
            }
            if spec.check {
                warn(ui, t("1ロットの大きさは業者で違います。下の「銘柄の決まり」を確かめてください", "Contract size varies by broker. Check “Symbol rules” below"));
            }
        });
    }

    /// 1ロットの大きさなど、業者によって違うところ
    fn lot_rules(&mut self, ui: &mut Ui, th: &Theme, sym: &str, spec: &Spec) {
        let key = over_key(spec.kind, sym);
        let mut o = self.s.lot.over.get(&key).cloned().unwrap_or_default();
        let was = o.clone();
        egui::CollapsingHeader::new(t("銘柄の決まり", "Symbol rules")).id_salt("lotrules").show(ui, |ui| {
            let fx = spec.kind == Kind::Fx;
            note(ui, th, if fx { t("FX のすべての通貨の組に使います。国内の業者では、1ロットが 1万通貨や 1,000通貨のところもあります。", "Used for all FX pairs. Some brokers use 10,000 or 1,000 units per lot.") } else { t("この銘柄だけに使います。MT5 では、銘柄を右クリック →「仕様」の「契約サイズ」などで確かめられます。", "Used for this symbol only. In MT5, see “Specification” → “Contract size”.") });
            if fx {
                ui.horizontal_wrapped(|ui| {
                    for (v, name) in [(1000.0, t("1,000通貨", "1,000")), (10_000.0, t("1万通貨", "10,000")), (100_000.0, t("10万通貨", "100,000"))] {
                        if ui.selectable_label(spec.contract == v, name).clicked() {
                            o.contract = Some(v);
                        }
                    }
                });
            }
            egui::Grid::new("lotrule").num_columns(2).spacing([10.0, 6.0]).show(ui, |ui| {
                let mut field = |label: &str, cur: f64, slot: &mut Option<f64>| {
                    ui.label(label);
                    let mut v = cur;
                    if num(ui, &mut v, 110.0, (cur * 0.01).max(1e-8), 1e12, plain) {
                        *slot = Some(v);
                    }
                    ui.end_row();
                };
                field(t("1ロットの大きさ", "Contract size"), spec.contract, &mut o.contract);
                field(t("注文の刻み", "Lot step"), spec.step, &mut o.step);
                if !fx {
                    field(t("1 pip の値幅(0 = 使わない)", "Pip size (0 = none)"), spec.pip, &mut o.pip);
                }
                let lev = o.lev.unwrap_or(base_lev(spec.kind));
                field(t("レバレッジ(倍)", "Leverage"), lev, &mut o.lev);
                if !fx {
                    ui.label(t("値段の通貨", "Price currency"));
                    let mut q = spec.quote.clone();
                    egui::ComboBox::from_id_salt("lotquote").width(70.0).selected_text(if q.is_empty() { t("選ぶ", "Choose") } else { &q }).show_ui(ui, |ui| {
                        for c in FIAT.into_iter().chain(["USDT"]) {
                            ui.selectable_value(&mut q, c.into(), c);
                        }
                    });
                    if q != spec.quote {
                        o.quote = Some(q);
                    }
                    ui.end_row();
                }
            });
            // 手数料は「かかる費用」の方にあるので、ここでは戻さない
            let base = Over { fee: o.fee, ..Default::default() };
            if o != base && ui.button(t("初めの値に戻す", "Reset to defaults")).clicked() {
                o = base;
            }
        });
        if o != was {
            if o == Over::default() {
                self.s.lot.over.remove(&key);
            } else {
                self.s.lot.over.insert(key, o);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_people_type() {
        assert_eq!(parse_num("1,000,000円"), Some(1_000_000.0));
        assert_eq!(parse_num("１５６．５"), Some(156.5));
        assert_eq!(parse_num("abc"), None);
        assert_eq!((plain(1_000_000.0), plain(0.5), plain(0.0), plain(100.0)), ("1,000,000".into(), "0.5".into(), "0".into(), "100".into()));
    }

    #[test]
    fn rules_can_be_changed() {
        let o = Over { contract: Some(10_000.0), pip: Some(5.0), quote: Some("EUR".into()), step: Some(0.0), lev: None, fee: None };
        // FX では pip と通貨は動かさない。0 の刻みは使わない
        let s = apply(lot::spec("YAHOO:USDJPY=X", 156.0), Some(&o));
        assert_eq!((s.contract, s.pip, s.quote.as_str(), s.step), (10_000.0, 0.01, "JPY", 0.01));
        let s = apply(lot::spec("MT5:JP225", 50_000.0), Some(&o));
        assert_eq!((s.contract, s.pip, s.quote.as_str(), s.check), (10_000.0, 5.0, "EUR", false));
        assert_eq!(over_key(Kind::Fx, "MT5:EURUSD"), "FX");
    }

    #[test]
    fn cost_is_per_symbol_and_fee_is_shared_in_fx() {
        let mut c = LotCfg::default();
        c.width.insert("YAHOO:USDJPY=X".into(), Width { spread: 0.002, slip: -1.0 });
        c.over.insert("FX".into(), Over { fee: Some(700.0), ..Default::default() });
        c.over.insert("YAHOO:AAPL".into(), Over { fee: Some(0.5), ..Default::default() });
        assert_eq!(c.cost("YAHOO:USDJPY=X", Kind::Fx), Cost { spread: 0.002, slip: 0.0, fee: 700.0, pct: 0.0 });
        assert_eq!(c.cost("YAHOO:EURUSD=X", Kind::Fx), Cost { fee: 700.0, ..Default::default() });
        assert_eq!(c.cost("YAHOO:AAPL", Kind::Share), Cost { pct: 0.5, ..Default::default() });
        // 前の版で保存したもの(費用の項目が無い)も読める
        let old: LotCfg = serde_json::from_str(r#"{"balance":5.0,"over":{"FX":{"contract":1000.0}}}"#).unwrap();
        assert_eq!((old.balance, old.cost("x", Kind::Fx)), (5.0, Cost::default()));
    }

    #[test]
    fn balance_stays_on_this_device() {
        let v = serde_json::to_value(Saved::default()).unwrap();
        assert!(v.get("lot").is_some() && LOCAL_KEYS.contains(&"lot"));
        assert_eq!(LotCfg::default().risk(), None);
        assert_eq!(LotCfg { balance: 1_000_000.0, ..Default::default() }.risk(), Some(10_000.0));
    }
}
