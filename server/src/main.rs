//! ブラウザ版(スマホ・タブレット含む)を配る小さなサーバー。
//! web/ の中身を返すほか、ブラウザから直接は取れない株・FXの価格を中継する。
//!
//!   sumi-serve                 この Mac だけで開く (http://127.0.0.1:4174)
//!   sumi-serve --lan           同じ Wi-Fi のスマホなどからも開けるようにする(通信は暗号化されない。
//!                              --key がなければ、ほかの端末からは同期と MT5 を使えない)
//!   sumi-serve --port 8080 --dir path/to/web
//!   sumi-serve --key あいことば   設定の同期(/state)に合言葉を付ける
//!   sumi-serve --host mac.example.net   この名前で開くのを許す(--key を付けないとき)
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
//! 付けない場合は、ほかのサイトのページから勝手に読み書きされないよう、開いているページの場所(Origin)と
//! 開いた名前(Host)を確かめる。

mod clock;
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

/// 価格チャートの取得か。"%2e%2e" のように書きかえた上のフォルダへの移動も通さない
fn chart_only(rest: &str) -> bool {
    let path = rest.split(['?', '#']).next().unwrap_or("").to_ascii_lowercase().replace("%2e", ".");
    path.starts_with("v8/finance/chart/") && !path.contains("..") && !path.contains("%2f") && !path.contains("%5c") && !path.contains(['\\', '@']) && !rest.contains("//")
}

