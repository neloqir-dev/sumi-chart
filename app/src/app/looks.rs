//! 見た目の設定: 描画の設定の窓、指標の線ごとの色・太さ、出す時間足。

use super::*;
use crate::chart::{Cached, POS_LOSE, POS_WIN};
use sumi_core::PlotKind;

type Rgba = [u8; 4];

/// 設定の窓を置く。スマホでは、上のチャートを見ながら変えられるよう下半分に出す
pub(super) fn half(ctx: &egui::Context, win: egui::Window, w: f32, add: impl FnOnce(&mut Ui)) {
    let s = ctx.content_rect();
    let narrow = s.width() < NARROW;
    // 中身が短ければ窓も縮み、長ければ中で縦に送れる
    let room = if narrow { (s.height() * 0.5).max(220.0) - 48.0 } else { (s.height() - 150.0).clamp(160.0, 620.0) };
    let w = w.min(s.width() - 40.0);
    let win = if narrow { win.default_pos([s.left() + 4.0, s.bottom() - room - 52.0]) } else { fit(ctx, win, [120.0, 90.0], [w, room]) };
    win.show(ctx, |ui| {
        ui.set_width(w);
        egui::ScrollArea::vertical().max_height(room).show(ui, add);
    });
}

pub(super) fn note(ui: &mut Ui, th: &Theme, s: &str) {
    ui.label(egui::RichText::new(s).color(th.dim).size(11.5));
}

/// 色のボタン。変わったら true
fn rgba(ui: &mut Ui, c: &mut Rgba) -> bool {
    ui.color_edit_button_srgba_unmultiplied(c).changed()
}

/// 透けない色のボタン
fn rgb(ui: &mut Ui, c: &mut Rgba) -> bool {
    let mut v = [c[0], c[1], c[2]];
    let hit = ui.color_edit_button_srgb(&mut v).changed();
    if hit {
        *c = [v[0], v[1], v[2], 255];
    }
    hit
}

fn width(ui: &mut Ui, w: &mut f32) -> bool {
    ui.add(egui::DragValue::new(w).range(0.5..=10.0).speed(0.05).max_decimals(1)).changed()
}

fn dash_box(ui: &mut Ui, id: usize, d: &mut Dash) {
    egui::ComboBox::from_id_salt(egui::Id::unique(("dash", id))).width(58.0).selected_text(d.name()).show_ui(ui, |ui| {
        for x in Dash::ALL {
            ui.selectable_value(d, x, x.name());
        }
    });
}

/// まとめて選ぶボタンごとの、隠す足。押した足では必ず出る
fn tf_sets(cur: Tf) -> [(&'static str, Vec<Tf>); 4] {
    let hide = |keep: &dyn Fn(Tf) -> bool| Tf::ALL.into_iter().filter(|t| !keep(*t)).collect();
    [
        (t("すべて", "All"), Vec::new()),
        (t("この足だけ", "This only"), hide(&|x| x == cur)),
        (t("この足以下", "This and lower"), hide(&|x| x.ms() <= cur.ms())),
        (t("この足以上", "This and higher"), hide(&|x| x.ms() >= cur.ms())),
    ]
}

/// 1つの足を出す・隠すを切り替える。どの足でも出なくなる変え方はしない
fn flip_tf(hide: &mut Vec<Tf>, tf: Tf) {
    if hide.contains(&tf) {
        hide.retain(|t| *t != tf);
    } else if hide.len() + 1 < Tf::ALL.len() {
        hide.push(tf);
        hide.sort_by_key(|t| t.ms());
    }
}

/// 出す時間足を選ぶ
pub(super) fn tf_picker(ui: &mut Ui, th: &Theme, hide: &mut Vec<Tf>, cur: Tf) {
    ui.add_space(6.0);
    note(ui, th, t("出す時間足", "Show on timeframes"));
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(4.0, 4.0);
        for (label, set) in tf_sets(cur) {
            if ui.selectable_label(*hide == set, label).clicked() {
                *hide = set;
            }
        }
    });
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(4.0, 4.0);
        for tf in Tf::ALL {
            if ui.selectable_label(!hide.contains(&tf), tf.label()).clicked() {
                flip_tf(hide, tf);
            }
        }
    });
    if hide.contains(&cur) {
        ui.label(egui::RichText::new(format!("{} {}", cur.label(), t("では出ません", "is hidden"))).color(th.accent).size(11.5));
    }
}

