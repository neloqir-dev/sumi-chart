//! Sumi Chart: Rust だけで書いた、軽いチャートアプリ。
//! デスクトップ(macOS / Windows / Linux)ではネイティブで、スマホやほかの端末ではブラウザ(WASM)で動く。
#![cfg_attr(all(not(debug_assertions), target_os = "windows"), windows_subsystem = "windows")]

mod app;
mod chart;
mod data;
mod model;
mod net;
mod theme;

use std::sync::atomic::{AtomicBool, Ordering};

pub static JA: AtomicBool = AtomicBool::new(true);

/// 表示言語が日本語か(設定で英語に切り替えられる)
pub fn is_ja() -> bool {
    JA.load(Ordering::Relaxed)
}

/// 設定に合わせて日本語か英語の表記を返す
pub fn t(ja: &'static str, en: &'static str) -> &'static str {
    if is_ja() { ja } else { en }
}

/// 現在時刻(UTCミリ秒)
pub fn now_ms() -> i64 {
    #[cfg(not(target_arch = "wasm32"))]
    {
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
    }
    #[cfg(target_arch = "wasm32")]
    {
        js_sys::Date::now() as i64
    }
}

/// 設定の置き場の名前。`--profile fx` のように起動すると、設定を別に持つ窓になる
#[cfg(not(target_arch = "wasm32"))]
pub fn clean_profile(s: &str) -> String {
    s.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_').take(32).collect()
}

#[cfg(not(target_arch = "wasm32"))]
fn main() -> eframe::Result {
    let args: Vec<String> = std::env::args().collect();
    let profile = args.iter().position(|a| a == "--profile").and_then(|i| args.get(i + 1)).map(|p| clean_profile(p)).unwrap_or_default();
    let (name, title) = if profile.is_empty() { ("sumi-chart".to_string(), "Sumi Chart".to_string()) } else { (format!("sumi-chart-{profile}"), format!("Sumi Chart — {profile}")) };
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_inner_size([1280.0, 800.0]).with_min_inner_size([420.0, 320.0]).with_title(title),
        ..Default::default()
    };
    eframe::run_native(
        &name,
        options,
        Box::new(|cc| {
            Ok(Box::new(app::App::new(cc)))
        }),
    )
}

#[cfg(target_arch = "wasm32")]
fn main() {
    use eframe::wasm_bindgen::JsCast as _;
    wasm_bindgen_futures::spawn_local(async {
        let canvas = web_sys::window()
            .and_then(|w| w.document())
            .and_then(|d| d.get_element_by_id("sumi_canvas"))
            .and_then(|e| e.dyn_into::<web_sys::HtmlCanvasElement>().ok())
            .expect("canvas #sumi_canvas がありません");
        let res = eframe::WebRunner::new().start(canvas, eframe::WebOptions::default(), Box::new(|cc| Ok(Box::new(app::App::new(cc))))).await;
        if let Err(e) = res {
            web_sys::console::error_1(&e);
        }
    });
}
