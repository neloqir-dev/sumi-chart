//! 描く道具: 左のバー(種類ごとにまとめたもの)、お気に入りバー、道具を選ぶキー。

use super::*;
use egui::{Key, Popup, PopupCloseBehavior, RectAlign, Response};

/// 左のバーでのまとまり
pub(super) const GROUPS: [(&str, &[Tool]); 3] = [
    ("line", &[Tool::Trend, Tool::HLine, Tool::VLine, Tool::Ray, Tool::ExtLine, Tool::Arrow, Tool::Channel]),
    ("shape", &[Tool::Rect, Tool::Ellipse, Tool::Brush, Tool::Text]),
    ("study", &[Tool::Fib, Tool::Position, Tool::Measure, Tool::Xabcd]),
];

pub(super) const SWATCHES: [[u8; 4]; 6] = [PALETTE[0], PALETTE[6], PALETTE[1], PALETTE[3], PALETTE[2], [230, 223, 208, 255]];
const NUMS: [Key; 9] = [Key::Num1, Key::Num2, Key::Num3, Key::Num4, Key::Num5, Key::Num6, Key::Num7, Key::Num8, Key::Num9];
/// お気に入りバーの、つかむ所の幅
const GRIP: f32 = 18.0;

fn group_name(k: usize) -> &'static str {
    match k {
        0 => t("線", "Lines"),
        1 => t("図形・文字", "Shapes & text"),
        _ => t("分析", "Analysis"),
    }
}

/// 道具ごとのキー
fn hotkey(tool: Tool) -> Key {
    match tool {
        Tool::Cursor => Key::Escape,
        Tool::Trend => Key::T,
        Tool::HLine => Key::H,
        Tool::VLine => Key::V,
        Tool::Ray => Key::R,
        Tool::ExtLine => Key::E,
        Tool::Arrow => Key::A,
        Tool::Channel => Key::C,
        Tool::Rect => Key::B,
        Tool::Ellipse => Key::O,
        Tool::Brush => Key::D,
        Tool::Text => Key::W,
        Tool::Fib => Key::F,
        Tool::Position => Key::P,
        Tool::Measure => Key::M,
        Tool::Xabcd => Key::X,
    }
}

/// 押されたキーで選ぶ道具。数字は、お気に入りバーを出しているときだけ
fn tool_for(key: Key, favs: &[Tool], bar: bool) -> Option<Tool> {
    if let Some(k) = NUMS.iter().position(|n| *n == key) {
        return favs.get(k).copied().filter(|_| bar);
    }
    GROUPS.iter().flat_map(|g| g.1).copied().find(|t| hotkey(*t) == key)
}

/// お気に入りバーを何個ずつ並べるか
fn per_row(n: usize, room: f32, cell: f32) -> usize {
    (((room - GRIP) / cell).floor() as usize).clamp(1, n.max(1))
}

/// 割合から左上の位置へ
fn place(area: Rect, size: egui::Vec2, at: [f32; 2]) -> Pos2 {
    let free = (area.size() - size).max(egui::Vec2::ZERO);
    area.min + vec2(free.x * at[0].clamp(0.0, 1.0), free.y * at[1].clamp(0.0, 1.0))
}

/// 左上の位置から割合へ
fn ratio(area: Rect, size: egui::Vec2, at: Pos2) -> [f32; 2] {
    let free = (area.size() - size).max(vec2(1.0, 1.0));
    let d = at - area.min;
    [(d.x / free.x).clamp(0.0, 1.0), (d.y / free.y).clamp(0.0, 1.0)]
}

fn back(ui: &Ui, r: Rect, resp: &Response, on: bool, th: &Theme) -> Color32 {
    if on {
        ui.painter().rect_filled(r, 2.0, th.raised);
    } else if resp.hovered() {
        ui.painter().rect_filled(r, 2.0, th.raised.gamma_multiply(0.6));
    }
    if on { th.accent } else if resp.hovered() { th.text } else { th.dim }
}

impl App {
    /// 道具を持つ。もう持っている道具なら、カーソルに戻す
    fn arm(&mut self, tool: Tool) {
        self.tool = if self.tool == tool { Tool::Cursor } else { tool };
        self.pending.clear();
        if let Some(k) = GROUPS.iter().position(|g| g.1.contains(&tool)) {
            self.last_tool[k] = tool;
        }
    }