/// 設定の窓に並べる、指標の中身
pub(super) struct IndView {
    plots: Vec<PlotView>,
    levels: Vec<(f64, Rgba)>,
    fills: Vec<(String, Rgba)>,
}

struct PlotView {
    name: String,
    color: Rgba,
    width: f32,
    kind: PlotKind,
    toned: bool,
}

impl IndView {
    pub fn of(c: &Cached) -> Self {
        let name = |k: usize| c.out.plots.get(k).map(|p| p.name.clone()).filter(|n| !n.is_empty()).unwrap_or_else(|| format!("{} {}", t("線", "Plot"), k + 1));
        IndView {
            plots: c.out.plots.iter().enumerate().map(|(k, p)| PlotView { name: name(k), color: p.color, width: p.width, kind: p.kind, toned: c.toned.get(k).copied().unwrap_or(false) }).collect(),
            levels: c.levels.clone(),
            fills: c.out.fills.iter().map(|(a, b, col)| (format!("{}〜{}", name(*a), name(*b)), *col)).collect(),
        }
    }
}

/// 指標の色・太さ・線の種類・水平線・塗り
pub(super) fn ind_looks(ui: &mut Ui, th: &Theme, ind: &mut IndCfg, v: &IndView) {
    if v.plots.is_empty() {
        return;
    }
    let builtin = matches!(ind.kind, IndKind::Builtin(_));
    ui.add_space(6.0);
    note(ui, th, t("線(チェックを外すと隠れます)", "Plots (uncheck to hide)"));
    egui::Grid::new("plotgrid").num_columns(4).spacing([8.0, 5.0]).show(ui, |ui| {
        for (k, p) in v.plots.iter().enumerate().take(24) {
            let mut on = !ind.look.plots.get(k).is_some_and(|l| l.hide);
            let short: String = p.name.chars().take(12).collect();
            if ui.checkbox(&mut on, short).on_hover_text(&p.name).changed() {
                slot(&mut ind.look.plots, k).hide = !on;
            }
            let over = ind.colors.get(k).copied().flatten();
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                // 上げ・下げで色が変わる線は、2色で選ぶ。1色にまとめることもできる
                if p.toned && over.is_none() {
                    if builtin {
                        let (mut up, mut down) = (ind.look.up.unwrap_or(th.up.to_array()), ind.look.down.unwrap_or(th.down.to_array()));
                        if rgb(ui, &mut up) {
                            ind.look.up = Some(up);
                        }
                        if rgb(ui, &mut down) {
                            ind.look.down = Some(down);
                        }
                    }
                    if ui.small_button(t("1色に", "One")).clicked() {
                        *slot(&mut ind.colors, k) = Some(p.color);
                    }
                } else {
                    let mut c = over.unwrap_or(p.color);
                    if rgba(ui, &mut c) {
                        *slot(&mut ind.colors, k) = Some(c);
                    }
                    if p.toned && ui.small_button(t("色分け", "Split")).clicked() {
                        ind.colors[k] = None;
                    }
                }
            });
            if p.kind == PlotKind::Line {
                let mut w = p.width;
                if width(ui, &mut w) {
                    slot(&mut ind.look.plots, k).width = w;
                }
                let mut d = ind.look.plots.get(k).map(|l| l.dash).unwrap_or_default();
                let was = d;
                dash_box(ui, k, &mut d);
                if d != was {
                    slot(&mut ind.look.plots, k).dash = d;
                }
            }
            ui.end_row();
        }
    });
    let lines: Vec<f32> = v.plots.iter().filter(|p| p.kind == PlotKind::Line).map(|p| p.width).collect();
    if lines.len() > 1 {
        ui.horizontal(|ui| {
            ui.label(t("すべての線の太さ", "Width of all plots"));
            let mut w = lines[0];
            if width(ui, &mut w) {
                ind.width = w;
                ind.look.plots.iter_mut().for_each(|p| p.width = 0.0);
            }
        });
    }
    if !v.levels.is_empty() {
        ui.add_space(4.0);
        note(ui, th, t("水平線", "Levels"));
        egui::Grid::new("levelgrid").num_columns(3).spacing([8.0, 5.0]).show(ui, |ui| {
            for (k, (base, col)) in v.levels.iter().enumerate() {
                let l = ind.look.levels.get(k).copied().unwrap_or_default();
                let (mut on, mut val, mut c) = (!l.hide, l.v.unwrap_or(*base), l.color.unwrap_or(*col));
                if ui.checkbox(&mut on, "").changed() {
                    slot(&mut ind.look.levels, k).hide = !on;
                }
                if ui.add(egui::DragValue::new(&mut val).speed(0.5).max_decimals(4)).changed() {
                    slot(&mut ind.look.levels, k).v = Some(val);
                }
                if rgba(ui, &mut c) {
                    slot(&mut ind.look.levels, k).color = Some(c);
                }
                ui.end_row();
            }
        });
    }
    if !v.fills.is_empty() {
        ui.add_space(4.0);
        note(ui, th, t("塗り(透明にすると消えます)", "Fills (make transparent to hide)"));
        for (k, (name, col)) in v.fills.iter().enumerate().take(8) {
            ui.horizontal(|ui| {
                let mut c = *col;
                if rgba(ui, &mut c) {
                    *slot(&mut ind.look.fills, k) = Some(c);
                }
                ui.label(name);
            });
        }
    }
}

