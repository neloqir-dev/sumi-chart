//! 業者のサーバーの夏時間。
//!
//! MT5 の足には業者のサーバーの時刻が付いていて、MT5 側のプログラム(SumiBridge)は、そこから「今の時差」を
//! 1つだけ引いて送ってくる。夏と冬で時差が変わる業者では、反対の季節の足が1時間ずれるので、ここで足ごとに直す。
//!
//! 業者がどの決まりで動いているかは MT5 からは聞けない。為替は毎週、ニューヨークの日曜 17:00 に開くので、
//! 週の始まりの足がどの時刻で届くかを見て見分ける。

pub const HOUR: i64 = 3_600_000;
const DAY: i64 = 24 * HOUR;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Rule {
    /// 1年じゅう同じ時差
    Fixed,
    /// 米国の夏時間(ニューヨークの 17:00 を1日の区切りにする業者)
    Us,
    /// 欧州の夏時間
    Eu,
}

const ALL: [Rule; 3] = [Rule::Fixed, Rule::Us, Rule::Eu];

/// 1970-01-01 からの日数
fn days(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
    era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468
}

fn year(ms: i64) -> i64 {
    let z = ms.div_euclid(DAY) + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    yoe + era * 400 + i64::from(doy >= 306) // 3月から数えた年なので、1・2月は次の年
}

/// その日を含めて、あとの最初の日曜(1970-01-01 は木曜)
fn sunday_from(day: i64) -> i64 {
    day + (3 - day).rem_euclid(7)
}

/// その月の n 回目の日曜
fn nth_sunday(y: i64, m: i64, n: i64) -> i64 {
    sunday_from(days(y, m, 1)) + 7 * (n - 1)
}

/// その月の最後の日曜(m は 11 まで)
fn last_sunday(y: i64, m: i64) -> i64 {
    sunday_from(days(y, m + 1, 1)) - 7
}

impl Rule {
    pub fn name(self) -> &'static str {
        match self {
            Rule::Fixed => "fixed",
            Rule::Us => "us",
            Rule::Eu => "eu",
        }
    }
    pub fn parse(s: &str) -> Option<Rule> {
        ALL.into_iter().find(|r| r.name() == s.trim())
    }
    /// 保存ファイルの先頭に入れる番号(0 は「まだ直していない」)
    pub fn code(self) -> u8 {
        self as u8 + 1
    }
    pub fn from_code(c: u8) -> Option<Rule> {
        ALL.into_iter().find(|r| r.code() == c)
    }

    /// その時刻(UTC)が夏時間か
    pub fn summer(self, t: i64) -> bool {
        let y = year(t);
        let (from, to) = match self {
            Rule::Fixed => return false,
            Rule::Us => {
                let from = match y {
                    2007.. => nth_sunday(y, 3, 2),
                    1987..=2006 => nth_sunday(y, 4, 1),
                    1975 => days(1975, 2, 23),
                    1974 => days(1974, 1, 6),
                    1967..=1986 => last_sunday(y, 4),
                    _ => return false,
                };
                let to = if y >= 2007 { nth_sunday(y, 11, 1) } else { last_sunday(y, 10) };
                // どちらもニューヨークの午前2時
                (from * DAY + 7 * HOUR, to * DAY + 6 * HOUR)
            }
            Rule::Eu => {
                if y < 1981 {
                    return false;
                }
                (last_sunday(y, 3) * DAY + HOUR, last_sunday(y, if y >= 1996 { 10 } else { 9 }) * DAY + HOUR)
            }
        };
        (from..to).contains(&t)
    }

    /// 夏時間の分(冬なら 0)
    pub fn extra(self, t: i64) -> i64 {
        if self.summer(t) { HOUR } else { 0 }
    }

    /// 前後3日のうちに切り替わるか。業者の時計が切り替わる時刻は、暦どおりとは限らない
    pub fn near_switch(self, t: i64) -> bool {
        self.summer(t - 3 * DAY) != self.summer(t + 3 * DAY)
    }

    /// MT5 側から届いた時刻を、本当の UTC に直す。
    /// shift は、MT5 側が冬の時差より余計に引いた分(夏に送ってきたものなら1時間)
    pub fn from_ea(self, t: i64, shift: i64) -> i64 {
        self.from_wall(t + shift)
    }

    /// 本当の UTC を、MT5 側の数え方に戻す
    pub fn to_ea(self, t: i64, shift: i64) -> i64 {
        self.wall(t) - shift
    }

    /// 業者の時計の目盛り(冬の時差だけを引いたもの)
    pub fn wall(self, t: i64) -> i64 {
        t + self.extra(t)
    }

    pub fn from_wall(self, w: i64) -> i64 {
        if self.summer(w - HOUR) { w - HOUR } else { w }
    }
}

/// 為替の1週間の始まり(ニューヨークの日曜 17:00)のうち、t に一番近いもの
fn week_open(t: i64) -> i64 {
    let day = sunday_from((t - 3 * DAY - DAY / 2).div_euclid(DAY));
    let at = |d: i64| {
        let w = d * DAY + 22 * HOUR;
        if Rule::Us.summer(w) { w - HOUR } else { w }
    };
    [at(day), at(day + 7)].into_iter().min_by_key(|o| (o - t).abs()).unwrap_or(t)
}