    fn fav_shown(&self) -> bool {
        self.s.fav_bar.unwrap_or(!self.tiny)
    }

    fn toggle_fav(&mut self, tool: Tool) {
        if self.s.favs.contains(&tool) {
            self.s.favs.retain(|t| *t != tool);
        } else {
            self.s.favs.push(tool);
            self.s.fav_bar = Some(true);
        }
    }

    /// 道具を選ぶキー。文字を入力しているあいだは使わない
    pub(super) fn tool_keys(&mut self, ctx: &egui::Context) {
        if ctx.egui_wants_keyboard_input() {
            return;
        }
        let keys: Vec<Key> = ctx.input(|i| {
            i.events
                .iter()
                .filter_map(|e| match e {
                    egui::Event::Key { key, pressed: true, repeat: false, modifiers, .. } if modifiers.is_none() => Some(*key),
                    _ => None,
                })
                .collect()
        });
        for k in keys {
            if let Some(tool) = tool_for(k, &self.s.favs, self.fav_shown()) {
                self.arm(tool);
                Popup::close_all(ctx);
            }
        }
    }

    // ───────────── 左の描画ツール ─────────────
    pub(super) fn tool_rail(&mut self, ui: &mut Ui, th: &Theme) {
        let big = self.narrow || self.coarse;
        let cell = vec2(30.0, if big { 36.0 } else { 30.0 });
        ui.spacing_mut().item_spacing.y = 2.0;
        ui.add_space(4.0);

        let (r, resp) = ui.allocate_exact_size(cell, Sense::click());
        let col = back(ui, r, &resp, self.tool == Tool::Cursor, th);
        tool_icon(ui.painter(), r, Tool::Cursor, col);
        if resp.clicked() {
            self.tool = Tool::Cursor;
            self.pending.clear();
        }
        resp.on_hover_text(format!("{}  Esc", Tool::Cursor.name()));
        ui.separator();

        // 種類ごとにまとめたボタン。押すと右に一覧が開く
        for (k, (_, tools)) in GROUPS.iter().enumerate() {
            let on = tools.contains(&self.tool);
            let (r, resp) = ui.allocate_exact_size(cell, Sense::click());
            let col = back(ui, r, &resp, on, th);
            if on {
                ui.painter().line_segment([r.left_top(), r.left_bottom()], Stroke::new(2.0, th.accent));
            }
            tool_icon(ui.painter(), r.translate(vec2(-1.0, 0.0)), self.last_tool[k], col);
            more_mark(ui, r, col);
            self.fly(&resp, |app, ui| app.group_menu(ui, th, k, big));
            resp.on_hover_text(group_name(k));
        }
        ui.separator();

        let (r, resp) = ui.allocate_exact_size(cell, Sense::click());
        let shown = self.fav_shown();
        let col = back(ui, r, &resp, shown, th);
        star(ui.painter(), r.center(), 7.5, col, shown);
        if resp.clicked() {
            self.s.fav_bar = Some(!shown);
        }
        resp.on_hover_text(t("お気に入りバーを出す・隠す", "Show or hide the favorites bar"));

        let (r, resp) = ui.allocate_exact_size(cell, Sense::click());
        let col = back(ui, r, &resp, self.s.magnet, th);
        opt_icon(ui.painter(), r.center(), Opt::Magnet, col);
        if resp.clicked() {
            self.s.magnet = !self.s.magnet;
        }
        resp.on_hover_text(t("マグネット: 始値・高値・安値・終値に吸着", "Magnet: snap to OHLC"));

        // 連続描画・ロック・非表示・一括削除。効いているものがあれば、その絵を出して気づけるようにする
        let (r, resp) = ui.allocate_exact_size(cell, Sense::click());
        let show = if self.s.hide_draw { Opt::Hide } else if self.s.lock_draw { Opt::Lock } else { Opt::Keep };
        let col = back(ui, r, &resp, self.s.hide_draw || self.s.lock_draw || self.s.keep_tool, th);
        opt_icon(ui.painter(), r.center() - vec2(1.0, 0.0), show, col);
        more_mark(ui, r, col);
        self.fly(&resp, |app, ui| app.option_menu(ui, th, big));
        resp.on_hover_text(t("描画の設定: 連続・ロック・隠す・すべて消す", "Drawing options: keep, lock, hide, remove all"));

        let (r, resp) = ui.allocate_exact_size(cell, Sense::click());
        let col = back(ui, r, &resp, false, th);
        ui.painter().rect_filled(Rect::from_center_size(r.center() - vec2(1.0, 0.0), vec2(16.0, 12.0)), 2.0, ink(self.s.draw_color, th.panel, LINE_MIN));
        more_mark(ui, r, col);
        self.fly(&resp, |app, ui| app.color_menu(ui, th, big));
        resp.on_hover_text(t("線の色", "Line color"));
    }

