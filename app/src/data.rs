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
    /// この時刻が入る足の始まり(週足は月曜、月足は1日から。UTC)
    pub fn start(self, t: i64) -> i64 {
        const DAY: i64 = 86_400_000;
        match self {
            Tf::W1 => self.bucket(t) * 7 * DAY - 3 * DAY,
            Tf::Mo1 => {
                let d = timefmt::to_datetime(t, 0);
                timefmt::days_from_civil(d.year, d.month, 1) * DAY
            }
            _ => t.div_euclid(self.ms()) * self.ms(),
        }
    }
    /// この時刻に始まる足が閉じる時刻
    pub fn end(self, t: i64) -> i64 {
        match self {
            // 月の長さはまちまち。データ元によって月初が前の日の夜になるので、1日送ってから数える
            Tf::Mo1 => self.start(self.start(t + 86_400_000) + 32 * 86_400_000) - (self.start(t + 86_400_000) - t).max(0),
            _ => t + self.ms(),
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
            // Yahoo の週足は、銘柄によって週の始まりの曜日が違い、長い期間では断りなく月足になる。日足からまとめる
            Tf::W1 => ("1d", "all", "1mo", Some(self.ms())),
            Tf::Mo1 => ("1d", "all", "3mo", Some(self.ms())),
        }
    }
    /// 最後の足が閉じてからも新しい足が無いとみなす長さ。ここまで空いたら、抜けが無いか広めに1度だけ見る
    fn quiet(self) -> i64 {
        self.ms().max(120_000)
    }
    /// 更新のとき、gap(最後に持っている足からの経過ミリ秒)を埋められる範囲。None なら最初から取り直す。
    /// whole は「最後の足まで抜けなく持っている」と確かめてあるとき
    fn yahoo_update(self, gap: i64, whole: bool) -> Option<&'static str> {
        const DAY: i64 = 86_400_000;
        let (_, first, update, _) = self.yahoo();
        let days = |r: &str| match r {
            "1d" => 1,
            "5d" | "7d" => 5,
            "1mo" => 28,
            "60d" => 60,
            "3mo" => 88,
            "6mo" => 180,
            "730d" => 730,
            _ => i64::MAX / DAY,
        };
        if whole {
            return Some(update);
        }
        // "1d" は直近24時間ではなく「今日の分」。日付をまたいだ抜けは埋まらない
        let update = if update == "1d" && gap >= self.quiet() { "5d" } else { update };
        // 範囲の端は営業日で数えられるので、1日の余裕をみる
        [update, "5d", "1mo", first].into_iter().find(|r| days(r) >= days(update) && days(r) <= days(first) && gap < (days(r) - 1).max(1).saturating_mul(DAY))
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
    /// 足があるのに更新できていないときの理由
    pub stale: Option<String>,
    /// 最後に更新できた時刻(UTC ミリ秒)
    pub updated_ms: i64,
    /// 古い足の取り直しを、この時刻(秒)までは控える
    older_after: f64,
    ws: Option<(ewebsock::WsSender, ewebsock::WsReceiver)>,
    /// 続けて失敗した回数(つなぎ直し・取り直しの間隔をのばすのに使う)
    ws_fails: u32,
    ws_after: f64,
    /// 配信から最後に便りがあった時刻(秒)
    ws_heard: f64,
    fails: u32,
    /// この時刻の足から後ろに抜けがあるかもしれないので、取り直して埋める
    fill_from: Option<i64>,
    /// いま取りに行っている抜けの始まり(失敗したら、もう一度取りに行く)
    filling: Option<i64>,
    /// この時刻の足までは、抜けなく持っていると確かめた
    whole_at: Option<i64>,
    /// いま確かめに行っている足
    asked: Option<i64>,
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
    /// 足は届いたが、データ元が止まっていて新しくはならない(理由つき)
    Stale(Key, Vec<Bar>, Mode, String),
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

impl Feed {
    /// 足だけを入れた、つながっていないもの(点検用)
    #[cfg(test)]
    pub fn of(bars: Vec<Bar>) -> Self {
        Feed { bars, ..Feed::empty(0.0) }
    }

    fn empty(now: f64) -> Self {
        Feed { bars: Vec::new(), version: 1, status: Status::Loading, no_more: false, loading_more: false, coarse_before: None, capped: false, stale: None, updated_ms: 0, older_after: 0.0, ws: None, ws_fails: 0, ws_after: 0.0, ws_heard: now, fails: 0, fill_from: None, filling: None, whole_at: None, asked: None, next_poll: now + 15.0, last_used: now, busy: false }
    }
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
    /// 前に tick を呼んだときの時計(スリープから戻ったことを見分ける)
    last_wall: i64,
}