/// 為替の足(1時間以下、時刻は MT5 側の数え方のまま)の時刻から、業者の夏時間の決まりを見分ける。
/// はっきりしないうちは None
pub fn detect(times: &[i64]) -> Option<Rule> {
    // 決まりを変えた業者もあるので、直近3年だけを見る
    let last = *times.last()?;
    let times = &times[times.partition_point(|t| *t < last - 3 * 365 * DAY)..];
    let weeks: Vec<(i64, i64)> = times
        .windows(2)
        .filter(|p| p[1] - p[0] > 36 * HOUR)
        .filter_map(|p| {
            let open = week_open(p[1]);
            let late = (p[1] - open).div_euclid(HOUR);
            // 祝日などで遅れて始まった週は使わない
            (-3..=3).contains(&late).then_some((open, late))
        })
        .collect();
    let summers = weeks.iter().filter(|w| Rule::Us.summer(w.0)).count();
    if weeks.len() < 20 || summers < 3 || weeks.len() - summers < 3 {
        return None;
    }
    // その決まりどおりなら、夏時間の分を除くと、毎週同じ時刻に始まって見える
    let fit = |r: Rule| {
        let rest: Vec<i64> = weeks.iter().map(|(open, late)| late - i64::from(r.summer(*open))).collect();
        (-4..=3).map(|k| rest.iter().filter(|x| **x == k).count()).max().unwrap_or(0)
    };
    let mut score: Vec<(usize, Rule)> = ALL.into_iter().map(|r| (fit(r), r)).collect();
    score.sort_by_key(|s| std::cmp::Reverse(s.0));
    // 米国と欧州の違いは、切り替わりの日がずれる年に数週だけ出る
    (score[0].0 * 10 >= weeks.len() * 9 && score[0].0 >= score[1].0 + 2).then_some(score[0].1)
}

/// 為替の銘柄か(業者ごとの EURUSD.r のような名前も)。見分けに使うだけなので、主な通貨どうしに限る
pub fn is_fx(sym: &str) -> bool {
    const C: [&str; 8] = ["USD", "EUR", "JPY", "GBP", "CHF", "AUD", "NZD", "CAD"];
    matches!((sym.get(..3), sym.get(3..6)), (Some(a), Some(b)) if a != b && C.contains(&a) && C.contains(&b))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(y: i64, m: i64, d: i64, h: i64) -> i64 {
        days(y, m, d) * DAY + h * HOUR
    }

    #[test]
    fn summer_time_dates() {
        for (y, t) in [(1969, at(1969, 12, 31, 23)), (1970, 0), (2024, at(2024, 2, 29, 0)), (2025, at(2025, 12, 31, 23)), (2026, at(2026, 1, 1, 0))] {
            assert_eq!(year(t), y);
        }
        let edge = |r: Rule, t: i64, on: bool| assert!(r.summer(t) == on && r.summer(t - 1) != on, "{r:?} {t}");
        edge(Rule::Us, at(2026, 3, 8, 7), true);
        edge(Rule::Us, at(2026, 11, 1, 6), false);
        edge(Rule::Us, at(2006, 4, 2, 7), true);
        edge(Rule::Us, at(2006, 10, 29, 6), false);
        edge(Rule::Us, at(1986, 4, 27, 7), true);
        edge(Rule::Us, at(1974, 1, 6, 7), true);
        edge(Rule::Eu, at(2026, 3, 29, 1), true);
        edge(Rule::Eu, at(2026, 10, 25, 1), false);
        edge(Rule::Eu, at(1995, 9, 24, 1), false);
        assert!(!Rule::Fixed.summer(at(2026, 7, 1, 0)) && !Rule::Us.summer(at(1960, 7, 1, 0)));
    }

    #[test]
    fn there_and_back() {
        for r in ALL {
            assert_eq!((Rule::parse(r.name()), Rule::from_code(r.code())), (Some(r), Some(r)));
            for shift in [0, HOUR] {
                let mut last = i64::MIN;
                for h in 0..24 * 400 {
                    let t = at(2025, 12, 1, 0) + h * HOUR;
                    // 秋に時計が戻る1時間だけは、業者の時計で同じ時刻が2度あるので、元には戻らない
                    let back = r.from_ea(r.to_ea(t, shift), shift);
                    assert!(back == t || (back == t - HOUR && !r.summer(t) && r.summer(t - HOUR)), "{r:?} {t}");
                    assert!(back >= last);
                    last = back;
                }
            }
        }
        assert_eq!(Rule::from_code(0), None);
        // 冬に聞いた夏の足は、1時間あとの時刻で届いている
        assert_eq!(Rule::Us.from_ea(at(2026, 7, 1, 13), 0), at(2026, 7, 1, 12));
        // 夏に聞いた冬の足は、1時間前の時刻で届いている
        assert_eq!(Rule::Us.from_ea(at(2026, 1, 7, 13), HOUR), at(2026, 1, 7, 14));
        assert_eq!(Rule::Us.from_ea(at(2026, 12, 18, 21), 0), at(2026, 12, 18, 21));
    }

    #[test]
    fn tells_brokers_apart() {
        // ニューヨークの日曜 17:00 から金曜 17:00 までの1時間足を、その業者の数え方で作る
        let feed = |r: Rule, from: i64, weeks: i64, late: i64| -> Vec<i64> {
            let first = week_open(from);
            let mut out = Vec::new();
            for w in 0..weeks {
                let open = week_open(first + w * 7 * DAY);
                out.extend((late..5 * 24).map(|h| r.to_ea(open + h * HOUR, 0)));
            }
            out
        };
        for r in ALL {
            assert_eq!(detect(&feed(r, at(2026, 2, 22, 0), 42, 0)), Some(r));
            assert_eq!(detect(&feed(r, at(2015, 1, 4, 0), 600, 1)), Some(r));
            // 片方の季節しかないうちは決めない
            assert_eq!(detect(&feed(r, at(2026, 4, 5, 0), 25, 0)), None);
        }
        assert_eq!(detect(&[]), None);
        assert!(is_fx("EURUSD") && is_fx("USDJPY.r") && !is_fx("NVDA") && !is_fx("XAUUSD") && !is_fx("USDUSD") && !is_fx("日経平均"));
    }
}