    /// 左のバーのボタンの右に開く一覧
    fn fly(&mut self, resp: &Response, add: impl FnOnce(&mut App, &mut Ui)) {
        Popup::menu(resp).align(RectAlign::RIGHT_START).gap(6.0).close_behavior(PopupCloseBehavior::CloseOnClickOutside).show(|ui| scrolled(ui, |ui| add(self, ui)));
    }

    fn group_menu(&mut self, ui: &mut Ui, th: &Theme, k: usize, big: bool) {
        ui.spacing_mut().item_spacing.y = 1.0;
        ui.label(egui::RichText::new(group_name(k)).color(th.dim).size(11.0));
        for &tool in GROUPS[k].1 {
            let (r, resp) = ui.allocate_exact_size(vec2(236.0, if big { 38.0 } else { 28.0 }), Sense::click());
            // ☆は行の上に重ねて、そこだけ別に押せるようにする
            let sr = Rect::from_min_max(pos2(r.right() - 36.0, r.top()), r.max);
            let sresp = ui.interact(sr, resp.id.with("star"), Sense::click());
            let col = back(ui, r, &resp, self.tool == tool, th);
            tool_icon(ui.painter(), Rect::from_min_size(r.min, vec2(34.0, r.height())), tool, col);
            ui.painter().text(pos2(r.left() + 38.0, r.center().y), Align2::LEFT_CENTER, tool.short(), egui::FontId::proportional(13.0), if self.tool == tool { th.accent } else { th.text });
            if !self.coarse {
                ui.painter().text(pos2(sr.left() - 6.0, r.center().y), Align2::RIGHT_CENTER, hotkey(tool).name(), egui::FontId::monospace(11.5), th.dim);
            }
            let fav = self.s.favs.contains(&tool);
            star(ui.painter(), sr.center(), 7.0, if fav { th.accent } else if sresp.hovered() { th.text } else { th.dim }, fav);
            if sresp.clicked() {
                self.toggle_fav(tool);
            } else if resp.clicked() {
                self.arm(tool);
                ui.close();
            }
            sresp.on_hover_text(if fav { t("お気に入りから外す", "Remove from favorites") } else { t("お気に入りに入れる", "Add to favorites") });
            resp.on_hover_text(tool.name());
        }
    }

    fn option_menu(&mut self, ui: &mut Ui, th: &Theme, big: bool) {
        ui.spacing_mut().item_spacing.y = 1.0;
        let row = |ui: &mut Ui, o: Opt, on: bool, label: &str| {
            let (r, resp) = ui.allocate_exact_size(vec2(236.0, if big { 38.0 } else { 28.0 }), Sense::click());
            let col = back(ui, r, &resp, on, th);
            opt_icon(ui.painter(), pos2(r.left() + 17.0, r.center().y), o, col);
            ui.painter().text(pos2(r.left() + 38.0, r.center().y), Align2::LEFT_CENTER, label, egui::FontId::proportional(13.0), if on { th.accent } else { th.text });
            resp.clicked()
        };
        if row(ui, Opt::Keep, self.s.keep_tool, t("描いたあとも同じ道具のまま", "Stay in drawing mode")) {
            self.s.keep_tool = !self.s.keep_tool;
        }
        if row(ui, Opt::Lock, self.s.lock_draw, t("描画をロック(動かせなくする)", "Lock drawings")) {
            self.s.lock_draw = !self.s.lock_draw;
        }
        if row(ui, Opt::Hide, self.s.hide_draw, t("描画をすべて隠す", "Hide all drawings")) {
            self.s.hide_draw = !self.s.hide_draw;
        }
        // 時間足の設定で、いまの足には出ていない描画
        let (sym, tf) = { let c = &self.active().cfg; (c.symbol.clone(), c.tf) };
        let off = self.s.drawings.get(&sym).map_or(0, |l| l.iter().filter(|d| d.hide_tf.contains(&tf)).count());
        if (off > 0 || self.reveal) && row(ui, Opt::Reveal, self.reveal, &format!("{} ({off})", t("この足で隠れている描画も出す", "Show ones hidden here"))) {
            self.reveal = !self.reveal;
        }
        ui.separator();
        if row(ui, Opt::Wipe, false, t("この銘柄の描画をすべて消す", "Remove all on this symbol")) {
            let sym = self.active().cfg.symbol.clone();
            if self.s.drawings.remove(&sym).is_some_and(|l| !l.is_empty()) {
                self.toast(t("描画を消しました(⌘/Ctrl+Z で元に戻せます)", "Drawings removed (⌘/Ctrl+Z to undo)").to_string());
            }
            self.selected = None;
            ui.close();
        }
    }

