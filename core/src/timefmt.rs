//! 日時の変換。外部ライブラリを使わず、必要な分だけ自前で持つ。

/// 1970-01-01 からの日数 → (年, 月, 日)
pub fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

pub fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let mp = if m > 2 { m - 3 } else { m + 9 } as i64;
    let doy = (153 * mp + 2) / 5 + d as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DateTime {
    pub year: i64,
    pub month: u32,
    pub day: u32,
    pub hour: u32,
    pub min: u32,
    pub sec: u32,
}

/// UTCミリ秒 → 指定した時差(分)での日時
pub fn to_datetime(ms: i64, offset_min: i32) -> DateTime {
    let s = ms.div_euclid(1000) + offset_min as i64 * 60;
    let days = s.div_euclid(86_400);
    let rem = s.rem_euclid(86_400) as u32;
    let (year, month, day) = civil_from_days(days);
    DateTime { year, month, day, hour: rem / 3600, min: rem % 3600 / 60, sec: rem % 60 }
}

pub fn fmt_full(ms: i64, offset_min: i32) -> String {
    let d = to_datetime(ms, offset_min);
    format!("{:04}/{:02}/{:02} {:02}:{:02}", d.year, d.month, d.day, d.hour, d.min)
}

/// 時差つきの書き方(ISO 8601)。読み直しても同じ時刻に戻る
pub fn fmt_iso(ms: i64, offset_min: i32) -> String {
    let d = to_datetime(ms, offset_min);
    let a = offset_min.abs();
    format!("{:04}-{:02}-{:02}T{:02}:{:02}:{:02}{}{:02}:{:02}", d.year, d.month, d.day, d.hour, d.min, d.sec, if offset_min < 0 { '-' } else { '+' }, a / 60, a % 60)
}

/// 日時の後ろの時差("Z" / "+09:00" / "-0500" / "+09")を切り離す: (残り, 時差の分)
fn split_offset(s: &str) -> (&str, i64) {
    if let Some(r) = s.strip_suffix(['Z', 'z']) {
        return (r, 0);
    }
    // 日付の区切りの "-" と間違えないよう、時刻(最初の ":"、無ければ "T" か空白)より後ろだけを見る
    let Some(clock) = s.find(':').or_else(|| s.find(['T', 't', ' '])) else { return (s, 0) };
    let Some(k) = s[clock..].find(['+', '-']).map(|k| k + clock) else { return (s, 0) };
    let d: String = s[k + 1..].chars().filter(|c| c.is_ascii_digit()).collect();
    let num = |r: &str| r.parse::<i64>().unwrap_or(0);
    let min = if d.len() >= 4 { num(&d[..2]) * 60 + num(&d[2..4]) } else { num(&d) * 60 };
    (&s[..k], if s.as_bytes()[k] == b'-' { -min } else { min })
}

/// "153500" / "1535" / "93000" のように区切りのない時刻を (時, 分, 秒) に
fn compact_clock(s: &str) -> Option<[i64; 3]> {
    let n: i64 = s.parse().ok()?;
    match s.len() {
        3 | 4 => Some([n / 100, n % 100, 0]),
        5 | 6 => Some([n / 10_000, n / 100 % 100, n % 100]),
        _ => None,
    }
}

