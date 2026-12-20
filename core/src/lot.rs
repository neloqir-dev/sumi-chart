//! ロット数と pips の計算。注文はしない。
//! 銘柄ごとの決まり(1ロットの大きさ・1 pip の幅)は、よくある値を初めに入れ、使う人が直せるようにする。

pub const FIAT: [&str; 20] = [
    "USD", "JPY", "EUR", "GBP", "AUD", "NZD", "CAD", "CHF", "CNY", "CNH", "HKD", "SGD", "MXN", "ZAR", "TRY", "KRW", "SEK", "NOK", "INR", "THB",
];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Fx,
    Metal,
    Coin,
    Share,
    Other,
}

/// 銘柄の決まり
#[derive(Clone, PartialEq, Debug)]
pub struct Spec {
    pub kind: Kind,
    /// 数える物(USDJPY なら USD)。分からなければ空
    pub base: String,
    /// 値段の通貨。分からなければ空
    pub quote: String,
    /// 1 pip の値幅。決まりの無い銘柄は 0
    pub pip: f64,
    /// 1ロットの大きさ
    pub contract: f64,
    /// 注文できる刻み(いちばん小さいロットも同じとみなす)
    pub step: f64,
    /// 1ロットの大きさが業者によって違い、確かめてもらう必要がある
    pub check: bool,
}

/// 銘柄名("YAHOO:USDJPY=X" など)から、よくある決まりを当てる
pub fn spec(symbol: &str, price: f64) -> Spec {
    let (src, code) = symbol.split_once(':').unwrap_or(("", symbol));
    let code = code.to_uppercase();
    let mk = |kind, base: &str, quote: &str, pip, contract, step, check| Spec { kind, base: base.into(), quote: quote.into(), pip, contract, step, check };
    match src {
        "BINANCE" => {
            for q in ["USDT", "USDC", "FDUSD", "TUSD", "BTC", "ETH", "BNB", "JPY", "EUR", "TRY"] {
                if let Some(b) = code.strip_suffix(q).filter(|b| !b.is_empty()) {
                    return mk(Kind::Coin, b, q, 0.0, 1.0, coin_step(q, price), false);
                }
            }
            mk(Kind::Coin, &code, "", 0.0, 1.0, coin_step("", price), false)
        }
        "YAHOO" => {
            if let Some(x) = code.strip_suffix("=X") {
                // "JPY=X" は USDJPY のこと
                let pair = if x.len() == 3 { format!("USD{x}") } else { x.to_string() };
                return match split6(&pair) {
                    Some((b, q)) => pair_spec(b, q),
                    None => mk(Kind::Other, "", "", 0.0, 1.0, 0.01, true),
                };
            }
            if let Some(x) = code.strip_suffix("=F") {
                let (contract, pip) = match x {
                    "GC" => (100.0, 0.1),
                    "SI" => (5000.0, 0.01),
                    "CL" => (1000.0, 0.01),
                    _ => return mk(Kind::Other, "", "USD", 0.0, 1.0, 1.0, true),
                };
                return mk(Kind::Other, "", "USD", pip, contract, 1.0, true);
            }
            if code.starts_with('^') {
                let q = match code.as_str() {
                    "^N225" | "^TPX" => "JPY",
                    "^FTSE" => "GBP",
                    "^GDAXI" | "^FCHI" | "^STOXX50E" => "EUR",
                    "^HSI" => "HKD",
                    "^GSPC" | "^DJI" | "^IXIC" | "^NDX" | "^RUT" | "^VIX" | "^SOX" => "USD",
                    _ => "",
                };
                return mk(Kind::Other, "", q, 0.0, 1.0, 0.01, true);
            }
            if let Some((b, q)) = code.rsplit_once('-').filter(|x| FIAT.contains(&x.1)) {
                return mk(Kind::Coin, b, q, 0.0, 1.0, coin_step(q, price), false);
            }
            let (q, step) = match code.rsplit_once('.').map(|x| x.1) {
                None => ("USD", 1.0),
                Some("T") => ("JPY", 100.0),
                // ロンドンの株はペンス(1ポンドの 100 分の 1)で出る
                Some("L") => ("GBX", 1.0),
                Some("DE" | "F" | "PA" | "AS" | "MI" | "MC" | "BR" | "LS" | "HE" | "VI" | "IR") => ("EUR", 1.0),
                Some("HK") => ("HKD", 100.0),
                Some("SS" | "SZ") => ("CNY", 100.0),
                Some("KS" | "KQ") => ("KRW", 1.0),
                Some("TO" | "V") => ("CAD", 1.0),
                Some("AX") => ("AUD", 1.0),
                Some("NZ") => ("NZD", 1.0),
                Some("SI") => ("SGD", 100.0),
                Some("SW") => ("CHF", 1.0),
                _ => ("", 1.0),
            };
            mk(Kind::Share, "", q, 0.0, 1.0, step, false)
        }
        "MT5" => {
            // 業者の付けた記号(USDJPY.r、#AAPL など)を外して見る
            let name: String = code.chars().skip_while(|c| !c.is_ascii_alphabetic()).take_while(|c| c.is_ascii_alphanumeric()).collect();
            let name = match name.as_str() {
                "GOLD" => "XAUUSD",
                "SILVER" => "XAGUSD",
                n => n,
            };
            match split6(name) {
                Some((b, q)) => pair_spec(b, q),
                None => mk(Kind::Other, "", "", 0.0, 1.0, 0.01, true),
            }
        }
        _ => mk(Kind::Other, "", "", 0.0, 1.0, 1.0, true),
    }
}