    fn color_menu(&mut self, ui: &mut Ui, th: &Theme, big: bool) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            let c = if big { 38.0 } else { 30.0 };
            for col in SWATCHES {
                let (r, resp) = ui.allocate_exact_size(vec2(c, c), Sense::click());
                let sw = Rect::from_center_size(r.center(), vec2(c - 12.0, c - 12.0));
                ui.painter().rect_filled(sw, 2.0, ink(col, th.panel, LINE_MIN));
                if self.s.draw_color == col || resp.hovered() {
                    ui.painter().rect_stroke(sw.expand(3.0), 2.0, Stroke::new(1.2, if self.s.draw_color == col { th.text } else { th.dim }), StrokeKind::Outside);
                }
                if resp.clicked() {
                    self.set_draw_color(col);
                    ui.close();
                }
            }
        });
        ui.separator();
        note_custom(ui, th);
        let mut c = self.s.draw_color;
        let mut v = Color32::from_rgb(c[0], c[1], c[2]);
        ui.spacing_mut().slider_width = 200.0;
        if egui::color_picker::color_picker_color32(ui, &mut v, egui::color_picker::Alpha::Opaque) {
            let x = v.to_array();
            c = [x[0], x[1], x[2], 255];
            self.set_draw_color(c);
        }
    }

    /// 描く色を決める。選んでいる描画があれば、それも変える。道具ごとに覚えた色より、あとから選んだこちらを使う
    fn set_draw_color(&mut self, col: [u8; 4]) {
        self.s.draw_color = col;
        self.s.presets.values_mut().for_each(|p| p.color = None);
        if let Some(d) = self.selected.as_ref().and_then(|(s, k)| self.s.drawings.get_mut(s)?.get_mut(*k)) {
            d.color = col;
        }
    }

    // ───────────── お気に入りバー ─────────────
    /// よく使う道具だけを並べた、動かせる小さなバー
    pub(super) fn fav_bar(&mut self, ctx: &egui::Context, th: &Theme) {
        let area = self.chart_rect.shrink(4.0);
        if !self.fav_shown() || area.width() < 80.0 || area.height() < 80.0 {
            return;
        }
        let big = self.narrow || self.coarse;
        let cell = if big { vec2(40.0, 38.0) } else { vec2(34.0, 30.0) };
        let favs = self.s.favs.clone();
        let cols = per_row(favs.len(), area.width() - 12.0, cell.x);
        let rows = favs.len().div_ceil(cols).max(1);
        let body = if favs.is_empty() { 210.0 } else { cols as f32 * cell.x };
        let size = vec2(GRIP + body, rows as f32 * cell.y);

        // はじめは、左上の指標の名前にかからない所に置く
        let mut at = match self.s.fav_pos {
            Some(f) => place(area, self.fav_size, f),
            None => pos2(area.center().x - self.fav_size.x / 2.0, area.top() + if self.narrow { 84.0 } else { 34.0 }),
        };
        // リプレイの操作バーと重なるときは、その下によける
        if self.replay.is_some() {
            if let Some(rp) = egui::AreaState::load(ctx, egui::Id::unique("replaybar")).map(|s| s.rect()) {
                if rp.intersects(Rect::from_min_size(at, self.fav_size)) {
                    at.y = rp.bottom() + 6.0;
                }
            }
        }
        let mut pick = None;
        let mut edit: Option<(usize, i32)> = None;
        let mut moved = None;
        let mut hide = false;
        let out = egui::Area::new(egui::Id::unique("favbar")).order(egui::Order::Middle).fixed_pos(at).constrain_to(area).show(ctx, |ui| {
            egui::Frame::popup(ui.style()).inner_margin(3.0).show(ui, |ui| {
                let (r, _) = ui.allocate_exact_size(size, Sense::hover());
                let gr = Rect::from_min_size(r.min, vec2(GRIP, size.y));
                let grip = ui.interact(gr, egui::Id::unique("favgrip"), Sense::click_and_drag()).on_hover_cursor(egui::CursorIcon::Grab);
                let gc = if grip.hovered() || grip.dragged() { th.text } else { th.dim };
                for y in [-5.0, 0.0, 5.0] {
                    for x in [-2.5, 2.5] {
                        ui.painter().circle_filled(gr.center() + vec2(x - 1.0, y), 1.2, gc);
                    }
                }
                if grip.dragged() {
                    moved = Some(grip.drag_delta());
                }
                grip.context_menu(|ui| {
                    if ui.button(t("このバーを隠す(左の☆で戻せます)", "Hide this bar (star on the left brings it back)")).clicked() {
                        hide = true;
                        ui.close();
                    }
                });
                grip.on_hover_text(t("つかんで動かす", "Drag to move"));
                if favs.is_empty() {
                    ui.painter().text(pos2(r.left() + GRIP + 4.0, r.center().y), Align2::LEFT_CENTER, t("左の道具の一覧の☆で追加", "Add tools with the star"), egui::FontId::proportional(12.5), th.dim);
                }
                for (k, &tool) in favs.iter().enumerate() {
                    let c = Rect::from_min_size(r.min + vec2(GRIP + (k % cols) as f32 * cell.x, (k / cols) as f32 * cell.y), cell).shrink(1.0);
                    let resp = ui.interact(c, egui::Id::unique(("fav", tool.name())), Sense::click());
                    let col = back(ui, c, &resp, self.tool == tool, th);
                    let num = !self.coarse && k < NUMS.len();
                    tool_icon(ui.painter(), if num { c.translate(vec2(-3.0, -1.0)) } else { c }, tool, col);
                    if num {
                        ui.painter().text(c.right_bottom() + vec2(-2.0, 0.0), Align2::RIGHT_BOTTOM, (k + 1).to_string(), egui::FontId::monospace(9.0), col);
                    }
                    if resp.clicked() {
                        pick = Some(tool);
                    }
                    resp.context_menu(|ui| {
                        ui.label(egui::RichText::new(tool.short()).color(th.dim).size(11.0));
                        for (d, label, ok) in [(-1, t("前へ", "Move earlier"), k > 0), (1, t("後ろへ", "Move later"), k + 1 < favs.len()), (0, t("お気に入りから外す", "Remove from favorites"), true)] {
                            if ui.add_enabled(ok, egui::Button::new(label)).clicked() {
                                edit = Some((k, d));
                                ui.close();
                            }
                        }
                    });
                    let keys = if num { format!("{} / {}", k + 1, hotkey(tool).name()) } else { hotkey(tool).name().to_string() };
                    resp.on_hover_text(format!("{}  {keys}\n{}", tool.short(), t("右クリックで並べかえ・外す", "Right-click to reorder or remove")));
                }
            });
        });
        self.fav_size = out.response.rect.size();
        if let Some(d) = moved {
            self.s.fav_pos = Some(ratio(area, self.fav_size, out.response.rect.min + d));
        }
        if let Some(tool) = pick {
            self.arm(tool);
        }
        match edit {
            Some((k, 0)) => drop(self.s.favs.remove(k)),
            Some((k, d)) => self.s.favs.swap(k, (k as i32 + d) as usize),
            None => {}
        }
        if hide {
            self.s.fav_bar = Some(false);
        }
    }
}

