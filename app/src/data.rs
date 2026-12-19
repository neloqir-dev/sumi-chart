//! 価格データの取得。暗号資産は Binance の公開API(鍵なし・リアルタイム)、
//! 株・FX・指数は Yahoo Finance(鍵なし・15秒ごとに更新)、ほかに CSV。

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;
use std::sync::mpsc::{channel, Receiver, Sender};
use sumi_core::{timefmt, Bar};

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub enum Tf {
    M1,
    M3,
    M5,
    M15,
    M30,
    H1,
    H2,
    H4,
    D1,
    W1,
    Mo1,
}

impl Tf {
    pub const ALL: [Tf; 11] = [Tf::M1, Tf::M3, Tf::M5, Tf::M15, Tf::M30, Tf::H1, Tf::H2, Tf::H4, Tf::D1, Tf::W1, Tf::Mo1];
    pub const QUICK: [Tf; 7] = [Tf::M1, Tf::M5, Tf::M15, Tf::H1, Tf::H4, Tf::D1, Tf::W1];

    pub fn label(self) -> &'static str {
        ["1m", "3m", "5m", "15m", "30m", "1h", "2h", "4h", "1D", "1W", "1M"][self as usize]
    }
    pub fn ms(self) -> i64 {
        const M: i64 = 60_000;
        [M, 3 * M, 5 * M, 15 * M, 30 * M, 60 * M, 120 * M, 240 * M, 1440 * M, 10_080 * M, 43_200 * M][self as usize]
    }
    /// 同じ足に属する時刻が同じ値になる番号
    pub fn bucket(self, t: i64) -> i64 {
        match self {
            Tf::W1 => (t.div_euclid(86_400_000) + 3).div_euclid(7),
            Tf::Mo1 => {
                let d = timefmt::to_datetime(t, 0);
                d.year * 12 + d.month as i64
            }
            _ => t.div_euclid(self.ms()),
        }
    }
    /// MT5 での時間足の名前
    fn mt5(self) -> &'static str {
        ["M1", "M3", "M5", "M15", "M30", "H1", "H2", "H4", "D1", "W1", "MN1"][self as usize]
    }
    /// 分足・時間足か(日足より細かい)
    fn intraday(self) -> bool {
        self.ms() < 86_400_000
    }
    fn binance(self) -> &'static str {
        ["1m", "3m", "5m", "15m", "30m", "1h", "2h", "4h", "1d", "1w", "1M"][self as usize]
    }
    /// (足の種類, 最初に取る範囲, 更新時に取る範囲, まとめる場合の足の長さ)
    fn yahoo(self) -> (&'static str, &'static str, &'static str, Option<i64>) {
        match self {
            Tf::M1 => ("1m", "7d", "1d", None),
            Tf::M3 => ("1m", "7d", "1d", Some(self.ms())),
            Tf::M5 => ("5m", "60d", "1d", None),
            Tf::M15 => ("15m", "60d", "1d", None),
            Tf::M30 => ("30m", "60d", "1d", None),
            Tf::H1 => ("60m", "730d", "5d", None),
            Tf::H2 | Tf::H4 => ("60m", "730d", "5d", Some(self.ms())),
            Tf::D1 => ("1d", "all", "1mo", None),
            Tf::W1 => ("1wk", "max", "3mo", None),
            Tf::Mo1 => ("1mo", "max", "6mo", None),
        }
    }
}

const FIAT: [&str; 20] = [
    "USD", "JPY", "EUR", "GBP", "AUD", "NZD", "CAD", "CHF", "CNY", "CNH", "HKD", "SGD", "MXN", "ZAR", "TRY", "KRW", "SEK", "NOK", "INR", "THB",
];
const ALIAS: [(&str, &str); 12] = [
    ("NIKKEI", "^N225"),
    ("N225", "^N225"),
    ("日経", "^N225"),
    ("日経平均", "^N225"),
    ("TOPIX", "^TPX"),
    ("SP500", "^GSPC"),
    ("SPX", "^GSPC"),
    ("DOW", "^DJI"),
    ("NASDAQ", "^IXIC"),
    ("VIX", "^VIX"),
    ("GOLD", "GC=F"),
    ("OIL", "CL=F"),
];