/// 先頭の6文字を、3文字ずつに分ける。後ろの3文字が通貨でなければ None
fn split6(s: &str) -> Option<(&str, &str)> {
    let (b, q) = (s.get(..3)?, s.get(3..6)?);
    FIAT.contains(&q).then_some((b, q))
}

fn pair_spec(b: &str, q: &str) -> Spec {
    let s = |kind, pip, contract, check| Spec { kind, base: b.into(), quote: q.into(), pip, contract, step: 0.01, check };
    if FIAT.contains(&b) {
        return s(Kind::Fx, if matches!(q, "JPY" | "KRW") { 0.01 } else { 0.0001 }, 100_000.0, false);
    }
    // 金の 1 pip は業者によって 0.1 と 0.01 がある。円建てなどには決まりが無い
    let usd = q == "USD";
    match b {
        "XAU" => s(Kind::Metal, if usd { 0.1 } else { 0.0 }, 100.0, true),
        "XAG" => s(Kind::Metal, if usd { 0.01 } else { 0.0 }, 5000.0, true),
        "XPT" | "XPD" => s(Kind::Metal, 0.0, 100.0, true),
        _ => s(Kind::Other, 0.0, 1.0, true),
    }
}

/// 暗号資産の数量の刻みの目安(ドル建てなら、刻み1つが1ドル以下になるところ)
fn coin_step(quote: &str, price: f64) -> f64 {
    if matches!(quote, "BTC" | "ETH" | "BNB" | "") {
        return 0.0001;
    }
    let p = if quote == "JPY" { price / 100.0 } else { price };
    if !(p.is_finite() && p > 1.0) {
        return 1.0;
    }
    10f64.powi((-p.log10()).floor().max(-8.0) as i32)
}

/// from の金額を to に直すのに使う銘柄と、その前に掛ける数。銘柄の値段をすべて掛けると、換算の値になる。
/// どちらかが分からなければ None
pub fn legs(from: &str, to: &str) -> Option<(f64, Vec<String>)> {
    let (k, cur, mut v) = match from {
        "" => return None,
        "GBX" => (0.01, "GBP", vec![]),
        // ドルに連動する暗号資産は、1ドルとみなす
        "USDT" | "USDC" | "FDUSD" | "TUSD" => (1.0, "USD", vec![]),
        c if FIAT.contains(&c) => (1.0, c, vec![]),
        c => (1.0, "USD", vec![format!("BINANCE:{c}USDT")]),
    };
    if !FIAT.contains(&to) {
        return None;
    }
    if cur != to {
        v.push(format!("YAHOO:{cur}{to}=X"));
    }
    Some((k, v))
}

/// 売買にかかる費用
#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub struct Cost {
    /// 買値と売値の差(値幅)。損切りでも利確でもかかる
    pub spread: f64,
    /// 損切りが、決めた値段から悪い方へずれる分(値幅)。利確は指値なので、ずれないとみなす
    pub slip: f64,
    /// 1ロットの往復の手数料(口座の通貨)
    pub fee: f64,
    /// 売買した金額に対する、片道の手数料(%)
    pub pct: f64,
}

