//! Sumi Chart: Rust だけで書いた、軽いチャートアプリ。
//! デスクトップ(macOS / Windows / Linux)ではネイティブで、スマホやほかの端末ではブラウザ(WASM)で動く。
#![cfg_attr(all(not(debug_assertions), target_os = "windows"), windows_subsystem = "windows")]

mod app;
mod chart;
mod data;
mod cloud;
mod files;
mod merge;
mod model;
mod net;
mod seal;
mod supa;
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

/// 乱数(番号づくりと、同期の印に使う)
pub fn rand_u64() -> u64 {
    let mut b = [0u8; 8];
    let _ = getrandom::getrandom(&mut b);
    u64::from_le_bytes(b)
}

/// この PC の中だけの URL か(暗号化していない http でも、外に出ない)
pub fn local_url(u: &str) -> bool {
    let Some(rest) = u.trim().strip_prefix("http://") else { return false };
    let at = rest.split(['/', '?', '#']).next().unwrap_or("");
    let host = if at.starts_with('[') { at.split_inclusive(']').next().unwrap_or("") } else { at.split(':').next().unwrap_or("") };
    !at.contains('@') && matches!(host, "127.0.0.1" | "localhost" | "[::1]")
}

/// ブラウザ版を、暗号化されない http:// で、ほかの端末から開いているか。
/// 入れた鍵やパスワードを、途中で書きかえられたページに取られるおそれがある
pub fn open_page() -> bool {
    #[cfg(target_arch = "wasm32")]
    {
        js_sys::Reflect::get(&js_sys::global(), &"isSecureContext".into()).ok().and_then(|v| v.as_bool()) == Some(false)
    }
    #[cfg(not(target_arch = "wasm32"))]
    false
}

/// 描画とアラートの番号。JSON にしてもずれないよう 2^53 より小さくする
pub fn rand_id() -> u64 {
    (rand_u64() >> 11).max(1)
}

/// ブラウザ版: Firebase で配っているとき、Yahoo の中継がログインを確かめられるよう、
/// ログインの印を `__session` クッキーに置く(Firebase Hosting が関数に渡すのはこの名前だけ)
pub fn set_session_cookie(token: &str) {
    #[cfg(target_arch = "wasm32")]
    {
        let doc = js_sys::Reflect::get(&js_sys::global(), &"document".into()).ok();
        if let Some(doc) = doc.filter(|d| !d.is_undefined()) {
            let v = if token.is_empty() { "__session=; path=/; max-age=0".to_string() } else { format!("__session={token}; path=/; max-age=3600; secure; samesite=strict") };
            let _ = js_sys::Reflect::set(&doc, &"cookie".into(), &v.into());
        }
    }
    #[cfg(not(target_arch = "wasm32"))]
    let _ = token;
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
    // 設定のファイルには API キーやログインの印が入るので、この PC のほかの利用者からは開けないようにする
    #[cfg(unix)]
    if let Some(dir) = eframe::storage_dir(&name) {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::create_dir_all(&dir);
        let _ = std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700));
    }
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
