//! ブラウザ版(スマホ・タブレット含む)を配る小さなサーバー。
//! web/ の中身を返すほか、ブラウザから直接は取れない株・FXの価格を中継する。
//!
//!   sumi-serve                 この Mac だけで開く (http://127.0.0.1:4174)
//!   sumi-serve --lan           同じ Wi-Fi のスマホなどからも開けるようにする
//!   sumi-serve --port 8080 --dir path/to/web
//!   sumi-serve --key あいことば   設定の同期(/state)に合言葉を付ける
//!   sumi-serve --data path/to/sumi-state.json   同期データの保存先
//!   sumi-serve --mt5 path/to/MetaTrader5データフォルダ   MT5 の場所(ふつうは自動で見つかる)
//!   sumi-serve --no-mt5        MT5 とつながない
//!
//! /mt5/... は MetaTrader 5 との橋渡し。MT5 で SumiBridge(mt5/SumiBridge.mq5)を動かすと、
//! MT5 が持っている銘柄(FX・株・指数・商品など)の足をここ経由でチャートに出せる。
//!
//! /state は、端末どうしで設定(画面の並び・指標・リスト・描画・アラート)をそろえるための置き場。
//! GET で読み、POST で書く。POST の "base" に前に読んだ saved_at を入れると、その版のままのときだけ書く
//! (ほかの端末が先に書いていたら 409。アプリは読み直してマージする)。
//! --key を付けた場合は X-Sumi-Key ヘッダーが一致したときだけ通す。

mod mt5;

use std::io::Read;
use std::path::{Path, PathBuf};

const UPSTREAM: &str = "https://query1.finance.yahoo.com/";

fn content_type(p: &Path) -> &'static str {
    match p.extension().and_then(|e| e.to_str()).unwrap_or("") {
        "html" => "text/html; charset=utf-8",
        "js" => "text/javascript",
        "wasm" => "application/wasm",
        "json" => "application/json",
        "css" => "text/css",
        "png" => "image/png",
        "svg" => "image/svg+xml",
        _ => "application/octet-stream",
    }
}

pub(crate) fn respond(req: tiny_http::Request, status: u16, ctype: &str, body: Vec<u8>) {
    let header = tiny_http::Header::from_bytes("Content-Type", ctype).unwrap();
    let _ = req.respond(tiny_http::Response::from_data(body).with_status_code(status).with_header(header));
}

fn proxy(rest: &str) -> Result<Vec<u8>, (u16, String)> {
    // 中継するのは価格チャートの取得だけ。ほかの宛先には使えないようにする
    let ok = rest.starts_with("v8/finance/chart/") && !rest.contains("..") && !rest.contains('@') && !rest.contains("//");
    if !ok {
        return Err((403, "not allowed".into()));
    }
    let mut res = ureq::get(&format!("{UPSTREAM}{rest}"))
        .header("User-Agent", "Mozilla/5.0 (sumi-chart)")
        .config()
        .http_status_as_error(false)
        .timeout_global(Some(std::time::Duration::from_secs(15)))
        .build()
        .call()
        .map_err(|e| (502, e.to_string()))?;
    let status = res.status().as_u16();
    let mut body = Vec::new();
    res.body_mut().as_reader().take(32 * 1024 * 1024).read_to_end(&mut body).map_err(|e| (502, e.to_string()))?;
    if status == 200 { Ok(body) } else { Err((status, String::from_utf8_lossy(&body).to_string())) }
}

pub(crate) fn header<'a>(req: &'a tiny_http::Request, name: &str) -> Option<&'a str> {
    req.headers().iter().find(|h| h.field.as_str().as_str().eq_ignore_ascii_case(name)).map(|h| h.value.as_str())
}

/// 長さが同じなら、どこが違っても同じ時間で比べる
pub(crate) fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

const STATE_MAX: usize = 16 * 1024 * 1024;