/// 入力された文字から、取得先つきの銘柄名("BINANCE:BTCUSDT" など)を決める。
pub fn resolve(input: &str) -> String {
    let s = input.trim().to_uppercase().replace(['/', ' '], "");
    if s.is_empty() {
        return String::new();
    }
    if let Some((pre, code)) = s.split_once(':') {
        let src = match pre {
            "B" | "BINANCE" => "BINANCE",
            "CSV" => return format!("CSV:{}", input.trim().split_once(':').map(|x| x.1).unwrap_or(code)),
            // MT5 の銘柄名は大文字小文字や記号(#AAPL、USDJPY.r など)をそのまま使う
            "MT5" | "M" => return format!("MT5:{}", input.trim().split_once(':').map(|x| x.1.trim()).unwrap_or(code)),
            _ => "YAHOO",
        };
        return format!("{src}:{code}");
    }
    if let Some((_, y)) = ALIAS.iter().find(|(k, _)| *k == s) {
        return format!("YAHOO:{y}");
    }
    let digits = s.chars().filter(|c| c.is_ascii_digit()).count();
    if s.len() == 4 && digits >= 3 && s.chars().next().is_some_and(|c| c.is_ascii_digit()) {
        return format!("YAHOO:{s}.T");
    }
    if s.contains(['.', '=', '^', '-']) {
        return format!("YAHOO:{s}");
    }
    if s.len() == 6 && s.is_ascii() && FIAT.contains(&&s[..3]) && FIAT.contains(&&s[3..]) {
        return format!("YAHOO:{s}=X");
    }
    for q in ["USDT", "USDC", "FDUSD", "BTC", "ETH", "BNB"] {
        if s.len() > q.len() + 1 && s.ends_with(q) {
            return format!("BINANCE:{s}");
        }
    }
    format!("YAHOO:{s}")
}

/// 画面に出す短い名前
pub fn display(symbol: &str) -> &str {
    let code = symbol.split_once(':').map(|x| x.1).unwrap_or(symbol);
    code.strip_suffix("=X").unwrap_or(code)
}

pub fn source(symbol: &str) -> &str {
    symbol.split_once(':').map(|x| x.0).unwrap_or("")
}

pub fn code(symbol: &str) -> &str {
    symbol.split_once(':').map(|x| x.1).unwrap_or(symbol)
}

#[derive(Clone, PartialEq, Debug)]
pub enum Status {
    Loading,
    /// リアルタイム配信中
    Live,
    /// 定期的に取り直している
    Polling,
    /// 読み込んだファイルなど、更新されないデータ
    Static,
    Error(String),
}

pub type Key = (String, Tf);

pub struct Feed {
    pub bars: Vec<Bar>,
    /// 中身が変わるたびに増える。指標の再計算の要否に使う
    pub version: u64,
    pub status: Status,
    pub no_more: bool,
    pub loading_more: bool,
    /// これより前の足は日足(データ元が時間足を出さない期間を日足でつないでいる)
    pub coarse_before: Option<i64>,
    /// 細かい足を直近だけ取る設定のため、ここで止めている
    pub capped: bool,
    /// 古い足の取り直しを、この時刻(秒)までは控える
    older_after: f64,
    ws: Option<(ewebsock::WsSender, ewebsock::WsReceiver)>,
    ws_failed: bool,
    next_poll: f64,
    last_used: f64,
    busy: bool,
}

enum Mode {
    Initial,
    Older,
    Merge,
}