/// 線そのものの色・太さを使う種類か(ポジションとものさしは、上げ・下げの2色だけを使う)
fn two_tone(k: Tool) -> bool {
    matches!(k, Tool::Position | Tool::Measure)
}

/// 塗れる種類と、何も変えていないときに塗るか
fn fillable(k: Tool) -> Option<bool> {
    match k {
        Tool::Rect | Tool::Channel | Tool::Xabcd => Some(true),
        Tool::Ellipse | Tool::Fib | Tool::Text => Some(false),
        _ => None,
    }
}

/// 描画の見た目の項目
fn draw_looks(ui: &mut Ui, th: &Theme, d: &mut Drawing) {
    if d.kind == Tool::Text {
        ui.add(egui::TextEdit::singleline(&mut d.text).desired_width(220.0));
        ui.add_space(4.0);
    }
    egui::Grid::new("drawgrid").num_columns(2).spacing([14.0, 6.0]).show(ui, |ui| {
        if two_tone(d.kind) {
            let pos = d.kind == Tool::Position;
            let (mut a, mut b) = (d.look.win.unwrap_or(if pos { POS_WIN } else { th.up.to_array() }), d.look.lose.unwrap_or(if pos { POS_LOSE } else { th.down.to_array() }));
            ui.label(if pos { t("利確の色", "Target color") } else { t("上げの色", "Up color") });
            if rgb(ui, &mut a) {
                d.look.win = Some(a);
            }
            ui.end_row();
            ui.label(if pos { t("損切りの色", "Stop color") } else { t("下げの色", "Down color") });
            if rgb(ui, &mut b) {
                d.look.lose = Some(b);
            }
            ui.end_row();
            return;
        }
        ui.label(t("色", "Color"));
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            rgba(ui, &mut d.color);
            for c in tools::SWATCHES {
                let (r, resp) = ui.allocate_exact_size(vec2(18.0, 20.0), Sense::click());
                ui.painter().rect_filled(r.shrink(2.0), 2.0, crate::theme::ink(c, th.panel, crate::theme::LINE_MIN));
                if resp.hovered() || d.color == c {
                    ui.painter().rect_stroke(r, 2.0, Stroke::new(1.0, th.text), StrokeKind::Inside);
                }
                if resp.clicked() {
                    d.color = c;
                }
            }
        });
        ui.end_row();
        if d.kind != Tool::Text {
            ui.label(t("太さ", "Width"));
            width(ui, &mut d.width);
            ui.end_row();
            ui.label(t("線の種類", "Line style"));
            dash_box(ui, usize::MAX, &mut d.look.dash);
            ui.end_row();
        }
        if let Some(auto) = fillable(d.kind) {
            ui.label(if d.kind == Tool::Text { t("背景", "Background") } else { t("塗り", "Fill") });
            ui.horizontal(|ui| {
                let tint = [d.color[0], d.color[1], d.color[2], 36];
                let now = d.look.fill.unwrap_or(if auto { tint } else { [0; 4] });
                let mut on = now[3] > 0;
                if ui.checkbox(&mut on, "").changed() {
                    d.look.fill = Some(if !on { [0; 4] } else if d.kind == Tool::Text { let p = th.raised.to_array(); [p[0], p[1], p[2], 255] } else { tint });
                }
                let mut c = now;
                if on && now[3] > 0 && rgba(ui, &mut c) {
                    d.look.fill = Some(c);
                }
            });
            ui.end_row();
        }
        if matches!(d.kind, Tool::HLine | Tool::Fib | Tool::Xabcd) {
            ui.label(if d.kind == Tool::Xabcd { t("比率を出す", "Ratios") } else { t("値段を出す", "Price labels") });
            let mut on = !d.look.no_label;
            if ui.checkbox(&mut on, "").changed() {
                d.look.no_label = !on;
            }
            ui.end_row();
        }
        if matches!(d.kind, Tool::HLine | Tool::Fib | Tool::Text) {
            ui.label(t("文字の大きさ", "Text size"));
            let mut s = if d.kind == Tool::Text { d.text_size() } else if d.look.size > 0.0 { d.look.size } else { 11.5 };
            if ui.add(egui::DragValue::new(&mut s).range(8.0..=60.0).speed(0.2).max_decimals(1)).changed() {
                d.look.size = s;
            }
            ui.end_row();
        }
        if d.kind == Tool::Fib {
            ui.label(t("右へ延ばす", "Extend right"));
            let mut on = !d.look.short;
            if ui.checkbox(&mut on, "").changed() {
                d.look.short = !on;
            }
            ui.end_row();
        }
    });
    if d.kind == Tool::Fib {
        fib_levels(ui, th, d);
    }
}