/// n 回続けて失敗したあと、次に試すまでの秒数
pub fn backoff(n: u32) -> f64 {
    (5.0 * 2f64.powi(n.saturating_sub(1).min(4) as i32)).min(60.0)
}

fn get(url: String, ctx: &egui::Context, done: impl FnOnce(Result<Value, String>) + Send + 'static) {
    get_keyed(url, "", ctx, done)
}

/// URL に入れられない文字を %xx にする
pub fn enc(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

fn get_keyed(url: String, key: &str, ctx: &egui::Context, done: impl FnOnce(Result<Value, String>) + Send + 'static) {
    // ブラウザ版で、ページと同じ場所への問い合わせか
    let same_place = url.starts_with('/');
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
            Ok(r) if r.ok => serde_json::from_slice::<Value>(&r.bytes).map_err(|e| if same_place { NO_RELAY.to_string() } else { format!("応答を読めません: {e}") }),
            Ok(r) => {
                // データ元からの返事は JSON。それ以外は、中継する相手がいない(ただの置き場が返した 404 など)
                let json = serde_json::from_slice::<Value>(&r.bytes).is_ok();
                Err(match r.status {
                    400 | 404 if json => crate::t("銘柄が見つかりません", "Symbol not found").to_string(),
                    404 if same_place => NO_RELAY.to_string(),
                    401 => crate::t("ログインするか、合言葉を確かめてください", "Sign in, or check the key").to_string(),
                    429 => crate::t("アクセスが多すぎます。少し待ってください", "Too many requests, please wait").to_string(),
                    s => format!("{} (HTTP {s})", crate::t("取得に失敗しました", "Request failed")),
                })
            }
            Err(e) => Err(if cfg!(target_arch = "wasm32") { format!("接続できません(ブラウザ版の株・FXは sumi-serve 経由で開いてください): {e}") } else { format!("接続できません: {e}") }),
        };
        done(out);
        ctx.request_repaint();
    });
}

fn f(v: &Value) -> f64 {
    v.as_f64().or_else(|| v.as_str().and_then(|s| s.parse().ok())).unwrap_or(f64::NAN)
}

const NO_RELAY: &str = "値段の中継が見つかりません(ブラウザ版の株・FX・MT5 は sumi-serve で開いてください)";

fn parse_binance(v: &Value) -> Vec<Bar> {
    v.as_array()
        .map(|rows| {
            rows.iter()
                .filter_map(|r| Some(Bar { t: r.get(0)?.as_i64()?, o: f(&r[1]), h: f(&r[2]), l: f(&r[3]), c: f(&r[4]), v: f(&r[5]), buy: Some(f(&r[9])).filter(|x| x.is_finite()) }))
                .filter(|b| b.c.is_finite())
                .collect()
        })
        .unwrap_or_default()
}

/// Yahoo の細かい足を tf にまとめる。日足は時刻が前の日の 23 時(UTC)になる市場もあるので、その分を送って数える
fn gather(bars: &[Bar], tf: Tf) -> Vec<Bar> {
    let lead = if tf.intraday() { 0 } else { 3 * 3_600_000 };
    sumi_core::aggregate_by(bars, |t| tf.start(t + lead))
}

/// 値段が1つだけで、出来高も無い足か
fn flat(b: &Bar) -> bool {
    b.o == b.h && b.h == b.l && b.l == b.c && b.v == 0.0
}

/// Yahoo は最後に「いまの値段」だけの行を付けてくることがある。それを、いま動いている足に取り込む。
/// tf は受け取った足の長さ、close は取引が終わる時刻(分からなければ None)
fn fold_live(bars: &mut Vec<Bar>, tf: Tf, close: Option<i64>) {
    const H: i64 = 3_600_000;
    let n = bars.len();
    if n < 2 {
        return;
    }
    let (p, b) = (bars[n - 2], bars[n - 1]);
    let end = tf.end(p.t);
    let flat = flat(&b);
    let same = match tf {
        // 次の日は、夏時間の切り替わりでも 23 時間より先
        Tf::D1 => b.t - p.t < 22 * H,
        // 取引の終わりちょうどに付く行は、新しい足ではなく最後の値段
        _ => b.t < end || (b.t == end && flat && (p.v > 0.0 || close.is_some_and(|c| b.t >= c))),
    };
    if same {
        bars.pop();
        bars[n - 2] = Bar { h: p.h.max(b.h), l: p.l.min(b.l), c: b.c, v: p.v.max(b.v), ..p };
        return;
    }
    // 新しい足の最初の行: 時刻を足の始まりにそろえる
    bars[n - 1].t = match tf {
        Tf::D1 => b.t,
        _ => p.t + (b.t - p.t) / tf.ms() * tf.ms(),
    };
}