enum Msg {
    Bars(Key, Vec<Bar>, Mode),
    /// 古い足がまだ届いていない(MT5 が送っている途中)。少し待ってまた聞く
    Wait(Key),
    /// 細かい足を直近だけ取る設定なので、これより前は取らない
    Capped(Key),
    Fail(Key, String, bool),
    Quotes(Vec<(String, f64, f64)>),
}

#[derive(Clone, Copy, Default)]
pub struct Quote {
    pub last: f64,
    pub pct: f64,
}

pub struct Hub {
    pub feeds: HashMap<Key, Feed>,
    pub quotes: HashMap<String, Quote>,
    pub csv: HashMap<String, Vec<Bar>>,
    /// ブラウザ版で Yahoo を使うための中継URL(空なら直接つなぐ)
    pub yahoo_proxy: String,
    /// MT5 との橋渡しをする sumi-serve の場所(空なら既定)と合言葉
    pub mt5_base: String,
    pub mt5_key: String,
    tx: Sender<Msg>,
    rx: Receiver<Msg>,
    ctx: egui::Context,
    next_quotes: f64,
}

fn get(url: String, ctx: &egui::Context, done: impl FnOnce(Result<Value, String>) + Send + 'static) {
    get_keyed(url, "", ctx, done)
}

/// URL に入れられない文字を %xx にする
pub fn enc(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

fn get_keyed(url: String, key: &str, ctx: &egui::Context, done: impl FnOnce(Result<Value, String>) + Send + 'static) {
    #[allow(unused_mut)]
    let mut req = ehttp::Request::get(url);
    if !key.is_empty() {
        req.headers.insert("X-Sumi-Key", key);
    }
    #[cfg(not(target_arch = "wasm32"))]
    req.headers.insert("User-Agent", "Mozilla/5.0 (sumi-chart)");
    // ブラウザ版: 同じ場所への問い合わせにはクッキーを付ける(Firebase で配るとき、Yahoo の中継がログインを確かめる)
    #[cfg(target_arch = "wasm32")]
    {
        req.credentials = ehttp::Credentials::SameOrigin;
    }
    let ctx = ctx.clone();
    ehttp::fetch(req, move |res| {
        let out = match res {
            Ok(r) if r.ok => serde_json::from_slice::<Value>(&r.bytes).map_err(|e| format!("応答を読めません: {e}")),
            Ok(r) => Err(match r.status {
                400 | 404 => "銘柄が見つかりません".to_string(),
                429 => "アクセスが多すぎます。少し待ってください".to_string(),
                s => format!("取得に失敗しました (HTTP {s})"),
            }),
            Err(e) => Err(if cfg!(target_arch = "wasm32") { format!("接続できません(ブラウザ版の株・FXは sumi-serve 経由で開いてください): {e}") } else { format!("接続できません: {e}") }),
        };
        done(out);
        ctx.request_repaint();
    });
}

fn f(v: &Value) -> f64 {
    v.as_f64().or_else(|| v.as_str().and_then(|s| s.parse().ok())).unwrap_or(f64::NAN)
}

fn parse_binance(v: &Value) -> Vec<Bar> {
    v.as_array()
        .map(|rows| {
            rows.iter()
                .filter_map(|r| Some(Bar { t: r.get(0)?.as_i64()?, o: f(&r[1]), h: f(&r[2]), l: f(&r[3]), c: f(&r[4]), v: f(&r[5]) }))
                .filter(|b| b.c.is_finite())
                .collect()
        })
        .unwrap_or_default()
}

fn parse_yahoo(v: &Value) -> Result<Vec<Bar>, String> {
    let r = &v["chart"]["result"][0];
    let (Some(ts), q) = (r["timestamp"].as_array(), &r["indicators"]["quote"][0]) else {
        return Err(v["chart"]["error"]["description"].as_str().unwrap_or("この時間足のデータがありません").to_string());
    };
    let mut out: Vec<Bar> = Vec::with_capacity(ts.len());
    for (i, t) in ts.iter().enumerate() {
        let b = Bar { t: t.as_i64().unwrap_or(0) * 1000, o: f(&q["open"][i]), h: f(&q["high"][i]), l: f(&q["low"][i]), c: f(&q["close"][i]), v: f(&q["volume"][i]) };
        if b.o.is_finite() && b.h.is_finite() && b.l.is_finite() && b.c.is_finite() {
            out.push(Bar { v: if b.v.is_finite() { b.v } else { 0.0 }, ..b });
        }
    }
    out.sort_by_key(|b| b.t);
    Ok(out)
}

impl Hub {
    pub fn new(ctx: egui::Context) -> Self {
        let (tx, rx) = channel();
        Hub { feeds: HashMap::new(), quotes: HashMap::new(), csv: HashMap::new(), yahoo_proxy: String::new(), mt5_base: String::new(), mt5_key: String::new(), tx, rx, ctx, next_quotes: 0.0 }
    }

    fn yahoo_url(&self, sym: &str, interval: &str, range: &str) -> String {
        let enc: String = code(sym).chars().map(|c| if c == '^' { "%5E".to_string() } else if c == '=' { "%3D".to_string() } else { c.to_string() }).collect();
        // ブラウザ版は、同じ場所で動いている sumi-serve の中継(/yahoo/)を通す
        let base = if !self.yahoo_proxy.is_empty() {
            format!("{}https://query1.finance.yahoo.com", self.yahoo_proxy)
        } else if cfg!(target_arch = "wasm32") {
            "/yahoo".to_string()
        } else {
            "https://query1.finance.yahoo.com".to_string()
        };
        if range == "all" {
            // range=max だと足が月ごとに粗くなるので、期間を指定して上場からの全部を取る
            return format!("{base}/v8/finance/chart/{enc}?interval={interval}&period1=0&period2=9999999999");
        }
        format!("{base}/v8/finance/chart/{enc}?interval={interval}&range={range}")
    }

    /// MT5 の橋渡し(sumi-serve の /mt5)の場所
    pub fn mt5_url(&self, tail: &str) -> String {
        let b = self.mt5_base.trim().trim_end_matches('/');
        if !b.is_empty() {
            format!("{b}/mt5/{tail}")
        } else if cfg!(target_arch = "wasm32") {
            format!("/mt5/{tail}")
        } else {
            format!("http://127.0.0.1:4174/mt5/{tail}")
        }
    }

    /// 開いていない MT5 の銘柄も、裏で取り寄せておくよう sumi-serve に頼む(結果は見ない)
    pub fn mt5_warm(&self, syms: &[String], tfs: &[Tf]) {
        let list: Vec<String> = syms.iter().map(|s| enc(code(s))).collect();
        let tf: Vec<&str> = tfs.iter().map(|t| t.mt5()).collect();
        get_keyed(self.mt5_url(&format!("warm?symbols={}&tfs={}", list.join(","), tf.join(","))), &self.mt5_key, &self.ctx, |_| {});
    }

    fn fetch(&self, key: &Key, mode: Mode, end_time: Option<i64>) {
        let (sym, tf) = key.clone();
        let tx = self.tx.clone();
        let k = key.clone();
        let older = matches!(mode, Mode::Older);
        match source(&sym) {
            "BINANCE" => {
                let limit = if matches!(mode, Mode::Merge) { 3 } else { 1000 };
                let mut url = format!("https://data-api.binance.vision/api/v3/klines?symbol={}&interval={}&limit={limit}", code(&sym), tf.binance());
                if let Some(e) = end_time {
                    url += &format!("&endTime={e}");
                }
                get(url, &self.ctx, move |res| {
                    let _ = tx.send(match res {
                        Ok(v) => Msg::Bars(k, parse_binance(&v), mode),
                        Err(e) => Msg::Fail(k, e, older),
                    });
                });
            }
            "MT5" => {
                let limit = if matches!(mode, Mode::Merge) { 3 } else { 5000 };
                let mut url = self.mt5_url(&format!("bars?symbol={}&tf={}&limit={limit}", enc(code(&sym)), tf.mt5()));
                if let Some(e) = end_time {
                    url += &format!("&before={}", e + 1);
                }
                get_keyed(url, &self.mt5_key, &self.ctx, move |res| {
                    let _ = tx.send(match res {
                        Ok(v) => {
                            let bars = parse_binance(&v["bars"]);
                            if older && bars.is_empty() && v["capped"] == true {
                                Msg::Capped(k)
                            } else if older && bars.is_empty() && v["complete"] != true {
                                Msg::Wait(k)
                            } else {
                                Msg::Bars(k, bars, mode)
                            }
                        }
                        Err(e) => Msg::Fail(k, if e.starts_with("接続できません") { MT5_NO_SERVER.to_string() } else { e }, older),
                    });
                });
            }
            "YAHOO" if older => {
                // Yahoo は時間足を直近の約2年(分足は60日)しか出さない。それより前は日足でつなぐ
                let url = self.yahoo_url(&sym, "1d", "all");
                get(url, &self.ctx, move |res| {
                    let _ = tx.send(match res.and_then(|v| parse_yahoo(&v)) {
                        Ok(bars) => Msg::Bars(k, bars, mode),
                        Err(e) => Msg::Fail(k, e, true),
                    });
                });
            }
            "YAHOO" => {
                let (interval, first, update, agg) = tf.yahoo();
                let merge = matches!(mode, Mode::Merge);
                let url = self.yahoo_url(&sym, interval, if merge { update } else { first });
                get(url, &self.ctx, move |res| {
                    let _ = tx.send(match res.and_then(|v| parse_yahoo(&v)) {
                        Ok(mut bars) => {
                            if let Some(p) = agg {
                                bars = sumi_core::aggregate(&bars, p);
                                // 更新時は先頭の足が途中からの集計になるので捨てる
                                if merge && bars.len() > 1 {
                                    bars.remove(0);
                                }
                            }
                            Msg::Bars(k, bars, mode)
                        }
                        Err(e) => Msg::Fail(k, e, older),
                    });
                });
            }
            _ => {}
        }
    }

    /// この銘柄・時間足を使うと伝える。なければ読み込みを始める。
    pub fn ensure(&mut self, key: &Key, now: f64) {
        if key.0.is_empty() {
            return;
        }
        if let Some(fd) = self.feeds.get_mut(key) {
            fd.last_used = now;
            return;
        }
        let mut feed = Feed { bars: Vec::new(), version: 1, status: Status::Loading, no_more: false, loading_more: false, coarse_before: None, capped: false, older_after: 0.0, ws: None, ws_failed: false, next_poll: now + 15.0, last_used: now, busy: false };
        if source(&key.0) == "MT5" {
            // 届くまでの聞き直しは、すぐ始める
            feed.next_poll = now + 1.0;
        }
        if source(&key.0) == "CSV" {
            match self.csv.get(code(&key.0)) {
                Some(base) => {
                    let step = base.windows(2).map(|w| w[1].t - w[0].t).min().unwrap_or(0);
                    feed.bars = if key.1.ms() > step && step > 0 { sumi_core::aggregate(base, key.1.ms()) } else { base.clone() };
                    feed.status = Status::Static;
                }
                None => feed.status = Status::Error("このファイルは読み込まれていません。もう一度ドロップしてください".into()),
            }
            feed.no_more = true;
        } else {
            self.fetch(key, Mode::Initial, None);
            feed.no_more = match source(&key.0) {
                "BINANCE" | "MT5" => false,
                // 5分足以上の分足・時間足は、古い部分を日足でつなげる
                "YAHOO" => !(key.1.intraday() && key.1.ms() >= 300_000),
                _ => true,
            };
        }
        self.feeds.insert(key.clone(), feed);
    }

    pub fn load_more(&mut self, key: &Key) {
        let Some(fd) = self.feeds.get_mut(key) else { return };
        if fd.no_more || fd.loading_more || fd.bars.is_empty() || fd.bars.len() > 400_000 || fd.last_used < fd.older_after {
            return;
        }
        fd.loading_more = true;
        let end = fd.bars[0].t - 1;
        self.fetch(key, Mode::Older, Some(end));
    }

    pub fn retry(&mut self, key: &Key) {
        self.feeds.remove(key);
    }

    pub fn add_csv(&mut self, name: &str, bars: Vec<Bar>) -> String {
        self.csv.insert(name.to_string(), bars);
        let sym = format!("CSV:{name}");
        self.feeds.retain(|k, _| k.0 != sym);
        sym
    }

    /// 毎フレーム呼ぶ。届いたデータを取り込み、必要なら取り直しを始める。
    pub fn tick(&mut self, now: f64, watch: &[String]) {
        while let Ok(msg) = self.rx.try_recv() {
            match msg {
                Msg::Bars(key, bars, mode) => {
                    let Some(fd) = self.feeds.get_mut(&key) else { continue };
                    fd.busy = false;
                    match mode {
                        Mode::Initial => {
                            if bars.is_empty() {
                                fd.status = Status::Error(if source(&key.0) == "MT5" { MT5_WAITING.into() } else { "データがありません".into() });
                            } else {
                                fd.bars = bars;
                                fd.status = if source(&key.0) == "BINANCE" { Status::Loading } else { Status::Polling };
                            }
                        }
                        Mode::Older => {
                            fd.loading_more = false;
                            let first = fd.bars.first().map(|b| b.t).unwrap_or(i64::MAX);
                            let mut older: Vec<Bar> = bars.into_iter().filter(|b| b.t < first).collect();
                            let yahoo = source(&key.0) == "YAHOO";
                            if older.is_empty() {
                                fd.no_more = true;
                            } else {
                                if yahoo {
                                    fd.coarse_before = Some(first);
                                }
                                older.append(&mut fd.bars);
                                fd.bars = older;
                            }
                            if yahoo {
                                // 日足でつなぐのは1回だけ
                                fd.no_more = true;
                            }
                        }
                        Mode::Merge => {
                            for b in bars {
                                merge(&mut fd.bars, b, key.1);
                            }
                        }
                    }
                    fd.version += 1;
                }
                Msg::Capped(key) => {
                    if let Some(fd) = self.feeds.get_mut(&key) {
                        (fd.loading_more, fd.no_more, fd.capped) = (false, true, true);
                        fd.version += 1;
                    }
                }
                Msg::Wait(key) => {
                    if let Some(fd) = self.feeds.get_mut(&key) {
                        fd.loading_more = false;
                        fd.older_after = now + 2.0;
                    }
                }
                Msg::Fail(key, e, older) => {
                    if let Some(fd) = self.feeds.get_mut(&key) {
                        fd.busy = false;
                        if older {
                            fd.loading_more = false;
                            fd.older_after = now + 3.0;
                        } else if fd.bars.is_empty() {
                            fd.status = Status::Error(e);
                        }
                    }
                }
                Msg::Quotes(qs) => {
                    for (s, last, pct) in qs {
                        self.quotes.insert(s, Quote { last, pct });
                    }
                }
            }
        }

        self.feeds.retain(|_, fd| now - fd.last_used < 20.0);
        let mut to_poll = Vec::new();
        let mut to_init = Vec::new();
        for (key, fd) in self.feeds.iter_mut() {
            if fd.bars.is_empty() {
                // MT5 は、データが届くまで聞き直す(聞くことで「この銘柄が欲しい」と MT5 側に伝わる)
                if source(&key.0) == "MT5" && !fd.busy && now >= fd.next_poll && !matches!(fd.status, Status::Loading) {
                    fd.busy = true;
                    fd.next_poll = now + 2.0;
                    to_init.push(key.clone());
                }
                continue;
            }
            let binance = source(&key.0) == "BINANCE";
            if binance && fd.ws.is_none() && !fd.ws_failed {
                let url = format!("wss://data-stream.binance.vision/ws/{}@kline_{}", code(&key.0).to_lowercase(), key.1.binance());
                let ctx = self.ctx.clone();
                match ewebsock::connect_with_wakeup(url, ewebsock::Options::default(), move || ctx.request_repaint()) {
                    Ok(pair) => fd.ws = Some(pair),
                    Err(_) => fd.ws_failed = true,
                }
            }
            let mut dropped = false;
            if let Some((_, rx)) = &fd.ws {
                while let Some(ev) = rx.try_recv() {
                    match ev {
                        ewebsock::WsEvent::Opened => fd.status = Status::Live,
                        ewebsock::WsEvent::Message(ewebsock::WsMessage::Text(txt)) => {
                            if let Ok(v) = serde_json::from_str::<Value>(&txt) {
                                let k = &v["k"];
                                if let Some(t) = k["t"].as_i64() {
                                    let b = Bar { t, o: f(&k["o"]), h: f(&k["h"]), l: f(&k["l"]), c: f(&k["c"]), v: f(&k["v"]) };
                                    if b.c.is_finite() {
                                        merge(&mut fd.bars, b, key.1);
                                        fd.version += 1;
                                        fd.status = Status::Live;
                                    }
                                }
                            }
                        }
                        ewebsock::WsEvent::Error(_) | ewebsock::WsEvent::Closed => dropped = true,
                        _ => {}
                    }
                }
            }
            if dropped {
                // 配信が切れたら、数秒ごとの取り直しに切り替える
                fd.ws = None;
                fd.ws_failed = true;
                fd.status = Status::Polling;
                fd.next_poll = now;
            }
            let mt5 = source(&key.0) == "MT5";
            let polled = mt5 || source(&key.0) == "YAHOO" || (binance && fd.ws_failed);
            if polled && now >= fd.next_poll && !fd.busy {
                fd.busy = true;
                fd.next_poll = now + if mt5 { 1.5 } else if binance { 4.0 } else { 15.0 };
                to_poll.push(key.clone());
            }
        }
        for key in to_poll {
            self.fetch(&key, Mode::Merge, None);
        }
        for key in to_init {
            self.fetch(&key, Mode::Initial, None);
        }

        if now >= self.next_quotes && !watch.is_empty() {
            self.next_quotes = now + 12.0;
            self.fetch_quotes(watch);
        }
        // 次の更新のために、何も起きなくても定期的に描き直す
        self.ctx.request_repaint_after(std::time::Duration::from_millis(1000));
    }

    fn fetch_quotes(&self, watch: &[String]) {
        let bin: Vec<&String> = watch.iter().filter(|s| source(s) == "BINANCE").collect();
        if !bin.is_empty() {
            let list = bin.iter().map(|s| format!("%22{}%22", code(s))).collect::<Vec<_>>().join(",");
            let tx = self.tx.clone();
            get(format!("https://data-api.binance.vision/api/v3/ticker/24hr?symbols=%5B{list}%5D"), &self.ctx, move |res| {
                if let Ok(Value::Array(rows)) = res {
                    let qs = rows
                        .iter()
                        .filter_map(|r| Some((format!("BINANCE:{}", r["symbol"].as_str()?), f(&r["lastPrice"]), f(&r["priceChangePercent"]))))
                        .collect();
                    let _ = tx.send(Msg::Quotes(qs));
                }
            });
        }
        let mt5: Vec<String> = watch.iter().filter(|s| source(s) == "MT5").map(|s| enc(code(s))).collect();
        if !mt5.is_empty() {
            let tx = self.tx.clone();
            get_keyed(self.mt5_url(&format!("quotes?symbols={}", mt5.join(","))), &self.mt5_key, &self.ctx, move |res| {
                if let Ok(v) = res {
                    let qs = v["q"].as_array().map(|rows| rows.iter().filter_map(|r| Some((format!("MT5:{}", r[0].as_str()?), f(&r[1]), f(&r[2])))).filter(|q| q.1.is_finite()).map(|(s, last, prev)| (s, last, if prev > 0.0 { 100.0 * (last - prev) / prev } else { 0.0 })).collect()).unwrap_or_default();
                    let _ = tx.send(Msg::Quotes(qs));
                }
            });
        }
        for s in watch.iter().filter(|s| source(s) == "YAHOO") {
            let tx = self.tx.clone();
            let sym = s.clone();
            get(self.yahoo_url(s, "1d", "1d"), &self.ctx, move |res| {
                if let Ok(v) = res {
                    let m = &v["chart"]["result"][0]["meta"];
                    let (last, prev) = (f(&m["regularMarketPrice"]), f(&m["chartPreviousClose"]));
                    if last.is_finite() {
                        let _ = tx.send(Msg::Quotes(vec![(sym, last, 100.0 * (last - prev) / prev)]));
                    }
                }
            });
        }
    }
}

pub const MT5_WAITING: &str = "MT5 の受信待ち(手順はツールバーの MT5)";
const MT5_NO_SERVER: &str = "sumi-serve に接続できません。MT5 のデータは sumi-serve 経由で受け取ります";

/// 新しく届いた足を取り込む。同じ足なら置き換え、新しければ足す。
fn merge(bars: &mut Vec<Bar>, b: Bar, tf: Tf) {
    let bucket = tf.bucket(b.t);
    match bars.last() {
        None => bars.push(b),
        Some(last) if tf.bucket(last.t) == bucket => {
            let t = last.t;
            *bars.last_mut().unwrap() = Bar { t, ..b };
        }
        Some(last) if b.t > last.t => bars.push(b),
        _ => {
            let pos = bars.partition_point(|x| tf.bucket(x.t) < bucket);
            if pos < bars.len() && tf.bucket(bars[pos].t) == bucket {
                let t = bars[pos].t;
                bars[pos] = Bar { t, ..b };
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn symbol_resolution() {
        assert_eq!(resolve("btcusdt"), "BINANCE:BTCUSDT");
        assert_eq!(resolve("usd/jpy"), "YAHOO:USDJPY=X");
        assert_eq!(resolve("7203"), "YAHOO:7203.T");
        assert_eq!(resolve("285A"), "YAHOO:285A.T");
        assert_eq!(resolve("aapl"), "YAHOO:AAPL");
        assert_eq!(resolve("日経"), "YAHOO:^N225");
        assert_eq!(resolve("b:ethbtc"), "BINANCE:ETHBTC");
        assert_eq!(resolve("mt5:USDJPY.r"), "MT5:USDJPY.r");
        assert_eq!(resolve("m:#AAPL"), "MT5:#AAPL");
        assert_eq!(enc("EURUSD+ #x"), "EURUSD%2B%20%23x");
        assert_eq!(display("YAHOO:USDJPY=X"), "USDJPY");
    }

    #[test]
    fn merging() {
        let b = |t: i64, c: f64| Bar { t, o: c, h: c, l: c, c, v: 1.0 };
        let mut bars = vec![b(0, 1.0), b(60_000, 2.0)];
        merge(&mut bars, b(60_000, 3.0), Tf::M1);
        assert_eq!((bars.len(), bars[1].c), (2, 3.0));
        merge(&mut bars, b(120_000, 4.0), Tf::M1);
        assert_eq!(bars.len(), 3);
        merge(&mut bars, b(0, 9.0), Tf::M1);
        assert_eq!((bars.len(), bars[0].c), (3, 9.0));
        // 日足は、同じ日の途中の時刻で届いても同じ足として置き換える
        let mut d = vec![b(86_400_000, 1.0)];
        merge(&mut d, b(86_400_000 + 3_600_000, 2.0), Tf::D1);
        assert_eq!((d.len(), d[0].t, d[0].c), (1, 86_400_000, 2.0));
    }
}