fn note_custom(ui: &mut Ui, th: &Theme) {
    ui.label(egui::RichText::new(t("好きな色", "Any color")).color(th.dim).size(11.0));
}

/// 「押すと一覧が開く」の印(右下の小さな三角)
fn more_mark(ui: &Ui, r: Rect, col: Color32) {
    let q = r.right_bottom() - vec2(2.0, 3.0);
    ui.painter().add(egui::Shape::convex_polygon(vec![q, q - vec2(5.0, 0.0), q - vec2(0.0, 5.0)], col, Stroke::NONE));
}

fn star(p: &egui::Painter, c: Pos2, size: f32, col: Color32, fill: bool) {
    let pts: Vec<Pos2> = (0..10).map(|k| {
        let a = std::f32::consts::PI * (k as f32 / 5.0 - 0.5);
        c + egui::Vec2::angled(a) * if k % 2 == 0 { size } else { size * 0.45 }
    }).collect();
    if fill {
        let mut m = egui::Mesh::default();
        m.colored_vertex(c, col);
        for q in &pts {
            m.colored_vertex(*q, col);
        }
        for k in 0..10 {
            m.add_triangle(0, k + 1, (k + 1) % 10 + 1);
        }
        p.add(m);
    }
    p.add(egui::Shape::closed_line(pts, Stroke::new(1.2, col)));
}

