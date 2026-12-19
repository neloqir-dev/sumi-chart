//! 配色。ローソク足が江戸の米相場で生まれたことにちなみ、墨・和紙・朱・藍で組む。

use egui::Color32;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize, Default)]
pub enum ThemeKind {
    #[default]
    Sumi,
    Washi,
}

#[derive(Clone, Copy)]
pub struct Theme {
    pub dark: bool,
    pub bg: Color32,
    pub panel: Color32,
    pub raised: Color32,
    pub grid: Color32,
    pub line: Color32,
    pub text: Color32,
    pub dim: Color32,
    pub accent: Color32,
    pub up: Color32,
    pub down: Color32,
}

const fn rgb(r: u8, g: u8, b: u8) -> Color32 {
    Color32::from_rgb(r, g, b)
}

impl Theme {
    /// jp_candles: 陽線を朱、陰線を藍にする(日本式)。false なら陽線が緑、陰線が朱(欧米式)。
    pub fn new(kind: ThemeKind, jp_candles: bool) -> Self {
        let mut t = match kind {
            ThemeKind::Sumi => Theme {
                dark: true,
                bg: rgb(21, 19, 17),
                panel: rgb(28, 25, 22),
                raised: rgb(40, 36, 31),
                grid: rgb(36, 33, 29),
                line: rgb(58, 53, 46),
                text: rgb(230, 223, 208),
                dim: rgb(146, 137, 121),
                accent: rgb(224, 165, 38),
                up: rgb(226, 88, 62),
                down: rgb(74, 134, 197),
            },
            ThemeKind::Washi => Theme {
                dark: false,
                bg: rgb(245, 240, 229),
                panel: rgb(236, 229, 214),
                raised: rgb(224, 215, 197),
                grid: rgb(229, 221, 205),
                line: rgb(200, 189, 168),
                text: rgb(38, 33, 28),
                dim: rgb(120, 111, 97),
                accent: rgb(168, 104, 18),
                up: rgb(196, 62, 40),
                down: rgb(42, 92, 156),
            },
        };
        if !jp_candles {
            t.down = t.up;
            t.up = if t.dark { rgb(79, 168, 139) } else { rgb(40, 128, 100) };
        }
        t
    }

    /// 足と背景の色を、好みの色で上書きする
    pub fn with_custom(mut self, candles: Option<([u8; 3], [u8; 3])>, bg: Option<[u8; 3]>) -> Self {
        if let Some((up, down)) = candles {
            self.up = rgb(up[0], up[1], up[2]);
            self.down = rgb(down[0], down[1], down[2]);
        }
        if let Some(b) = bg {
            self.bg = rgb(b[0], b[1], b[2]);
            // 背景に合わせて、目盛り線を少しだけ浮かせる
            let lum = (b[0] as u32 * 3 + b[1] as u32 * 6 + b[2] as u32) / 10;
            let d: i32 = if lum < 128 { 14 } else { -14 };
            let sh = |v: u8| (v as i32 + d).clamp(0, 255) as u8;
            self.grid = rgb(sh(b[0]), sh(b[1]), sh(b[2]));
        }
        self
    }

    pub fn apply(&self, ctx: &egui::Context) {
        let mut v = if self.dark { egui::Visuals::dark() } else { egui::Visuals::light() };
        v.panel_fill = self.panel;
        v.window_fill = self.panel;
        v.extreme_bg_color = self.bg;
        v.faint_bg_color = self.raised;
        v.override_text_color = Some(self.text);
        v.window_stroke = egui::Stroke::new(1.0, self.line);
        v.window_corner_radius = egui::CornerRadius::same(3);
        v.menu_corner_radius = egui::CornerRadius::same(3);
        v.selection.bg_fill = self.accent.gamma_multiply(0.35);
        v.selection.stroke = egui::Stroke::new(1.0, self.accent);
        v.hyperlink_color = self.accent;
        let r = egui::CornerRadius::same(2);
        for (w, fill) in [
            (&mut v.widgets.noninteractive, self.panel),
            (&mut v.widgets.inactive, self.raised),
            (&mut v.widgets.hovered, self.line),
            (&mut v.widgets.active, self.line),
            (&mut v.widgets.open, self.raised),
        ] {
            w.corner_radius = r;
            w.bg_fill = fill;
            w.weak_bg_fill = fill;
            w.bg_stroke = egui::Stroke::new(1.0, self.line);
            w.fg_stroke = egui::Stroke::new(1.0, self.text);
        }
        v.widgets.noninteractive.fg_stroke.color = self.dim;
        v.widgets.inactive.bg_stroke = egui::Stroke::NONE;
        v.widgets.inactive.weak_bg_fill = Color32::TRANSPARENT;
        v.widgets.hovered.bg_stroke = egui::Stroke::new(1.0, self.accent);
        ctx.set_visuals(v);
    }
}

/// 線や目印に要る、背景とのコントラスト
pub const LINE_MIN: f32 = 2.2;
/// 小さい文字に要る、背景とのコントラスト
pub const TEXT_MIN: f32 = 3.5;

fn luminance(c: Color32) -> f32 {
    let f = |v: u8| (v as f32 / 255.0).powi(2);
    0.2126 * f(c.r()) + 0.7152 * f(c.g()) + 0.0722 * f(c.b())
}

fn contrast(a: Color32, b: Color32) -> f32 {
    let (x, y) = (luminance(a), luminance(b));
    (x.max(y) + 0.05) / (x.min(y) + 0.05)
}

/// 指標や描画の色を、いまの背景の上で見えるところまで暗く(暗い背景なら明るく)する。
/// もともと見える色はそのまま。半分より薄い色は、わざと薄くしたものなので触らない
pub fn ink(c: [u8; 4], bg: Color32, min: f32) -> Color32 {
    if c[3] < 128 || contrast(c32([c[0], c[1], c[2], 255]), bg) >= min {
        return c32(c);
    }
    let to = if luminance(bg) > 0.18 { 0.0 } else { 255.0 };
    let mix = |k: f32| c32([c[0], c[1], c[2], 255].map(|v| (v as f32 + (to - v as f32) * k).round() as u8));
    let k = (1..=20).map(|i| i as f32 / 20.0).find(|k| contrast(mix(*k), bg) >= min).unwrap_or(1.0);
    let m = mix(k);
    c32([m.r(), m.g(), m.b(), c[3]])
}

pub fn c32(c: [u8; 4]) -> Color32 {
    Color32::from_rgba_unmultiplied(c[0], c[1], c[2], c[3])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colours_stay_visible_on_any_background() {
        for kind in [ThemeKind::Sumi, ThemeKind::Washi] {
            let bg = Theme::new(kind, true).bg;
            for c in [[230, 223, 208, 255], [224, 165, 38, 255], [24, 22, 20, 255], [255, 255, 255, 255], [0, 0, 0, 255]] {
                for min in [LINE_MIN, TEXT_MIN] {
                    let o = ink(c, bg, min);
                    assert!(contrast(o, bg) >= min, "{c:?} on {bg:?}: {o:?}");
                }
            }
            // 見える色と、わざと薄くした色は変えない
            assert_eq!(ink([196, 62, 40, 255], bg, LINE_MIN), c32([196, 62, 40, 255]));
            assert_eq!(ink([230, 223, 208, 40], bg, LINE_MIN), c32([230, 223, 208, 40]));
        }
    }
}