fn proxy(rest: &str) -> Result<Vec<u8>, (u16, String)> {
    // 中継するのは価格チャートの取得だけ。ほかの宛先には使えないようにする
    if !chart_only(rest) {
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

/// host:port から名前だけを取り出す
fn host_name(h: &str) -> String {
    let h = h.trim().to_ascii_lowercase();
    match h.strip_prefix('[') {
        Some(v6) => v6.split(']').next().unwrap_or("").to_string(),
        None => h.split(':').next().unwrap_or("").to_string(),
    }
}

/// 合言葉なしで、同期データや MT5 を使わせてよい相手か。
/// - ほかのサイトのページが裏で送ってきたもの(Origin が違う・cross-site)は通さない
/// - 自分の持っているドメインをこの PC に向けて同じサイトのふりをする手口もあるので、名前も確かめる。
///   localhost と IP アドレスのほかは、--host で許したものだけ
fn trusted(origin: Option<&str>, site: Option<&str>, host: Option<&str>, allow: &[String]) -> bool {
    let name = host_name(host.unwrap_or(""));
    if name.is_empty() || site.is_some_and(|s| s.eq_ignore_ascii_case("cross-site")) {
        return false;
    }
    if let Some(o) = origin {
        let at = o.split("://").nth(1).unwrap_or("");
        if !host.is_some_and(|h| h.trim().eq_ignore_ascii_case(at)) {
            return false;
        }
    }
    name.parse::<std::net::IpAddr>().is_ok() || name == "localhost" || name.ends_with(".localhost") || allow.iter().any(|a| a.eq_ignore_ascii_case(&name))
}

/// 同じ PC からつないできたか
fn near(a: &std::net::SocketAddr) -> bool {
    a.ip().to_canonical().is_loopback()
}

/// 通してよければ None。だめなら (番号, 理由)
pub(crate) fn refuse(req: &tiny_http::Request, gate: &Gate) -> Option<(u16, &'static str)> {
    match &gate.key {
        Some(k) => (!header(req, "X-Sumi-Key").is_some_and(|v| same(v, k))).then_some((401, "合言葉が違います")),
        // 合言葉がないなら、この PC からだけ。--lan で開いていても、ほかの端末には同期データと MT5 を渡さない
        None if !req.remote_addr().is_some_and(near) => Some((403, "ほかの端末から使うには、sumi-serve を --key で合言葉を付けて動かしてください")),
        None => (!trusted(header(req, "Origin"), header(req, "Sec-Fetch-Site"), header(req, "Host"), &gate.hosts)).then_some((403, "この開き方では使えません。sumi-serve に --key で合言葉を付けるか、--host で今の名前を許してください")),
    }
}

/// 入り口の決まり: 合言葉と、合言葉なしのときに許す名前
#[derive(Clone, Default)]
pub(crate) struct Gate {
    key: Option<String>,
    hosts: Vec<String>,
}

/// 中身が暗号化されているか(アプリの設定で合言葉を決めたとき)
fn sealed(env: &serde_json::Value) -> bool {
    env["data"].get("sumi_enc").is_some()
}

/// 暗号化したあとに、暗号化する前の控えが平文で残らないようにする
fn drop_plain_copy(bak: &Path) {
    if std::fs::read(bak).ok().and_then(|b| serde_json::from_slice(&b).ok()).is_some_and(|v| !sealed(&v)) {
        let _ = std::fs::remove_file(bak);
    }
}

const STATE_MAX: usize = 16 * 1024 * 1024;

fn state(mut req: tiny_http::Request, file: &Path, gate: &Gate, lock: &std::sync::Mutex<()>) {
    if let Some((code, why)) = refuse(&req, gate) {
        return respond(req, code, "text/plain; charset=utf-8", why.into());
    }
    if *req.method() == tiny_http::Method::Get {
        let got = {
            let _guard = lock.lock();
            std::fs::read(file)
        };
        match got {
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
        // 本文を受け取り終えてから鍵を取る(遅い相手が、ほかの端末の同期を待たせないように)
        let _guard = lock.lock();
        // "base" があれば、前に読んだ版と今の版が同じときだけ書く(ほかの端末が先に書いていたら 409)
        if let Some(base) = env.get("base") {
            let now = std::fs::read(file).ok().and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok()).and_then(|v| v["saved_at"].as_i64());
            if now != base.as_i64() {
                return respond(req, 409, "text/plain; charset=utf-8", "ほかの端末が先に書いています".into());
            }
        } else if file.exists() {
            // 確かめずに上書きするときは、前の中身を1つだけ残しておく
            let _ = std::fs::copy(file, file.with_extension("bak"));
        }
        let tmp = file.with_extension("tmp");
        match std::fs::write(&tmp, &body).and_then(|_| std::fs::rename(&tmp, file)) {
            Ok(()) => {
                if sealed(&env) {
                    drop_plain_copy(&file.with_extension("bak"));
                }
                respond(req, 200, "application/json", b"{\"ok\":true}".to_vec())
            }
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
    let hosts: Vec<String> = args.iter().zip(args.iter().skip(1)).filter(|(a, _)| *a == "--host").map(|(_, v)| host_name(v)).collect();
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
            let files = t.join("MQL5").join("Files");
            // 入れ替えのコンパイルを待たずにつなぐ(前の版の EA とも話せる)
            std::thread::spawn(move || println!("{}", mt5::install(&t)));
            std::thread::spawn(move || mt5::file_bridge(store, files));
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
            println!("--key がないので、ほかの端末からはチャートだけ見られます(同期と MT5 は、この PC だけ)");
        }
        println!("注意: --lan の通信は暗号化されません。家など信頼できるネットワークだけで使ってください。");
        println!("      http:// で開いた画面には、AI の API キーや Firebase・Supabase のパスワードを入れないでください");
    }
    println!("同期データの保存先: {}", data.display());
    let site = Site { root: dir.canonicalize().unwrap_or(dir), gate: Gate { key, hosts }, data, lock, mt5 };
    for w in serve(server, std::sync::Arc::new(site), 8) {
        let _ = w.join();
    }
}

/// 受け答えに使うもの一式
struct Site {
    root: PathBuf,
    gate: Gate,
    data: PathBuf,
    lock: std::sync::Arc<std::sync::Mutex<()>>,
    mt5: std::sync::Arc<std::sync::Mutex<mt5::Store>>,
}

/// 本文が付いているか。tiny_http は、読まずに断っても、閉じるときに本文の残りを待つ
fn has_body(req: &tiny_http::Request) -> bool {
    req.body_length().is_some_and(|n| n > 0) || header(req, "Transfer-Encoding").is_some()
}

/// n 本で受ける。本文が付いたものは別に1本立てて受け取る
/// (途中で止まった送り手が何人いても、ほかの人のページや値段が止まらないように)
fn serve(server: std::sync::Arc<tiny_http::Server>, site: std::sync::Arc<Site>, n: usize) -> Vec<std::thread::JoinHandle<()>> {
    (0..n)
        .map(|_| {
            let (server, site) = (server.clone(), site.clone());
            std::thread::spawn(move || {
                while let Ok(req) = server.recv() {
                    if has_body(&req) {
                        let site = site.clone();
                        // 立てられないほど混んでいたら、その1件だけをあきらめる
                        let _ = std::thread::Builder::new().spawn(move || answer(req, &site));
                    } else {
                        answer(req, &site);
                    }
                }
            })
        })
        .collect()
}

fn answer(req: tiny_http::Request, site: &Site) {
    let url = req.url().to_string();
    let path = url.split('?').next().unwrap_or("/").to_string();
    let is_get = *req.method() == tiny_http::Method::Get;
    if path == "/state" && (is_get || *req.method() == tiny_http::Method::Post || *req.method() == tiny_http::Method::Put) {
        state(req, &site.data, &site.gate, &site.lock);
    } else if path.starts_with("/mt5/") {
        mt5::handle(req, &url, &site.mt5, &site.gate);
    } else if !is_get {
        respond(req, 405, "text/plain", b"GET only".to_vec());
    } else if let Some(rest) = url.strip_prefix("/yahoo/") {
        match proxy(rest) {
            Ok(body) => respond(req, 200, "application/json", body),
            Err((code, msg)) => respond(req, code, "text/plain; charset=utf-8", msg.into_bytes()),
        }
    } else {
        let rel = path.trim_start_matches('/');
        let file = site.root.join(if rel.is_empty() { "index.html" } else { rel });
        // web フォルダの外は返さない
        match file.canonicalize().ok().filter(|f| f.starts_with(&site.root) && f.is_file()).and_then(|f| std::fs::read(&f).ok().map(|b| (f, b))) {
            Some((f, body)) => respond(req, 200, content_type(&f), body),
            None => respond(req, 404, "text/plain", b"not found".to_vec()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn other_sites_are_kept_out() {
        let allow = vec!["mac.example.net".to_string()];
        let ok = |o, s, h| trusted(o, s, h, &allow);
        // アプリ版(Origin なし)・sumi-serve が配ったページ
        assert!(ok(None, None, Some("127.0.0.1:4174")));
        assert!(ok(Some("http://127.0.0.1:4174"), Some("same-origin"), Some("127.0.0.1:4174")));
        assert!(ok(Some("http://192.168.1.5:4174"), None, Some("192.168.1.5:4174")));
        assert!(ok(Some("http://[::1]:4174"), None, Some("[::1]:4174")));
        assert!(ok(None, None, Some("localhost:4174")) && ok(None, None, Some("sumi.localhost:4174")));
        assert!(ok(Some("https://mac.example.net"), None, Some("mac.example.net")));
        // 同じネットワークのだれかが名乗れる名前は、--host で許すまで通さない
        assert!(!ok(None, None, Some("macbook.local:4174")) && !ok(None, None, Some("macbook:4174")));
        // ほかのサイトのページ・別のポートのページ・乗っ取ったドメイン
        assert!(!ok(Some("https://evil.example"), Some("cross-site"), Some("127.0.0.1:4174")));
        assert!(!ok(Some("http://127.0.0.1:3000"), Some("same-site"), Some("127.0.0.1:4174")));
        assert!(!ok(None, Some("cross-site"), Some("127.0.0.1:4174")));
        assert!(!ok(Some("http://evil.example:4174"), Some("same-origin"), Some("evil.example:4174")));
        assert!(!ok(Some("null"), None, Some("127.0.0.1:4174")) && !ok(None, None, None));
    }

    #[test]
    fn only_this_pc_without_a_key() {
        let at = |s: &str| near(&s.parse().unwrap());
        assert!(at("127.0.0.1:5000") && at("[::1]:5000") && at("[::ffff:127.0.0.1]:5000"));
        assert!(!at("192.168.1.8:5000") && !at("[fe80::1]:5000") && !at("[::ffff:192.168.1.8]:5000"));
    }

    #[test]
    fn relay_is_for_charts_only() {
        assert!(chart_only("v8/finance/chart/USDJPY%3DX?interval=1d&range=all") && chart_only("v8/finance/chart/BRK.B?range=1d"));
        for bad in ["v7/finance/quote", "v8/finance/chart/../../v1/x", "v8/finance/chart/%2e%2e/%2E%2E/v1/x", "v8/finance/chart/.%2e/x", "v8/finance/chart/..%2fx", "v8/finance/chart/a//b", "v8/finance/chart/@evil"] {
            assert!(!chart_only(bad), "{bad}");
        }
    }

    #[test]
    fn stalled_uploads_do_not_block_others() {
        use std::io::Write;
        let dir = std::env::temp_dir().join(format!("sumi-stall-test-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("web")).unwrap();
        std::fs::write(dir.join("web/index.html"), "ok").unwrap();
        let server = std::sync::Arc::new(tiny_http::Server::http("127.0.0.1:0").unwrap());
        let addr = server.server_addr().to_ip().unwrap();
        let site = Site {
            root: dir.join("web").canonicalize().unwrap(),
            gate: Gate::default(),
            data: dir.join("state.json"),
            lock: Default::default(),
            mt5: std::sync::Arc::new(std::sync::Mutex::new(mt5::Store::new(dir.join("mt5")))),
        };
        let workers = serve(server.clone(), std::sync::Arc::new(site), 2);
        // 大きな本文を送ると言って、途中で止まる。断られる相手(Origin 違い)や、知らない宛先でも
        let stuck: Vec<_> = (0..12)
            .map(|i| {
                let mut c = std::net::TcpStream::connect(addr).unwrap();
                let (path, extra) = [("/state", ""), ("/state", "Origin: https://evil.example\r\n"), ("/mt5/push?symbol=A&tf=H1", ""), ("/nowhere", "")][i % 4];
                write!(c, "POST {path} HTTP/1.1\r\nHost: {addr}\r\n{extra}Content-Length: 100000\r\n\r\nabc").unwrap();
                c
            })
            .collect();
        std::thread::sleep(std::time::Duration::from_millis(200));
        let mut c = std::net::TcpStream::connect(addr).unwrap();
        c.set_read_timeout(Some(std::time::Duration::from_secs(5))).unwrap();
        write!(c, "GET / HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n").unwrap();
        let mut out = String::new();
        let _ = c.read_to_string(&mut out);
        assert!(out.starts_with("HTTP/1.1 200"), "{out}");
        drop(stuck);
        for _ in 0..workers.len() {
            server.unblock();
        }
        for w in workers {
            w.join().unwrap();
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 一時フォルダと空いているポートで、同期の受け答えを確かめる
    #[test]
    fn state_over_http() {
        use std::io::Write;
        let dir = std::env::temp_dir().join(format!("sumi-state-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("state.json");
        let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let addr = server.server_addr().to_ip().unwrap();
        let data = file.clone();
        let t = std::thread::spawn(move || {
            let lock = std::sync::Mutex::new(());
            for _ in 0..8 {
                state(server.recv().unwrap(), &data, &Gate::default(), &lock);
            }
        });
        let call = |method: &str, host: &str, extra: &str, body: &str| -> u16 {
            let mut c = std::net::TcpStream::connect(addr).unwrap();
            write!(c, "{method} /state HTTP/1.1\r\nHost: {host}\r\n{extra}Content-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
            let mut out = String::new();
            let _ = c.read_to_string(&mut out);
            out.split(' ').nth(1).unwrap().parse().unwrap()
        };
        let me = addr.to_string();
        assert_eq!(call("GET", &me, "", ""), 404);
        assert_eq!(call("POST", &me, "", r#"{"saved_at":5,"base":null,"data":{}}"#), 200);
        assert_eq!(call("POST", &me, "", r#"{"saved_at":6,"base":4,"data":{}}"#), 409);
        assert_eq!(call("POST", &me, "Origin: https://evil.example\r\n", r#"{"saved_at":7,"data":{}}"#), 403);
        assert_eq!(call("GET", "evil.example", "", ""), 403);
        assert!(!file.with_extension("bak").exists());
        // 確かめずに上書きするときは、前の中身が残る
        assert_eq!(call("POST", &me, "", r#"{"saved_at":8,"data":{}}"#), 200);
        assert!(std::fs::read_to_string(file.with_extension("bak")).unwrap().contains(":5,"));
        assert_eq!(call("GET", &me, "", ""), 200);
        // 暗号化した中身で上書きしたら、平文の控えは消す
        assert_eq!(call("POST", &me, "", r#"{"saved_at":9,"data":{"sumi_enc":1}}"#), 200);
        assert!(!file.with_extension("bak").exists());
        t.join().unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }
}