impl Cost {
    /// value は、値段が 1 動いたときの1ロットの損益(1ロットの大きさ × 換算の値)
    fn fees(&self, entry: f64, exit: f64, value: f64) -> f64 {
        self.fee + self.pct / 100.0 * (entry + exit) * value
    }

    /// 損切りになったときの、1ロットの損失(費用こみ、正の数)
    pub fn loss(&self, entry: f64, stop: f64, value: f64) -> f64 {
        ((entry - stop).abs() + self.spread + self.slip) * value + self.fees(entry, stop, value)
    }

    /// move_ だけ有利に動いて利確したときの、1ロットの損益(費用を引いたもの。費用の方が大きければ負)
    pub fn gain(&self, entry: f64, target: f64, move_: f64, value: f64) -> f64 {
        (move_ - self.spread) * value - self.fees(entry, target, value)
    }
}

/// 損失が risk をこえない、いちばん大きいロット数(刻みで切り捨て)。
/// いちばん小さいロットでもこえるなら 0、計算できなければ None
pub fn lots_for(risk: f64, loss_per_lot: f64, step: f64) -> Option<f64> {
    let n = risk / loss_per_lot / step;
    if !(n.is_finite() && risk > 0.0 && loss_per_lot > 0.0 && step > 0.0) {
        return None;
    }
    // 0.5 が 0.49999… になって1つ下へ落ちないように、ごくわずかだけ足す
    let k = (n * (1.0 + 1e-9)).floor();
    Some(round_to(k * step, step))
}

/// 掛け算で出た端数(0.30000000000000004 など)を、刻みの桁で丸める
fn round_to(v: f64, step: f64) -> f64 {
    let p = 10f64.powi(digits(step) as i32);
    (v * p).round() / p
}