#[derive(Clone, Copy, PartialEq)]
enum Opt { Magnet, Keep, Lock, Hide, Reveal, Wipe }

fn opt_icon(p: &egui::Painter, c: Pos2, o: Opt, col: Color32) {
    let s = Stroke::new(1.4, col);
    match o {
        Opt::Magnet => {
            let s = Stroke::new(1.6, col);
            let arc: Vec<Pos2> = (0..=10).map(|k| {
                let a = std::f32::consts::PI * k as f32 / 10.0;
                c + vec2(-5.5 * a.cos(), 1.0 + 5.5 * a.sin())
            }).collect();
            p.line(arc, s);
            p.line_segment([c + vec2(-5.5, -6.0), c + vec2(-5.5, 1.0)], s);
            p.line_segment([c + vec2(5.5, -6.0), c + vec2(5.5, 1.0)], s);
        }
        Opt::Keep => {
            p.line_segment([c + vec2(-7.0, 6.0), c + vec2(3.0, -4.0)], s);
            p.line_segment([c + vec2(4.0, -6.0), c + vec2(8.0, -6.0)], s);
            p.line_segment([c + vec2(6.0, -8.0), c + vec2(6.0, -4.0)], s);
            p.line_segment([c + vec2(4.0, 5.0), c + vec2(8.0, 5.0)], s);
            p.line_segment([c + vec2(6.0, 3.0), c + vec2(6.0, 7.0)], s);
        }
        Opt::Lock => {
            p.rect_stroke(Rect::from_center_size(c + vec2(0.0, 2.5), vec2(12.0, 9.0)), 1.0, s, StrokeKind::Middle);
            let arc: Vec<Pos2> = (0..=8).map(|k| {
                let a = std::f32::consts::PI * (1.0 + k as f32 / 8.0);
                c + vec2(3.5 * a.cos(), -2.0 + 4.5 * a.sin())
            }).collect();
            p.line(arc, s);
        }
        Opt::Hide | Opt::Reveal => {
            let eye: Vec<Pos2> = (0..=20).map(|k| {
                let a = std::f32::consts::TAU * k as f32 / 20.0;
                c + vec2(8.0 * a.cos(), 4.5 * a.sin())
            }).collect();
            p.line(eye, s);
            p.circle_filled(c, 1.8, col);
            if o == Opt::Hide {
                p.line_segment([c + vec2(-7.0, 7.0), c + vec2(7.0, -7.0)], s);
            }
        }
        Opt::Wipe => {
            p.line_segment([c + vec2(-6.5, -5.0), c + vec2(6.5, -5.0)], s);
            p.line_segment([c + vec2(-2.0, -7.5), c + vec2(2.0, -7.5)], s);
            p.line(vec![c + vec2(-5.0, -5.0), c + vec2(-4.0, 7.5), c + vec2(4.0, 7.5), c + vec2(5.0, -5.0)], s);
        }
    }
}