fn parse_yahoo(v: &Value, tf: Tf) -> Result<Vec<Bar>, String> {
    let r = &v["chart"]["result"][0];
    let (Some(ts), q) = (r["timestamp"].as_array(), &r["indicators"]["quote"][0]) else {
        return Err(v["chart"]["error"]["description"].as_str().unwrap_or("この時間足のデータがありません").to_string());
    };
    // 長い期間を頼むと、Yahoo は断りなく粗い足(週足のつもりが月足や3か月足)を返すことがある
    let got = r["meta"]["dataGranularity"].as_str().unwrap_or("");
    let want = tf.yahoo().0;
    if !got.is_empty() && got != want && !(got == "1h" && want == "60m") {
        return Err(format!("{}({want} → {got})", crate::t("頼んだものと違う長さの足が返ってきました", "Yahoo returned a different bar size")));
    }
    let mut out: Vec<Bar> = Vec::with_capacity(ts.len());
    for (i, t) in ts.iter().enumerate() {
        let b = Bar { t: t.as_i64().unwrap_or(0) * 1000, o: f(&q["open"][i]), h: f(&q["high"][i]), l: f(&q["low"][i]), c: f(&q["close"][i]), v: f(&q["volume"][i]), buy: None };
        if b.o.is_finite() && b.h.is_finite() && b.l.is_finite() && b.c.is_finite() {
            out.push(Bar { v: if b.v.is_finite() { b.v } else { 0.0 }, ..b });
        }
    }
    out.sort_by_key(|b| b.t);
    fold_live(&mut out, tf, r["meta"]["currentTradingPeriod"]["regular"]["end"].as_i64().map(|s| s * 1000));
    // 為替の日足は、最後の終値が古いまま返ることがある。その日の値段なら、いまの値段を入れる
    if let (Tf::D1, Some(b), p, Some(at)) = (tf, out.last_mut(), f(&r["meta"]["regularMarketPrice"]), r["meta"]["regularMarketTime"].as_i64()) {
        if p.is_finite() && (0..22 * 3_600_000).contains(&(at * 1000 - b.t)) {
            *b = Bar { h: b.h.max(p), l: b.l.min(p), c: p, ..*b };
        }
    }
    Ok(out)
}