/// 刻みを書くのに要る小数の桁数
pub fn digits(step: f64) -> usize {
    (0..10).find(|&d| {
        let x = step * 10f64.powi(d as i32);
        x >= 0.999 && (x - x.round()).abs() < 1e-6 * x
    }).unwrap_or(10)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn near(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-6 * b.abs().max(1.0)
    }

    #[test]
    fn fx() {
        let s = spec("YAHOO:USDJPY=X", 156.0);
        assert_eq!((s.kind, s.base.as_str(), s.quote.as_str(), s.pip, s.contract), (Kind::Fx, "USD", "JPY", 0.01, 100_000.0));
        // 100万円の1% = 1万円。20 pips なら 0.5 ロット
        let loss = Cost::default().loss(156.0, 155.8, s.contract);
        assert!(near(loss, 20_000.0));
        assert_eq!(lots_for(10_000.0, loss, s.step), Some(0.5));
        // ユーロドル: 50 pips = 500ドル = 75,000円。0.1333… は切り捨てて 0.13
        let s = spec("MT5:EURUSD.r", 1.1);
        assert_eq!((s.kind, s.quote.as_str(), s.pip), (Kind::Fx, "USD", 0.0001));
        let loss = Cost::default().loss(1.1, 1.095, s.contract * 150.0);
        assert!(near(loss, 75_000.0));
        assert_eq!(lots_for(10_000.0, loss, s.step), Some(0.13));
        assert_eq!(spec("YAHOO:JPY=X", 156.0).base, "USD");
    }

    #[test]
    fn costs() {
        // ドル円10万通貨: 損切り20・スプレッド0.5・すべり1 pips と、往復700円
        let c = Cost { spread: 0.005, slip: 0.01, fee: 700.0, pct: 0.0 };
        let loss = c.loss(156.0, 155.8, 100_000.0);
        assert!(near(loss, 21_500.0 + 700.0));
        assert_eq!(lots_for(10_000.0, loss, 0.01), Some(0.45));
        // 売りでも同じだけ悪くなる
        assert!(near(c.loss(156.0, 156.2, 100_000.0), loss));
        // 利確には、すべりを入れない
        assert!(near(c.gain(156.0, 156.4, 0.4, 100_000.0), 39_500.0 - 700.0));
        // 費用の方が大きければ、利確しても損
        assert!(c.gain(156.0, 156.001, 0.001, 100_000.0) < 0.0);
        // 片道 0.1%: 建てるときと閉じるときの両方の金額にかかる
        let c = Cost { pct: 0.1, ..Default::default() };
        assert!(near(c.loss(100.0, 90.0, 1.0), 10.0 + 0.1 + 0.09));
        assert!(near(c.gain(100.0, 120.0, 20.0, 1.0), 20.0 - 0.1 - 0.12));
    }

    #[test]
    fn never_over_the_risk() {
        for k in 1..400 {
            let (risk, loss) = (k as f64 * 137.0, 1000.0 + k as f64 * 91.7);
            for step in [0.01, 0.1, 1.0, 0.00001] {
                let n = lots_for(risk, loss, step).unwrap();
                assert!(n * loss <= risk * (1.0 + 1e-8), "{n} {loss} {risk}");
                assert!((n + step) * loss > risk * (1.0 - 1e-8));
            }
        }
        assert_eq!(lots_for(100.0, 20_000.0, 0.01), Some(0.0));
        assert_eq!(lots_for(100.0, 0.0, 0.01), None);
        assert_eq!(lots_for(0.0, 10.0, 0.01), None);
        assert_eq!(lots_for(3.0, 10.0, 0.1), Some(0.3));
    }

    #[test]
    fn other_symbols() {
        let g = spec("MT5:XAUUSDm", 4000.0);
        assert_eq!((g.kind, g.contract, g.pip, g.check), (Kind::Metal, 100.0, 0.1, true));
        assert_eq!(spec("MT5:GOLD", 4000.0).quote, "USD");
        assert_eq!(spec("MT5:XAUJPY", 600_000.0).pip, 0.0);
        let j = spec("YAHOO:7203.T", 3000.0);
        assert_eq!((j.kind, j.quote.as_str(), j.step), (Kind::Share, "JPY", 100.0));
        assert_eq!(spec("YAHOO:AAPL", 200.0).quote, "USD");
        assert_eq!(spec("YAHOO:BRK-B", 480.0).kind, Kind::Share);
        assert_eq!(spec("YAHOO:BTC-USD", 90_000.0).base, "BTC");
        // 分からない銘柄は、当てずっぽうで通貨を決めない
        assert_eq!(spec("MT5:#AAPL", 200.0).quote, "");
        assert!(spec("MT5:JP225", 50_000.0).check);
        assert_eq!(spec("CSV:a.csv", 1.0).quote, "");
        // 日本語の銘柄名でも落ちない
        assert_eq!(spec("MT5:日経225", 1.0).quote, "");
        assert_eq!(spec("CSV:為替ドル円", 1.0).quote, "");
    }

    #[test]
    fn coins() {
        let s = |sym, p| spec(sym, p);
        let b = s("BINANCE:BTCUSDT", 90_000.0);
        assert_eq!((b.base.as_str(), b.quote.as_str(), b.step), ("BTC", "USDT", 0.00001));
        assert_eq!(s("BINANCE:ETHUSDT", 3000.0).step, 0.0001);
        assert_eq!(s("BINANCE:SOLUSDT", 150.0).step, 0.001);
        assert_eq!(s("BINANCE:DOGEUSDT", 0.2).step, 1.0);
        assert_eq!(s("BINANCE:ETHBTC", 0.03).quote, "BTC");
        assert_eq!(s("BINANCE:BTCUSDT", f64::NAN).step, 1.0);
    }

    #[test]
    fn conversion() {
        assert_eq!(legs("JPY", "JPY"), Some((1.0, vec![])));
        assert_eq!(legs("USD", "JPY"), Some((1.0, vec!["YAHOO:USDJPY=X".into()])));
        assert_eq!(legs("USDT", "USD"), Some((1.0, vec![])));
        assert_eq!(legs("GBX", "JPY"), Some((0.01, vec!["YAHOO:GBPJPY=X".into()])));
        assert_eq!(legs("BTC", "JPY"), Some((1.0, vec!["BINANCE:BTCUSDT".into(), "YAHOO:USDJPY=X".into()])));
        assert_eq!(legs("", "JPY"), None);
    }

    #[test]
    fn step_digits() {
        assert_eq!([100.0, 1.0, 0.1, 0.01, 0.25, 0.00001].map(digits), [0, 0, 1, 2, 2, 5]);
    }
}