fn tool_icon(p: &egui::Painter, r: Rect, tool: Tool, col: Color32) {
    let c = r.center();
    let s = Stroke::new(1.4, col);
    let dot = |q: Pos2| {
        p.circle_filled(q, 2.2, col);
    };
    match tool {
        Tool::Cursor => {
            for (a, b) in [(vec2(-8.0, 0.0), vec2(-2.5, 0.0)), (vec2(2.5, 0.0), vec2(8.0, 0.0)), (vec2(0.0, -8.0), vec2(0.0, -2.5)), (vec2(0.0, 2.5), vec2(0.0, 8.0))] {
                p.line_segment([c + a, c + b], s);
            }
        }
        Tool::Trend => {
            p.line_segment([c + vec2(-7.0, 6.0), c + vec2(7.0, -6.0)], s);
            dot(c + vec2(-7.0, 6.0));
            dot(c + vec2(7.0, -6.0));
        }
        Tool::Ray => {
            p.line_segment([c + vec2(-7.0, 5.0), c + vec2(9.0, -6.0)], s);
            dot(c + vec2(-7.0, 5.0));
        }
        Tool::HLine => {
            p.line_segment([c + vec2(-9.0, 0.0), c + vec2(9.0, 0.0)], s);
            dot(c);
        }
        Tool::VLine => {
            p.line_segment([c + vec2(0.0, -9.0), c + vec2(0.0, 9.0)], s);
            dot(c);
        }
        Tool::Rect => {
            p.rect_stroke(Rect::from_center_size(c, vec2(16.0, 11.0)), 0.0, s, StrokeKind::Middle);
        }
        Tool::Channel => {
            p.line_segment([c + vec2(-8.0, 2.0), c + vec2(8.0, -7.0)], s);
            p.line_segment([c + vec2(-8.0, 8.0), c + vec2(8.0, -1.0)], s);
        }
        Tool::Fib => {
            for (k, y) in [-7.0, -2.5, 1.0, 7.0].into_iter().enumerate() {
                p.line_segment([c + vec2(-8.0, y), c + vec2(8.0, y)], Stroke::new(if k == 0 || k == 3 { 1.4 } else { 1.0 }, col));
            }
        }
        Tool::Measure => {
            p.line_segment([c + vec2(0.0, -8.0), c + vec2(0.0, 8.0)], s);
            for sy in [-1.0, 1.0] {
                p.line_segment([c + vec2(0.0, 8.0 * sy), c + vec2(-3.5, 4.0 * sy)], s);
                p.line_segment([c + vec2(0.0, 8.0 * sy), c + vec2(3.5, 4.0 * sy)], s);
            }
            p.line_segment([c + vec2(-8.0, 0.0), c + vec2(-4.0, 0.0)], s);
            p.line_segment([c + vec2(4.0, 0.0), c + vec2(8.0, 0.0)], s);
        }
        Tool::Text => {
            p.line_segment([c + vec2(-6.0, -7.0), c + vec2(6.0, -7.0)], s);
            p.line_segment([c + vec2(0.0, -7.0), c + vec2(0.0, 7.0)], s);
        }
        Tool::Arrow => {
            let (a, b) = (c + vec2(-7.0, 6.0), c + vec2(7.0, -6.0));
            p.line_segment([a, b], s);
            p.line_segment([b, b + vec2(-6.5, 0.5)], s);
            p.line_segment([b, b + vec2(-0.5, 6.5)], s);
        }
        Tool::ExtLine => {
            p.line_segment([c + vec2(-9.0, 7.0), c + vec2(9.0, -7.0)], s);
            dot(c + vec2(-3.5, 2.7));
            dot(c + vec2(3.5, -2.7));
        }
        Tool::Xabcd => {
            let pts = [c + vec2(-9.0, 6.0), c + vec2(-5.0, -7.0), c + vec2(0.0, 1.0), c + vec2(4.0, -5.0), c + vec2(9.0, 7.0)];
            p.line(pts.to_vec(), s);
            p.line_segment([pts[0], pts[2]], Stroke::new(1.0, col.gamma_multiply(0.6)));
            p.line_segment([pts[2], pts[4]], Stroke::new(1.0, col.gamma_multiply(0.6)));
        }
        Tool::Position => {
            p.rect_stroke(Rect::from_min_max(c + vec2(-7.0, -8.0), c + vec2(7.0, 1.0)), 0.0, s, StrokeKind::Middle);
            p.rect_filled(Rect::from_min_max(c + vec2(-7.0, 1.0), c + vec2(7.0, 6.0)), 0.0, col.gamma_multiply(0.55));
            p.line_segment([c + vec2(-9.0, 1.0), c + vec2(9.0, 1.0)], s);
        }
        Tool::Ellipse => {
            let pts: Vec<Pos2> = (0..=24).map(|k| {
                let a = std::f32::consts::TAU * k as f32 / 24.0;
                c + vec2(a.cos() * 8.0, a.sin() * 5.5)
            }).collect();
            p.line(pts, s);
        }
        Tool::Brush => {
            let pts: Vec<Pos2> = (0..=16).map(|k| c + vec2(-8.0 + k as f32, (k as f32 * 0.75).sin() * 4.5)).collect();
            p.line(pts, s);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_tool_is_in_one_group_with_its_own_key() {
        let all: Vec<Tool> = GROUPS.iter().flat_map(|g| g.1).copied().collect();
        assert_eq!(all.len(), 15);
        for (k, a) in all.iter().enumerate() {
            assert!(*a != Tool::Cursor && !a.short().is_empty() && !a.short().contains('('));
            assert!(!NUMS.contains(&hotkey(*a)));
            for b in &all[k + 1..] {
                assert!(a != b && hotkey(*a) != hotkey(*b), "{a:?} {b:?}");
            }
            assert_eq!(tool_for(hotkey(*a), &[], false), Some(*a));
        }
    }

    #[test]
    fn numbers_follow_the_favorites_order() {
        let favs = [Tool::Fib, Tool::HLine];
        assert_eq!(tool_for(Key::Num1, &favs, true), Some(Tool::Fib));
        assert_eq!(tool_for(Key::Num2, &favs, true), Some(Tool::HLine));
        assert_eq!(tool_for(Key::Num3, &favs, true), None);
        // バーを隠しているときは、番号が見えないので効かない
        assert_eq!(tool_for(Key::Num1, &favs, false), None);
        assert_eq!(tool_for(Key::Z, &favs, true), None);
    }

    #[test]
    fn bar_keeps_its_place_and_stays_inside() {
        let area = Rect::from_min_size(pos2(40.0, 40.0), vec2(1000.0, 600.0));
        let size = vec2(160.0, 36.0);
        let at = pos2(300.0, 200.0);
        assert!((place(area, size, ratio(area, size, at)) - at).length() < 0.01);
        // 外へ引っぱっても、窓を小さくしても、はみ出さない
        for a in [area, Rect::from_min_size(pos2(36.0, 44.0), vec2(220.0, 300.0)), Rect::from_min_size(pos2(0.0, 0.0), vec2(100.0, 20.0))] {
            let q = place(a, size, ratio(area, size, pos2(5000.0, 5000.0)));
            assert!(q.x >= a.left() && q.y >= a.top() && q.x <= (a.right() - size.x).max(a.left()) + 0.01);
        }
        assert_eq!((per_row(4, 900.0, 34.0), per_row(15, 212.0, 40.0), per_row(0, 212.0, 40.0), per_row(3, 10.0, 40.0)), (4, 4, 1, 1));
    }

    #[test]
    fn favorites_survive_old_saves_and_sync_but_the_place_stays_here() {
        let mut v = serde_json::to_value(Saved::default()).unwrap();
        for k in ["favs", "fav_bar", "fav_pos"] {
            v.as_object_mut().unwrap().remove(k);
        }
        let s: Saved = serde_json::from_value(v).unwrap();
        assert!(s.fav_bar.is_none() && s.favs.len() == 4 && s.fav_pos.is_none());
        assert!(LOCAL_KEYS.contains(&"fav_bar") && LOCAL_KEYS.contains(&"fav_pos") && !LOCAL_KEYS.contains(&"favs"));
        // 2台で別々に足したものは、両方残る
        let m = crate::merge::merge3(&json!({"favs": ["Trend"]}), &json!({"favs": ["Trend", "Fib"]}), &json!({"favs": ["Trend", "Text"]}));
        let favs: Vec<Tool> = serde_json::from_value(m["favs"].clone()).unwrap();
        assert!(favs.len() == 3 && favs.contains(&Tool::Fib) && favs.contains(&Tool::Text));
    }
}