fn state(mut req: tiny_http::Request, file: &Path, key: &Option<String>, lock: &std::sync::Mutex<()>) {
    if let Some(k) = key {
        if !header(&req, "X-Sumi-Key").is_some_and(|v| same(v, k)) {
            return respond(req, 401, "text/plain; charset=utf-8", "合言葉が違います".into());
        }
    }
    let _guard = lock.lock();
    if *req.method() == tiny_http::Method::Get {
        match std::fs::read(file) {
            Ok(body) => respond(req, 200, "application/json", body),
            Err(_) => respond(req, 404, "text/plain; charset=utf-8", "まだ何も保存されていません".into()),
        }
    } else {
        let mut body = Vec::new();
        if req.as_reader().take(STATE_MAX as u64 + 1).read_to_end(&mut body).is_err() || body.len() > STATE_MAX {
            return respond(req, 413, "text/plain", b"too large".to_vec());
        }
        let Ok(env) = serde_json::from_slice::<serde_json::Value>(&body) else {
            return respond(req, 400, "text/plain", b"json object expected".to_vec());
        };
        if !env.is_object() {
            return respond(req, 400, "text/plain", b"json object expected".to_vec());
        }
        // "base" があれば、前に読んだ版と今の版が同じときだけ書く(ほかの端末が先に書いていたら 409)
        if let Some(base) = env.get("base") {
            let now = std::fs::read(file).ok().and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok()).and_then(|v| v["saved_at"].as_i64());
            if now != base.as_i64() {
                return respond(req, 409, "text/plain; charset=utf-8", "ほかの端末が先に書いています".into());
            }
        }
        let tmp = file.with_extension("tmp");
        match std::fs::write(&tmp, &body).and_then(|_| std::fs::rename(&tmp, file)) {
            Ok(()) => respond(req, 200, "application/json", b"{\"ok\":true}".to_vec()),
            Err(e) => respond(req, 500, "text/plain; charset=utf-8", e.to_string().into_bytes()),
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let value = |k: &str| args.iter().position(|a| a == k).and_then(|i| args.get(i + 1)).cloned();
    let port: u16 = value("--port").and_then(|p| p.parse().ok()).unwrap_or(4174);
    let lan = args.iter().any(|a| a == "--lan");
    let dir = value("--dir").map(PathBuf::from).unwrap_or_else(|| {
        let near_exe = std::env::current_exe().ok().and_then(|p| p.parent().map(|d| d.join("web")));
        match near_exe {
            Some(p) if p.join("index.html").exists() => p,
            _ => PathBuf::from("web"),
        }
    });
    if !dir.join("index.html").exists() {
        eprintln!("{} に index.html がありません。先に ./build-web.sh を実行するか、--dir で web フォルダを指定してください。", dir.display());
        std::process::exit(1);
    }
    let key = value("--key").filter(|k| !k.is_empty());
    // 既定では web フォルダの隣に置く(どこから起動しても同じ場所になるように)
    let data = value("--data").map(PathBuf::from).unwrap_or_else(|| dir.canonicalize().ok().and_then(|d| d.parent().map(|p| p.join("sumi-state.json"))).unwrap_or_else(|| PathBuf::from("sumi-state.json")));
    let lock = std::sync::Arc::new(std::sync::Mutex::new(()));
    // MT5 から受け取った足の置き場(同期データの隣)
    let mt5_dir = data.parent().map(|p| p.join("sumi-mt5")).unwrap_or_else(|| PathBuf::from("sumi-mt5"));
    println!("MT5 のデータの保存先: {}", mt5_dir.display());
    let mt5 = std::sync::Arc::new(std::sync::Mutex::new(mt5::Store::new(mt5_dir)));
    // MT5 が入っていれば、送信プログラムを入れて、ファイル経由でつなぐ(--no-mt5 で止められる)
    let terminal = value("--mt5").map(PathBuf::from).or_else(mt5::find_terminal).filter(|_| !args.iter().any(|a| a == "--no-mt5"));
    match terminal {
        Some(t) => {
            println!("MT5 を見つけました: {}", t.display());
            let store = mt5.clone();
            std::thread::spawn(move || {
                println!("{}", mt5::install(&t));
                mt5::file_bridge(store, t.join("MQL5").join("Files"));
            });
        }
        None => println!("MT5 は見つかりませんでした(--mt5 <MT5 のデータフォルダ> で指定できます)"),
    }
    let host = if lan { "0.0.0.0" } else { "127.0.0.1" };
    let server = match tiny_http::Server::http((host, port)) {
        Ok(s) => std::sync::Arc::new(s),
        Err(e) => {
            eprintln!("ポート {port} を開けません: {e}");
            std::process::exit(1);
        }
    };
    println!("Sumi Chart を配信中: http://127.0.0.1:{port}");
    if lan {
        println!("同じネットワークの端末からは http://<このパソコンのIPアドレス>:{port} で開けます");
        if key.is_none() {
            println!("注意: --key がないので、同じネットワークの誰でも同期データ(/state)を読み書きできます");
        }
    }
    println!("同期データの保存先: {}", data.display());
    let root = dir.canonicalize().unwrap_or(dir);
    let mut workers = Vec::new();
    for _ in 0..8 {
        let (server, root, key, data, lock, mt5) = (server.clone(), root.clone(), key.clone(), data.clone(), lock.clone(), mt5.clone());
        workers.push(std::thread::spawn(move || loop {
            let Ok(req) = server.recv() else { break };
            let url = req.url().to_string();
            let path = url.split('?').next().unwrap_or("/").to_string();
            let is_get = *req.method() == tiny_http::Method::Get;
            if path == "/state" && (is_get || *req.method() == tiny_http::Method::Post || *req.method() == tiny_http::Method::Put) {
                state(req, &data, &key, &lock);
            } else if path.starts_with("/mt5/") {
                mt5::handle(req, &url, &mt5, &key);
            } else if !is_get {
                respond(req, 405, "text/plain", b"GET only".to_vec());
            } else if let Some(rest) = url.strip_prefix("/yahoo/") {
                match proxy(rest) {
                    Ok(body) => respond(req, 200, "application/json", body),
                    Err((code, msg)) => respond(req, code, "text/plain; charset=utf-8", msg.into_bytes()),
                }
            } else {
                let rel = path.trim_start_matches('/');
                let file = root.join(if rel.is_empty() { "index.html" } else { rel });
                // web フォルダの外は返さない
                match file.canonicalize().ok().filter(|f| f.starts_with(&root) && f.is_file()).and_then(|f| std::fs::read(&f).ok().map(|b| (f, b))) {
                    Some((f, body)) => respond(req, 200, content_type(&f), body),
                    None => respond(req, 404, "text/plain", b"not found".to_vec()),
                }
            }
        }));
    }
    for w in workers {
        let _ = w.join();
    }
}