impl Hub {
    pub fn new(ctx: egui::Context) -> Self {
        let (tx, rx) = channel();
        Hub { feeds: HashMap::new(), quotes: HashMap::new(), csv: HashMap::new(), yahoo_proxy: String::new(), mt5_base: String::new(), mt5_key: String::new(), tx, rx, ctx, next_quotes: 0.0, last_wall: crate::now_ms() }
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

    /// at: Older なら「これより前」、Merge なら「この足から後ろ」の時刻
    /// whole: at の足まで抜けなく持っていると確かめてある
    fn fetch(&self, key: &Key, mode: Mode, at: Option<i64>, whole: bool) {
        let (sym, tf) = key.clone();
        let gap = match (&mode, at) {
            (Mode::Merge, Some(from)) => (crate::now_ms() - from).max(0),
            _ => 0,
        };
        let tx = self.tx.clone();
        let k = key.clone();
        let older = matches!(mode, Mode::Older);
        match source(&sym) {
            "BINANCE" => {
                // 1回に取れるのは 1000 本まで。それより空いたときは、最新から取り直す
                let mode = if gap / tf.ms() > 990 { Mode::Initial } else { mode };
                let limit = if matches!(mode, Mode::Merge) { gap / tf.ms() + 3 } else { 1000 };
                let mut url = format!("https://data-api.binance.vision/api/v3/klines?symbol={}&interval={}&limit={limit}", code(&sym), tf.binance());
                if let Some(e) = at.filter(|_| older) {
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
                // MT5 が止まっているあいだは、何度聞いても同じ足が返る。1度確かめたら、最後の数本だけ見る
                let want = if whole { (gap / tf.ms() + 3).min(50) } else { gap / tf.ms() + 3 };
                let mode = if want > 4900 && !older { Mode::Initial } else { mode };
                let limit = if matches!(mode, Mode::Merge) { want } else { 5000 };
                let mut url = self.mt5_url(&format!("bars?symbol={}&tf={}&limit={limit}", enc(code(&sym)), tf.mt5()));
                if let Some(e) = at.filter(|_| older) {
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
                            } else if !older && !bars.is_empty() && v["ea"] == false {
                                // 保存してある足は出せるが、MT5 が動いていないので新しくはならない
                                Msg::Stale(k, bars, mode, crate::t("MT5 が止まっています", "MT5 is not running").into())
                            } else {
                                Msg::Bars(k, bars, mode)
                            }
                        }
                        Err(e) => Msg::Fail(k, if e.starts_with("接続できません") || e.starts_with("値段の中継") { MT5_NO_SERVER.to_string() } else { e }, older),
                    });
                });
            }
            "YAHOO" if older => {
                // Yahoo は時間足を直近の約2年(分足は60日)しか出さない。それより前は日足でつなぐ
                let url = self.yahoo_url(&sym, "1d", "all");
                get(url, &self.ctx, move |res| {
                    let _ = tx.send(match res.and_then(|v| parse_yahoo(&v, Tf::D1)) {
                        Ok(bars) => Msg::Bars(k, bars, mode),
                        Err(e) => Msg::Fail(k, e, true),
                    });
                });
            }
            "YAHOO" => {
                let (interval, first, _, agg) = tf.yahoo();
                let base = match tf {
                    Tf::M3 => Tf::M1,
                    Tf::H2 | Tf::H4 => Tf::H1,
                    Tf::W1 | Tf::Mo1 => Tf::D1,
                    t => t,
                };
                let range = if matches!(mode, Mode::Merge) { tf.yahoo_update(gap, whole) } else { None };
                let (merge, mode) = if range.is_some() { (true, mode) } else { (false, Mode::Initial) };
                let url = self.yahoo_url(&sym, interval, range.unwrap_or(first));
                get(url, &self.ctx, move |res| {
                    let _ = tx.send(match res.and_then(|v| parse_yahoo(&v, base)) {
                        Ok(mut bars) => {
                            if agg.is_some() {
                                bars = gather(&bars, tf);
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
        let mut feed = Feed::empty(now);
        if source(&key.0) == "MT5" {
            // 届くまでの聞き直しは、すぐ始める
            feed.next_poll = now + 1.0;
        }
        if source(&key.0) == "CSV" {
            match self.csv.get(code(&key.0)) {
                Some(base) => {
                    let step = base.windows(2).map(|w| w[1].t - w[0].t).min().unwrap_or(0);
                    feed.bars = if key.1.ms() > step && step > 0 { sumi_core::aggregate_by(base, |t| key.1.start(t)) } else { base.clone() };
                    feed.status = Status::Static;
                }
                None => feed.status = Status::Error("このファイルは読み込まれていません。もう一度ドロップしてください".into()),
            }
            feed.no_more = true;
        } else {
            self.fetch(key, Mode::Initial, None, false);
            feed.busy = true;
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
        self.fetch(key, Mode::Older, Some(end), false);
    }

    pub fn retry(&mut self, key: &Key) {
        self.feeds.remove(key);
    }

    /// 取れなかったものを、すぐに取り直す
    pub fn retry_failed(&mut self) {
        let bad: Vec<Key> = self.feeds.iter().filter(|(_, f)| matches!(f.status, Status::Error(_))).map(|(k, _)| k.clone()).collect();
        for k in bad {
            self.retry(&k);
        }
    }

    pub fn add_csv(&mut self, name: &str, bars: Vec<Bar>) -> String {
        self.csv.insert(name.to_string(), bars);
        let sym = format!("CSV:{name}");
        self.feeds.retain(|k, _| k.0 != sym);
        sym
    }

    /// 毎フレーム呼ぶ。届いたデータを取り込み、必要なら取り直しを始める。
    pub fn tick(&mut self, now: f64, watch: &[String]) {
        // スリープから戻ったときなど、時計が飛んでいたら、配信はつなぎ直して抜けを埋める
        let wall = crate::now_ms();
        let jumped = wall - self.last_wall > 30_000;
        self.last_wall = wall;
        if jumped {
            for fd in self.feeds.values_mut() {
                if fd.ws.take().is_some() {
                    fd.fill_from = fd.fill_from.or(fd.bars.last().map(|b| b.t));
                }
                (fd.ws_after, fd.next_poll, fd.ws_heard, fd.busy) = (now, now, now, false);
                (fd.whole_at, fd.asked) = (None, None);
            }
        }
        while let Ok(msg) = self.rx.try_recv() {
            let (msg, stale) = match msg {
                Msg::Stale(key, bars, mode, why) => (Msg::Bars(key, bars, mode), Some(why)),
                m => (m, None),
            };
            match msg {
                Msg::Stale(..) => {}
                Msg::Bars(key, bars, mode) => {
                    let Some(fd) = self.feeds.get_mut(&key) else { continue };
                    // 最後の数本だけ聞いたのに、持っている足とつながらない: そのあいだに MT5 が動き出した。広く取り直す
                    if matches!(mode, Mode::Merge) && source(&key.0) == "MT5" && apart(&fd.bars, &bars) && fd.whole_at.take().is_some() {
                        (fd.busy, fd.next_poll) = (false, now);
                        continue;
                    }
                    let mut changed = true;
                    if !matches!(mode, Mode::Older) {
                        fd.busy = false;
                        fd.fails = 0;
                        fd.filling = None;
                        if stale.is_none() {
                            fd.updated_ms = wall;
                        }
                        fd.stale = stale;
                    }
                    match mode {
                        Mode::Initial => {
                            if bars.is_empty() {
                                if fd.bars.is_empty() {
                                    let mt5 = source(&key.0) == "MT5";
                                    fd.status = Status::Error(if mt5 { MT5_WAITING.into() } else { crate::t("データがありません", "No data").into() });
                                    if !mt5 {
                                        fd.fails = 1;
                                        fd.next_poll = now + 60.0;
                                    }
                                }
                            } else {
                                // 長く空いたあとの取り直しでは、さかのぼった分と続かなくなるので入れ替える
                                if !fd.bars.is_empty() {
                                    (fd.no_more, fd.coarse_before, fd.capped) = (false, None, false);
                                    if source(&key.0) == "YAHOO" {
                                        fd.no_more = !(key.1.intraday() && key.1.ms() >= 300_000);
                                    }
                                }
                                fd.asked = None;
                                fd.whole_at = bars.last().map(|b| b.t).filter(|t| wall - t >= key.1.quiet());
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
                            changed = false;
                            for b in bars {
                                changed |= merge(&mut fd.bars, b, key.1);
                            }
                            // 取りに行ったときから最後の足が変わっていなければ、ここまでは揃っている
                            fd.whole_at = fd.asked.take().filter(|t| fd.bars.last().is_some_and(|b| b.t == *t)).or(fd.whole_at);
                            if fd.status == Status::Loading {
                                fd.status = Status::Polling;
                            }
                        }
                    }
                    fd.version += changed as u64;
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
                        if older {
                            fd.loading_more = false;
                            fd.older_after = now + 3.0;
                        } else {
                            // 間をのばしながら取り直す。足が出ているときは、止まっていることを画面に出す
                            fd.busy = false;
                            fd.fails += 1;
                            (fd.whole_at, fd.asked) = (None, None);
                            fd.fill_from = fd.filling.take().or(fd.fill_from);
                            fd.next_poll = now + if source(&key.0) == "MT5" { 3.0 } else { backoff(fd.fails) };
                            if fd.bars.is_empty() {
                                fd.status = Status::Error(e);
                            } else {
                                fd.stale = Some(e);
                            }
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
                // 最初の取得に失敗したら、間をのばしながら取り直す(アラートだけを見ている銘柄もここで戻る)。
                // MT5 は、データが届くまで聞き直す(聞くことで「この銘柄が欲しい」と MT5 側に伝わる)
                if source(&key.0) != "CSV" && !fd.busy && now >= fd.next_poll {
                    fd.busy = true;
                    fd.next_poll = now + if source(&key.0) == "MT5" { 2.0 } else { 60.0 };
                    to_init.push(key.clone());
                }
                continue;
            }
            let binance = source(&key.0) == "BINANCE";
            if binance && fd.ws.is_none() && now >= fd.ws_after {
                let url = format!("wss://data-stream.binance.vision/ws/{}@kline_{}", code(&key.0).to_lowercase(), key.1.binance());
                let ctx = self.ctx.clone();
                fd.ws_heard = now;
                match ewebsock::connect_with_wakeup(url, ewebsock::Options::default(), move || ctx.request_repaint()) {
                    Ok(pair) => fd.ws = Some(pair),
                    Err(_) => {
                        fd.ws_fails += 1;
                        fd.ws_after = now + backoff(fd.ws_fails);
                        fd.status = Status::Polling;
                    }
                }
            }
            let mut dropped = false;
            if let Some((_, rx)) = &fd.ws {
                while let Some(ev) = rx.try_recv() {
                    match ev {
                        ewebsock::WsEvent::Opened => {
                            fd.status = Status::Live;
                            fd.ws_heard = now;
                            // 切れていたあいだの足を埋める
                            fd.fill_from = fd.fill_from.or(fd.bars.last().map(|b| b.t));
                        }
                        ewebsock::WsEvent::Message(ewebsock::WsMessage::Text(txt)) => {
                            if let Ok(v) = serde_json::from_str::<Value>(&txt) {
                                let k = &v["k"];
                                if let Some(t) = k["t"].as_i64() {
                                    let b = Bar { t, o: f(&k["o"]), h: f(&k["h"]), l: f(&k["l"]), c: f(&k["c"]), v: f(&k["v"]), buy: Some(f(&k["V"])).filter(|x| x.is_finite()) };
                                    if b.c.is_finite() {
                                        // 1本以上飛んで届いたら、その間を取りに行く
                                        if let Some(last) = fd.bars.last().map(|b| b.t) {
                                            if key.1.bucket(t) > key.1.bucket(last) + 1 {
                                                fd.fill_from = fd.fill_from.or(Some(last));
                                            }
                                        }
                                        merge(&mut fd.bars, b, key.1);
                                        fd.version += 1;
                                        fd.status = Status::Live;
                                        (fd.ws_heard, fd.ws_fails, fd.updated_ms, fd.stale) = (now, 0, wall, None);
                                    }
                                }
                            }
                        }
                        // 取引が無くても、つながっていれば ping が来る
                        ewebsock::WsEvent::Message(_) => fd.ws_heard = now,
                        ewebsock::WsEvent::Error(_) | ewebsock::WsEvent::Closed => dropped = true,
                    }
                }
                // 何も届かなくなったら、切れたとみなす
                dropped |= now - fd.ws_heard > 90.0;
            }
            if dropped {
                // 配信が切れたら、数秒ごとの取り直しに切り替えて、間をあけながらつなぎ直す
                fd.ws = None;
                fd.ws_fails += 1;
                fd.ws_after = now + backoff(fd.ws_fails);
                fd.status = Status::Polling;
                fd.next_poll = fd.next_poll.min(now + 1.0);
            }
            let mt5 = source(&key.0) == "MT5";
            let polled = mt5 || source(&key.0) == "YAHOO" || (binance && fd.ws.is_none());
            let last = fd.bars[fd.bars.len() - 1].t;
            if fd.busy || (fd.fails > 0 && now < fd.next_poll) {
                continue;
            }
            let fill = fd.fill_from.take();
            if fill.is_some() || (polled && now >= fd.next_poll) {
                fd.busy = true;
                fd.filling = fill;
                fd.next_poll = now + if mt5 { 1.5 } else if binance { 4.0 } else { 15.0 };
                let from = fill.unwrap_or(last).min(last);
                let whole = fill.is_none() && fd.whole_at == Some(last);
                fd.asked = (!whole && wall - last >= key.1.quiet()).then_some(last);
                to_poll.push((key.clone(), from, whole));
            }
        }
        for (key, from, whole) in to_poll {
            self.fetch(&key, Mode::Merge, Some(from), whole);
        }
        for key in to_init {
            self.fetch(&key, Mode::Initial, None, false);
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

/// 届いた足が、持っている足より後ろから始まっているか(あいだが抜けているかもしれない)
fn apart(have: &[Bar], got: &[Bar]) -> bool {
    matches!((have.last(), got.first()), (Some(a), Some(b)) if b.t > a.t)
}

/// 新しく届いた足を取り込む。同じ足なら置き換え、新しければ足す。中身が変わったら true
fn merge(bars: &mut Vec<Bar>, b: Bar, tf: Tf) -> bool {
    let bucket = tf.bucket(b.t);
    let same = |x: &Bar, y: &Bar| (x.t, x.o, x.h, x.l, x.c, x.v, x.buy) == (y.t, y.o, y.h, y.l, y.c, y.v, y.buy);
    let put = |x: &mut Bar| {
        // 足の途中の時刻で届いていたものは、始まりの時刻が分かったらそちらに直す
        let new = Bar { t: x.t.min(b.t), ..b };
        let changed = !same(x, &new);
        *x = new;
        changed
    };
    match bars.last_mut() {
        // Yahoo は、動いている最中の1分足を「いまの値段」だけで返す。始値と、これまでの高値・安値を残して動かす
        Some(last) if tf.bucket(last.t) == bucket && flat(&b) => {
            let grown = Bar { h: last.h.max(b.c), l: last.l.min(b.c), c: b.c, ..*last };
            let changed = !same(last, &grown);
            *last = grown;
            return changed;
        }
        Some(last) if tf.bucket(last.t) == bucket => return put(last),
        Some(last) if b.t < last.t => {}
        _ => {
            bars.push(b);
            return true;
        }
    }
    let pos = bars.partition_point(|x| tf.bucket(x.t) < bucket);
    if pos < bars.len() && tf.bucket(bars[pos].t) == bucket {
        return put(&mut bars[pos]);
    }
    // 抜けていた足。いちばん古い足より前は、続いているか分からないので足さない
    if pos > 0 {
        bars.insert(pos, b);
    }
    pos > 0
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
    fn gaps_are_covered() {
        const DAY: i64 = 86_400_000;
        // 空いた長さに合わせて、取る範囲を広げる
        assert_eq!(Tf::M15.yahoo_update(600_000, false), Some("1d"));
        // 一晩閉じていた: "1d" は今日の分だけなので、昨日の残りが抜ける
        assert_eq!(Tf::M15.yahoo_update(12 * 3_600_000, false), Some("5d"));
        // 確かめたあとは、軽い取り方に戻す
        assert_eq!(Tf::M15.yahoo_update(3 * DAY, true), Some("1d"));
        assert_eq!(Tf::M15.yahoo_update(3 * DAY, false), Some("5d"));
        assert_eq!(Tf::M1.yahoo_update(12 * 3_600_000, false), Some("5d"));
        assert_eq!(Tf::M15.yahoo_update(10 * DAY, false), Some("1mo"));
        assert_eq!(Tf::M15.yahoo_update(100 * DAY, false), None);
        assert_eq!(Tf::M1.yahoo_update(20 * DAY, false), None);
        assert_eq!(Tf::H1.yahoo_update(DAY, false), Some("5d"));
        assert_eq!(Tf::D1.yahoo_update(60 * DAY, false), Some("all"));
        assert_eq!(Tf::W1.yahoo_update(20 * DAY, false), Some("1mo"));
        assert!(backoff(1) < backoff(3) && backoff(50) <= 60.0);
        // 足の始まり: 2024-01-03(水) → 週は 1/1(月)、月は 1/1
        let wed = 1_704_240_000_000 + 5 * 3_600_000;
        assert_eq!(Tf::W1.start(wed), 1_704_067_200_000);
        assert_eq!(Tf::Mo1.start(wed + 20 * DAY), 1_704_067_200_000);
        assert_eq!(Tf::H4.start(wed), 1_704_240_000_000 + 4 * 3_600_000);
        // Binance は、買い手から仕掛けた出来高も返す
        let v = serde_json::json!([[0, "1", "2", "0.5", "1.5", "10", 59999, "0", 5, "7", "0", "0"]]);
        assert_eq!(parse_binance(&v)[0].delta(), Some(4.0));
    }

    #[test]
    fn yahoo_live_row_joins_the_forming_bar() {
        const M: i64 = 60_000;
        let row = |t: i64, o: f64, h: f64, l: f64, c: f64, v: f64| Bar { t, o, h, l, c, v, buy: None };
        let full = |t: i64| row(t, 10.0, 12.0, 9.0, 11.0, 5.0);
        let flat = |t: i64, c: f64| row(t, c, c, c, c, 0.0);
        let fold = |tf: Tf, close: Option<i64>, mut b: Vec<Bar>| {
            fold_live(&mut b, tf, close);
            b.iter().map(|x| (x.t / M, x.h, x.c, x.v)).collect::<Vec<_>>()
        };
        // 1時間足の途中: 高値・出来高は残り、終値だけ新しくなる
        assert_eq!(fold(Tf::H1, None, vec![full(0), full(60 * M), flat(94 * M, 13.0)]), vec![(0, 12.0, 11.0, 5.0), (60, 13.0, 13.0, 5.0)]);
        // 次の足に入っていたら、時刻を足の始まりにそろえて足す(30分始まりの市場でも)
        assert_eq!(fold(Tf::H1, None, vec![full(30 * M), flat(91 * M, 13.0)]), vec![(30, 12.0, 11.0, 5.0), (90, 13.0, 13.0, 0.0)]);
        // 取引の終わりちょうどの行は、足にしない。ふつうに始まった足は残す
        assert_eq!(fold(Tf::M15, None, vec![full(0), flat(15 * M, 13.0)]).len(), 1);
        assert_eq!(fold(Tf::M15, None, vec![full(0), full(15 * M)]).len(), 2);
        // 日足: 同じ日の行はまとめ、夏時間で1時間早く始まる次の日は別の足
        assert_eq!(fold(Tf::D1, None, vec![full(0), flat(390 * M, 13.0)]), vec![(0, 13.0, 13.0, 5.0)]);
        assert_eq!(fold(Tf::D1, None, vec![full(870 * M), full((870 + 1380) * M)]).len(), 2);
    }

    #[test]
    fn yahoo_weeks_start_on_monday_everywhere() {
        const DAY: i64 = 86_400;
        // 2026-12-07(月)から2週間ぶんの日足。lead は、足の時刻が日付の変わり目からずれている秒数
        let reply = |size: &str, lead: i64| {
            let mon = 1_796_601_600 + lead;
            let days: Vec<i64> = (0..10).map(|i| mon + (i + i / 5 * 2) * DAY).collect();
            let row = |f: &dyn Fn(f64) -> f64| (0..10).map(|i| f(i as f64)).collect::<Vec<_>>();
            serde_json::json!({"chart": {"result": [{
                "meta": {"dataGranularity": size, "regularMarketPrice": 130.0, "regularMarketTime": days[9] + 6 * 3600},
                "timestamp": days,
                "indicators": {"quote": [{"open": row(&|i| 100.0 + i), "high": row(&|i| 102.0 + i), "low": row(&|i| 99.0 + i), "close": row(&|i| 101.0 + i), "volume": row(&|_| 10.0)}]}
            }]}})
        };
        // 東京(0時)・ニューヨーク(14:30)・夏時間の為替(前の日の23時)で、同じ月曜になる
        for lead in [0, 14 * 3600 + 1800, -3600] {
            let d = parse_yahoo(&reply("1d", lead), Tf::D1).unwrap();
            // 最後の日足には、いまの値段が入る
            assert_eq!((d.len(), d[9].c, d[9].h, d[8].c), (10, 130.0, 130.0, 109.0));
            let w = gather(&d, Tf::W1);
            assert_eq!(w.iter().map(|b| b.t).collect::<Vec<_>>(), [1_796_601_600_000, 1_797_206_400_000], "{lead}");
            assert_eq!((w[0].o, w[0].h, w[0].l, w[0].c, w[0].v), (100.0, 106.0, 99.0, 105.0, 50.0));
            assert_eq!((w[1].o, w[1].c), (105.0, 130.0));
            assert_eq!(gather(&d, Tf::Mo1).len(), 1);
        }
        // 頼んだものより粗い足は出さない
        assert!(parse_yahoo(&reply("1mo", 0), Tf::D1).is_err());
        assert!(parse_yahoo(&reply("1h", 0), Tf::H1).is_ok());
        // 月足は、月末でも毎回全部は取り直さない
        assert_eq!(Tf::Mo1.yahoo_update(30 * DAY * 1000, false), Some("3mo"));
    }

    #[test]
    fn forming_minute_bar_keeps_its_open_and_wicks() {
        let live = |t: i64, p: f64| Bar { t, o: p, h: p, l: p, c: p, v: 0.0, buy: None };
        let mut bars = vec![live(0, 10.0)];
        for p in [11.0, 13.0, 9.0, 12.0] {
            assert!(merge(&mut bars, live(60_000, p), Tf::M1));
        }
        let b = bars[1];
        assert_eq!((bars.len(), b.t, b.o, b.h, b.l, b.c), (2, 60_000, 11.0, 13.0, 9.0, 12.0));
        // 確定した足が届いたら、そちらにそろえる
        merge(&mut bars, Bar { t: 60_000, o: 10.5, h: 13.5, l: 8.5, c: 12.5, v: 7.0, buy: None }, Tf::M1);
        let b = bars[1];
        assert_eq!((b.o, b.h, b.l, b.c, b.v), (10.5, 13.5, 8.5, 12.5, 7.0));
        // 次の分は、また新しい足から
        merge(&mut bars, live(120_000, 12.6), Tf::M1);
        assert_eq!((bars.len(), bars[2].o, bars[2].h), (3, 12.6, 12.6));
    }

    #[test]
    fn unchanged_bars_do_not_count_as_new() {
        let b = |t: i64, c: f64| Bar { t, o: c, h: c, l: c, c, v: 1.0, buy: None };
        let mut bars = vec![b(0, 1.0), b(90_000, 2.0)];
        assert!(merge(&mut bars, b(60_000, 2.0), Tf::M1));
        assert_eq!(bars[1].t, 60_000);
        assert!(!merge(&mut bars, b(60_000, 2.0), Tf::M1));
        assert!(!merge(&mut bars, b(0, 1.0), Tf::M1));
        assert!(apart(&bars, &[b(120_000, 1.0)]) && !apart(&bars, &[b(60_000, 1.0)]));
    }

    #[test]
    fn merging() {
        let b = |t: i64, c: f64| Bar { t, o: c, h: c, l: c, c, v: 1.0, buy: None };
        let mut bars = vec![b(0, 1.0), b(60_000, 2.0)];
        merge(&mut bars, b(60_000, 3.0), Tf::M1);
        assert_eq!((bars.len(), bars[1].c), (2, 3.0));
        merge(&mut bars, b(120_000, 4.0), Tf::M1);
        assert_eq!(bars.len(), 3);
        merge(&mut bars, b(0, 9.0), Tf::M1);
        assert_eq!((bars.len(), bars[0].c), (3, 9.0));
        // 先に新しい足が届いていても、抜けていた足は間に入る。いちばん古い足より前は足さない
        merge(&mut bars, b(300_000, 8.0), Tf::M1);
        merge(&mut bars, b(180_000, 5.0), Tf::M1);
        merge(&mut bars, b(240_000, 6.0), Tf::M1);
        merge(&mut bars, b(-60_000, 1.0), Tf::M1);
        assert_eq!(bars.iter().map(|x| x.t / 60_000).collect::<Vec<_>>(), vec![0, 1, 2, 3, 4, 5]);
        // 日足は、同じ日の途中の時刻で届いても同じ足として置き換える
        let mut d = vec![b(86_400_000, 1.0)];
        merge(&mut d, b(86_400_000 + 3_600_000, 2.0), Tf::D1);
        assert_eq!((d.len(), d[0].t, d[0].c), (1, 86_400_000, 2.0));
    }
}
