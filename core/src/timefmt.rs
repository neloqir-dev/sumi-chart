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

/// "1700000000" / "1700000000000" / "2024-01-31" / "2024/01/31 09:30:00" / "20240131" を UTC ミリ秒に。
pub fn parse_time(s: &str) -> Option<i64> {
    let s = s.trim();
    if let Ok(n) = s.parse::<f64>() {
        let n = n as i64;
        if (19_000_101..=22_001_231).contains(&n) {
            let (y, m, d) = (n / 10_000, (n / 100 % 100) as u32, (n % 100) as u32);
            return Some(days_from_civil(y, m, d) * 86_400_000);
        }
        return Some(if n > 100_000_000_000 { n } else { n * 1000 });
    }
    let nums: Vec<i64> = s
        .split(|c: char| !c.is_ascii_digit())
        .filter(|p| !p.is_empty())
        .filter_map(|p| p.parse().ok())
        .collect();
    if nums.len() < 3 || nums[0] < 1900 {
        return None;
    }
    let days = days_from_civil(nums[0], nums[1] as u32, nums[2] as u32);
    let h = nums.get(3).copied().unwrap_or(0);
    let mi = nums.get(4).copied().unwrap_or(0);
    let se = nums.get(5).copied().unwrap_or(0);
    Some((days * 86_400 + h * 3600 + mi * 60 + se) * 1000)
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
    }
}