fn fib_levels(ui: &mut Ui, th: &Theme, d: &mut Drawing) {
    ui.add_space(6.0);
    note(ui, th, t("段(1つずつ色も変えられます)", "Levels (each can have its own color)"));
    let mut l = if d.look.levels.is_empty() { Level::defaults() } else { d.look.levels.clone() };
    let before = l.clone();
    let mut drop = None;
    egui::Grid::new("fibgrid").num_columns(4).spacing([8.0, 4.0]).show(ui, |ui| {
        for (k, v) in l.iter_mut().enumerate() {
            ui.checkbox(&mut v.on, "");
            ui.add(egui::DragValue::new(&mut v.v).range(-10.0..=10.0).speed(0.001).max_decimals(3));
            let mut c = v.color.unwrap_or(d.color);
            if rgba(ui, &mut c) {
                v.color = Some(c);
            }
            if ui.small_button("×").on_hover_text(t("この段をなくす", "Remove this level")).clicked() {
                drop = Some(k);
            }
            ui.end_row();
        }
    });
    // 最後の1段は残す(空にすると、既定の段に戻ってしまう)
    if let Some(k) = drop.filter(|_| l.len() > 1) {
        l.remove(k);
    }
    if l.len() < 24 && ui.button(t("段を足す", "Add a level")).clicked() {
        let top = l.iter().map(|x| x.v).fold(0.0, f64::max);
        l.push(Level { v: top + 1.0, on: true, color: None });
    }
    if l != before {
        d.look.levels = l;
    }
}

impl App {
    /// 選んだ描画を見ている足(別ウィンドウなら、そのチャートの足)
    pub(super) fn sel_tf(&self, sym: &str) -> Tf {
        if let Some((_, p, _)) = self.sel_pop.and_then(|k| self.pops.get(k)) {
            return p.cfg.tf;
        }
        let a = &self.panes[self.s.active.min(self.panes.len() - 1)];
        if a.cfg.symbol == sym { a.cfg.tf } else { self.panes.iter().find(|p| p.cfg.symbol == sym).map(|p| p.cfg.tf).unwrap_or(a.cfg.tf) }
    }