/// "1700000000"(秒。ミリ・マイクロ・ナノ秒も桁数で見分ける) / "2024-01-31" / "2024/01/31 09:30:00" /
/// "20240131" / "20240131 153500" / "20240131153500" / "2024/01/31 3:35 PM" を UTC ミリ秒に。
/// 時差("Z"・"+09:00" など)が書かれていれば直し、無ければ UTC とみなす。
pub fn parse_time(s: &str) -> Option<i64> {
    let s = s.trim();
    if let Ok(n) = s.parse::<f64>() {
        let n = n as i64;
        if (19_000_101..=22_001_231).contains(&n) {
            let (y, m, d) = (n / 10_000, (n / 100 % 100) as u32, (n % 100) as u32);
            return Some(days_from_civil(y, m, d) * 86_400_000);
        }
        // 年月日と時刻がひとかたまりのもの(12桁・14桁)
        if s.bytes().all(|c| c.is_ascii_digit()) && (s.len() == 12 || s.len() == 14) {
            if let Some(t) = parse_time(&format!("{} {}", &s[..8], &s[8..])) {
                return Some(t);
            }
        }
        return Some(match n {
            100_000_000_000_000_001.. => n / 1_000_000,
            100_000_000_000_001.. => n / 1000,
            100_000_000_001.. => n,
            _ => n * 1000,
        });
    }
    let (s, off_min) = split_offset(s);
    let parts: Vec<&str> = s.split(|c: char| !c.is_ascii_digit()).filter(|p| !p.is_empty()).collect();
    let mut nums: Vec<i64> = parts.iter().filter_map(|p| p.parse().ok()).collect();
    if nums.len() != parts.len() {
        return None;
    }
    let lump = nums.first().is_some_and(|n| (19_000_101..=22_001_231).contains(n));
    // "20240131 09:30" のように、日付がひとかたまりのもの
    if lump {
        let n = nums.remove(0);
        nums.splice(0..0, [n / 10_000, n / 100 % 100, n % 100]);
    }
    if nums.len() < 3 || nums[0] < 1900 || !(1..=12).contains(&nums[1]) || !(1..=31).contains(&nums[2]) {
        return None;
    }
    let days = days_from_civil(nums[0], nums[1] as u32, nums[2] as u32);
    // 2月30日のような、無い日付
    if civil_from_days(days) != (nums[0], nums[1] as u32, nums[2] as u32) {
        return None;
    }
    let at = |k: usize| nums.get(k).copied().unwrap_or(0);
    let lone = parts.get(if lump { 1 } else { 3 }).filter(|_| !s.contains(':')).and_then(|p| compact_clock(p));
    let [mut h, mi, se] = lone.unwrap_or([at(3), at(4), at(5)]);
    let up = s.to_uppercase().replace('.', "");
    if (up.contains("PM") || up.contains("午後")) && h < 12 {
        h += 12;
    } else if (up.contains("AM") || up.contains("午前")) && h == 12 {
        h = 0;
    }
    // 24:00 は次の日の 0 時
    if !(h < 24 || (h == 24 && mi == 0 && se == 0)) || mi >= 60 || se >= 60 {
        return None;
    }
    Some((days * 86_400 + h * 3600 + mi * 60 + se - off_min * 60) * 1000)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn roundtrip() {
        let ms = parse_time("2024-02-29 13:45:10").unwrap();
        let d = to_datetime(ms, 0);
        assert_eq!((d.year, d.month, d.day, d.hour, d.min, d.sec), (2024, 2, 29, 13, 45, 10));
        assert_eq!(to_datetime(0, 540).hour, 9);
        assert_eq!(parse_time("20240101"), Some(1_704_067_200_000));
        assert_eq!(parse_time("20240101 01:00"), Some(1_704_070_800_000));
        assert_eq!(parse_time("2024-01-01T00:00:00-05:00"), Some(1_704_067_200_000 + 5 * 3_600_000));
        assert_eq!(parse_time("2024-13-40"), None);
        assert_eq!(parse_time("2024-02-30"), None);
        assert_eq!((parse_time("2024-01-01 25:00"), parse_time("2024-01-01 10:75")), (None, None));
        // 区切りのない時刻
        let at = |h: i64, m: i64, s: i64| Some(1_704_067_200_000 + (h * 3600 + m * 60 + s) * 1000);
        for (s, want) in [
            ("20240101 153500", at(15, 35, 0)), ("20240101 1535", at(15, 35, 0)), ("20240101 93000", at(9, 30, 0)), ("20240101 000000", at(0, 0, 0)),
            ("20240101153500", at(15, 35, 0)), ("202401011535", at(15, 35, 0)), ("20240101T153500Z", at(15, 35, 0)), ("20240101T153500+0900", at(6, 35, 0)),
            ("2024-01-01 153500", at(15, 35, 0)), ("2024-01-01 24:00", at(24, 0, 0)), ("2024-01-01 15:35:10.250", at(15, 35, 10)),
            ("2024/01/01 3:35 PM", at(15, 35, 0)), ("2024/01/01 12:05:00 AM", at(0, 5, 0)), ("2024/01/01 12:05 p.m.", at(12, 5, 0)), ("2024/01/01 午後3:35", at(15, 35, 0)),
            ("1704067200", at(0, 0, 0)), ("1704067200000", at(0, 0, 0)), ("1704067200000000", at(0, 0, 0)), ("1704067200000000000", at(0, 0, 0)),
        ] {
            assert_eq!(parse_time(s), want, "{s}");
        }
        for off in [0, 540, -300, 330] {
            assert_eq!(parse_time(&fmt_iso(1_704_070_800_000, off)), Some(1_704_070_800_000));
        }
    }
}