    /// 選択中の描画: 下の小さなバーと、細かい設定の窓。pop は別ウィンドウの番号
    pub(super) fn draw_props(&mut self, ctx: &egui::Context, th: &Theme, pop: Option<usize>) {
        if self.sel_pop.is_some_and(|k| k >= self.pops.len()) {
            self.sel_pop = None;
        }
        if self.sel_pop != pop {
            return;
        }
        let Some((sym, k)) = self.selected.clone() else {
            self.draw_cfg = false;
            return;
        };
        let Some(mut d) = self.s.drawings.get(&sym).and_then(|l| l.get(k)).cloned() else {
            self.selected = None;
            return;
        };
        let cur = self.sel_tf(&sym);
        let narrow = ctx.content_rect().width() < NARROW;
        let mut delete = false;
        if self.draw_cfg {
            let mut open = true;
            let mut keep = false;
            let win = egui::Window::new(format!("{} ・ {}", d.kind.short(), t("設定", "settings"))).id(egui::Id::unique("drawcfg")).open(&mut open).collapsible(false).resizable(false);
            half(ctx, win, 324.0, |ui| {
                draw_looks(ui, th, &mut d);
                tf_picker(ui, th, &mut d.hide_tf, cur);
                ui.add_space(8.0);
                ui.horizontal_wrapped(|ui| {
                    if ui.button(t("次からもこの設定", "Use for new ones")).on_hover_text(t("この種類の道具で次に描くものが、同じ色・太さ・時間足になります", "New drawings of this kind will start with these settings")).clicked() {
                        keep = true;
                    }
                    if ui.button(t("見た目を戻す", "Reset look")).clicked() {
                        d.look = Look::default();
                        d.width = DRAW_W;
                        d.color = self.s.draw_color;
                        self.s.presets.remove(&d.kind);
                    }
                    if ui.button(t("消す", "Delete")).clicked() {
                        delete = true;
                    }
                });
            });
            if keep {
                self.s.presets.insert(d.kind, Preset { color: Some(d.color), width: d.width, look: d.look.clone(), hide_tf: d.hide_tf.clone() });
                self.toast(format!("{}{}", d.kind.short(), t("は、次からこの設定で描きます", ": new ones will use these settings")));
            }
            self.draw_cfg = open;
        } else if !((narrow || self.tiny) && self.show_lot) {
            // (スマホでは、下半分に出るロット計算の窓と重なるので、そのあいだは出さない)
            // 右の銘柄リストにかぶらないよう、画面ではなくチャートの真ん中に出す
            let dx = if pop.is_none() && !narrow { self.chart_rect.center().x - ctx.content_rect().center().x } else { 0.0 };
            egui::Area::new(egui::Id::unique("drawprops")).anchor(Align2::CENTER_BOTTOM, [dx, -34.0]).order(egui::Order::Foreground).show(ctx, |ui| {
                egui::Frame::popup(ui.style()).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        if !narrow {
                            ui.label(egui::RichText::new(d.kind.short()).size(12.0));
                        }
                        if d.kind == Tool::Text {
                            ui.add(egui::TextEdit::singleline(&mut d.text).desired_width(if narrow { 90.0 } else { 160.0 }));
                        }
                        if !two_tone(d.kind) {
                            rgba(ui, &mut d.color);
                            if d.kind != Tool::Text {
                                width(ui, &mut d.width);
                            }
                        }
                        if ui.button(t("設定", "Settings")).on_hover_text(t("色・線の種類・出す時間足など。線のダブルクリックでも開きます", "Colors, line style, timeframes. Double-click the drawing also opens this")).clicked() {
                            self.draw_cfg = true;
                        }
                        if d.kind == Tool::Position && pop.is_none() && ui.selectable_label(self.show_lot, t("ロット計算", "Lot size")).clicked() {
                            self.show_lot = !self.show_lot;
                        }
                        if ui.button(t("消す", "Delete")).clicked() {
                            delete = true;
                        }
                    });
                });
            });
        }
        let Some(list) = self.s.drawings.get_mut(&sym) else { return };
        if delete {
            list.remove(k);
            self.selected = None;
            self.draw_cfg = false;
        } else {
            list[k] = d;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timeframe_choices() {
        let sets = tf_sets(Tf::H4);
        let shown = |h: &Vec<Tf>| Tf::ALL.into_iter().filter(|t| !h.contains(t)).collect::<Vec<_>>();
        assert_eq!(shown(&sets[0].1).len(), Tf::ALL.len());
        assert_eq!(shown(&sets[1].1), vec![Tf::H4]);
        assert_eq!(*shown(&sets[2].1).last().unwrap(), Tf::H4);
        assert_eq!(shown(&sets[3].1), vec![Tf::H4, Tf::D1, Tf::W1, Tf::Mo1]);
        // まとめて選んだ形は、1つずつ選んでも同じになる(ボタンの印が合う)
        let mut h = Vec::new();
        for tf in [Tf::Mo1, Tf::D1, Tf::W1] {
            flip_tf(&mut h, tf);
        }
        assert_eq!(h, sets[2].1);
        // 最後の1つは隠せない
        let mut h = sets[1].1.clone();
        flip_tf(&mut h, Tf::H4);
        assert_eq!(shown(&h), vec![Tf::H4]);
        flip_tf(&mut h, Tf::M1);
        assert_eq!(shown(&h), vec![Tf::M1, Tf::H4]);
    }
}
