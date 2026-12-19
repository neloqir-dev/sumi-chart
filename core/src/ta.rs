//! 系列(スライス)に対する基本計算。NaN は「値なし」として扱う。

pub const NAN: f64 = f64::NAN;

pub fn sma(src: &[f64], n: usize) -> Vec<f64> {
    let n = n.max(1);
    let mut out = vec![NAN; src.len()];
    // 足したり引いたりを続けると、こぼれた端数がたまる。lost にためて戻し、同じ値が続いたところでは捨てる
    // (出来高 0 が続いた区間で、0 ではないごみが残るため)
    let (mut sum, mut lost, mut nans, mut run) = (0.0f64, 0.0f64, 0usize, 0usize);
    for i in 0..src.len() {
        let x = src[i];
        let mut add = |v: f64| {
            let t = sum + v;
            lost += if sum.abs() >= v.abs() { (sum - t) + v } else { (v - t) + sum };
            sum = t;
        };
        if x.is_nan() { nans += 1 } else { add(x) }
        if i >= n {
            let y = src[i - n];
            if y.is_nan() { nans -= 1 } else { add(-y) }
        }
        run = if i > 0 && src[i - 1] == x { run + 1 } else { 1 };
        if run >= n {
            (sum, lost) = (x * n as f64, 0.0);
        }
        if i + 1 >= n && nans == 0 {
            out[i] = if run >= n { x } else { (sum + lost) / n as f64 };
        }
    }
    out
}

/// 指数平滑。最初の値は先頭 n 本の単純平均。
pub fn ema_alpha(src: &[f64], n: usize, alpha: f64) -> Vec<f64> {
    let n = n.max(1);
    let mut out = vec![NAN; src.len()];
    let (mut prev, mut sum, mut cnt) = (NAN, 0.0, 0usize);
    for i in 0..src.len() {
        let x = src[i];
        if x.is_nan() {
            out[i] = prev;
            continue;
        }
        if prev.is_nan() {
            sum += x;
            cnt += 1;
            if cnt == n {
                prev = sum / n as f64;
                out[i] = prev;
            }
        } else {
            prev = alpha * x + (1.0 - alpha) * prev;
            out[i] = prev;
        }
    }
    out
}

pub fn ema(src: &[f64], n: usize) -> Vec<f64> {
    ema_alpha(src, n, 2.0 / (n.max(1) as f64 + 1.0))
}

/// ワイルダーの平滑(RSI・ATR で使う)
pub fn rma(src: &[f64], n: usize) -> Vec<f64> {
    ema_alpha(src, n, 1.0 / n.max(1) as f64)
}

pub fn wma(src: &[f64], n: usize) -> Vec<f64> {
    let n = n.max(1);
    let mut out = vec![NAN; src.len()];
    let denom = (n * (n + 1)) as f64 / 2.0;
    for i in (n - 1)..src.len() {
        let mut s = 0.0;
        for k in 0..n {
            s += src[i - k] * (n - k) as f64;
        }
        out[i] = s / denom;
    }
    out
}

pub fn vwma(src: &[f64], vol: &[f64], n: usize) -> Vec<f64> {
    let pv: Vec<f64> = src.iter().zip(vol).map(|(a, b)| a * b).collect();
    let (a, b) = (sma(&pv, n), sma(vol, n));
    a.iter().zip(&b).map(|(x, y)| x / y).collect()
}

pub fn hma(src: &[f64], n: usize) -> Vec<f64> {
    let n = n.max(2);
    let (a, b) = (wma(src, n / 2), wma(src, n));
    let d: Vec<f64> = a.iter().zip(&b).map(|(x, y)| 2.0 * x - y).collect();
    wma_skipnan(&d, (n as f64).sqrt().floor() as usize)
}

/// 先頭の NaN を飛ばして WMA を取る
fn wma_skipnan(src: &[f64], n: usize) -> Vec<f64> {
    let start = src.iter().position(|x| !x.is_nan()).unwrap_or(src.len());
    let mut out = vec![NAN; start];
    out.extend(wma(&src[start..], n));
    out
}

pub fn dema(src: &[f64], n: usize) -> Vec<f64> {
    let e1 = ema(src, n);
    let e2 = ema(&e1, n);
    e1.iter().zip(&e2).map(|(a, b)| 2.0 * a - b).collect()
}

pub fn tema(src: &[f64], n: usize) -> Vec<f64> {
    let e1 = ema(src, n);
    let e2 = ema(&e1, n);
    let e3 = ema(&e2, n);
    (0..src.len()).map(|i| 3.0 * e1[i] - 3.0 * e2[i] + e3[i]).collect()
}

/// 母標準偏差
pub fn stdev(src: &[f64], n: usize) -> Vec<f64> {
    let n = n.max(1);
    let mean = sma(src, n);
    let mut out = vec![NAN; src.len()];
    for i in 0..src.len() {
        if mean[i].is_nan() {
            continue;
        }
        let mut s = 0.0;
        for k in 0..n {
            let d = src[i - k] - mean[i];
            s += d * d;
        }
        out[i] = (s / n as f64).sqrt();
    }
    out
}

pub fn highest(src: &[f64], n: usize) -> Vec<f64> {
    window(src, n, f64::max)
}

pub fn lowest(src: &[f64], n: usize) -> Vec<f64> {
    window(src, n, f64::min)
}

fn window(src: &[f64], n: usize, f: fn(f64, f64) -> f64) -> Vec<f64> {
    let n = n.max(1);
    let mut out = vec![NAN; src.len()];
    for i in (n - 1)..src.len() {
        let mut m = src[i];
        let mut ok = !m.is_nan();
        for k in 1..n {
            let x = src[i - k];
            if x.is_nan() {
                ok = false;
                break;
            }
            m = f(m, x);
        }
        if ok {
            out[i] = m;
        }
    }
    out
}

pub fn sum(src: &[f64], n: usize) -> Vec<f64> {
    sma(src, n).into_iter().map(|x| x * n.max(1) as f64).collect()
}

pub fn change(src: &[f64], n: usize) -> Vec<f64> {
    (0..src.len()).map(|i| if i >= n { src[i] - src[i - n] } else { NAN }).collect()
}

pub fn roc(src: &[f64], n: usize) -> Vec<f64> {
    (0..src.len()).map(|i| if i >= n { 100.0 * (src[i] - src[i - n]) / src[i - n] } else { NAN }).collect()
}

pub fn true_range(h: &[f64], l: &[f64], c: &[f64]) -> Vec<f64> {
    (0..h.len())
        .map(|i| {
            if i == 0 {
                h[i] - l[i]
            } else {
                (h[i] - l[i]).max((h[i] - c[i - 1]).abs()).max((l[i] - c[i - 1]).abs())
            }
        })
        .collect()
}

pub fn atr(h: &[f64], l: &[f64], c: &[f64], n: usize) -> Vec<f64> {
    rma(&true_range(h, l, c), n)
}

pub fn rsi(src: &[f64], n: usize) -> Vec<f64> {
    let ch = change(src, 1);
    let up: Vec<f64> = ch.iter().map(|x| if x.is_nan() { NAN } else { x.max(0.0) }).collect();
    let dn: Vec<f64> = ch.iter().map(|x| if x.is_nan() { NAN } else { (-x).max(0.0) }).collect();
    let (u, d) = (rma(&up, n), rma(&dn, n));
    u.iter()
        .zip(&d)
        .map(|(u, d)| if u.is_nan() || d.is_nan() { NAN } else if *d == 0.0 { 100.0 } else { 100.0 - 100.0 / (1.0 + u / d) })
        .collect()
}

/// (MACD, シグナル, ヒストグラム)
pub fn macd(src: &[f64], fast: usize, slow: usize, sig: usize) -> (Vec<f64>, Vec<f64>, Vec<f64>) {
    let (f, s) = (ema(src, fast), ema(src, slow));
    let m: Vec<f64> = f.iter().zip(&s).map(|(a, b)| a - b).collect();
    let signal = ema(&m, sig);
    let hist = m.iter().zip(&signal).map(|(a, b)| a - b).collect();
    (m, signal, hist)
}

/// ストキャスティクスの %K(平滑前)
pub fn stoch(src: &[f64], h: &[f64], l: &[f64], n: usize) -> Vec<f64> {
    let (hh, ll) = (highest(h, n), lowest(l, n));
    (0..src.len())
        .map(|i| {
            let r = hh[i] - ll[i];
            if r.is_nan() { NAN } else if r == 0.0 { 50.0 } else { 100.0 * (src[i] - ll[i]) / r }
        })
        .collect()
}

pub fn cci(src: &[f64], n: usize) -> Vec<f64> {
    let n = n.max(1);
    let mean = sma(src, n);
    let mut out = vec![NAN; src.len()];
    for i in 0..src.len() {
        if mean[i].is_nan() {
            continue;
        }
        let mut dev = 0.0;
        for k in 0..n {
            dev += (src[i - k] - mean[i]).abs();
        }
        dev /= n as f64;
        out[i] = if dev == 0.0 { 0.0 } else { (src[i] - mean[i]) / (0.015 * dev) };
    }
    out
}

pub fn mfi(tp: &[f64], vol: &[f64], n: usize) -> Vec<f64> {
    let len = tp.len();
    let mut pos = vec![0.0; len];
    let mut neg = vec![0.0; len];
    for i in 1..len {
        let flow = tp[i] * vol[i];
        if tp[i] > tp[i - 1] { pos[i] = flow } else if tp[i] < tp[i - 1] { neg[i] = flow }
    }
    if len > 0 {
        pos[0] = NAN;
        neg[0] = NAN;
    }
    let (p, q) = (sum(&pos, n), sum(&neg, n));
    p.iter()
        .zip(&q)
        .map(|(p, q)| if p.is_nan() || q.is_nan() { NAN } else if *q == 0.0 { if *p == 0.0 { 50.0 } else { 100.0 } } else { 100.0 - 100.0 / (1.0 + p / q) })
        .collect()
}

pub fn obv(c: &[f64], v: &[f64]) -> Vec<f64> {
    let mut out = vec![0.0; c.len()];
    for i in 1..c.len() {
        out[i] = out[i - 1] + if c[i] > c[i - 1] { v[i] } else if c[i] < c[i - 1] { -v[i] } else { 0.0 };
    }
    out
}

/// 線形回帰の終点の値
pub fn linreg(src: &[f64], n: usize) -> Vec<f64> {
    let n = n.max(2);
    let mut out = vec![NAN; src.len()];
    let nf = n as f64;
    let sx = (nf - 1.0) * nf / 2.0;
    let sxx = (nf - 1.0) * nf * (2.0 * nf - 1.0) / 6.0;
    for i in (n - 1)..src.len() {
        let (mut sy, mut sxy) = (0.0, 0.0);
        for k in 0..n {
            let y = src[i + 1 - n + k];
            sy += y;
            sxy += k as f64 * y;
        }
        let slope = (nf * sxy - sx * sy) / (nf * sxx - sx * sx);
        let intercept = (sy - slope * sx) / nf;
        out[i] = intercept + slope * (nf - 1.0);
    }
    out
}

/// パラボリックSAR
pub fn psar(h: &[f64], l: &[f64], start: f64, inc: f64, max: f64) -> Vec<f64> {
    let n = h.len();
    let mut out = vec![NAN; n];
    if n < 2 {
        return out;
    }
    let mut up = h[1] >= h[0];
    let mut sar = if up { l[0] } else { h[0] };
    let mut ep = if up { h[1] } else { l[1] };
    let mut af = start;
    out[1] = sar;
    for i in 2..n {
        sar += af * (ep - sar);
        if up {
            sar = sar.min(l[i - 1]).min(l[i - 2]);
            if l[i] < sar {
                up = false;
                // 反転した足の高値がそれまでの高値を超えていることもある。線が足の中に入らないようにする
                sar = ep.max(h[i]);
                ep = l[i];
                af = start;
            } else if h[i] > ep {
                ep = h[i];
                af = (af + inc).min(max);
            }
        } else {
            sar = sar.max(h[i - 1]).max(h[i - 2]);
            if h[i] > sar {
                up = true;
                sar = ep.min(l[i]);
                ep = h[i];
                af = start;
            } else if l[i] < ep {
                ep = l[i];
                af = (af + inc).min(max);
            }
        }
        out[i] = sar;
    }
    out
}

/// スーパートレンド。(線の値, 上昇中なら true)
pub fn supertrend(h: &[f64], l: &[f64], c: &[f64], n: usize, factor: f64) -> (Vec<f64>, Vec<bool>) {
    let len = h.len();
    let a = atr(h, l, c, n);
    let mut line = vec![NAN; len];
    let mut dir = vec![true; len];
    let (mut ub, mut lb) = (NAN, NAN);
    for i in 0..len {
        if a[i].is_nan() {
            continue;
        }
        let mid = (h[i] + l[i]) / 2.0;
        let (bu, bl) = (mid + factor * a[i], mid - factor * a[i]);
        let pc = if i > 0 { c[i - 1] } else { c[i] };
        ub = if ub.is_nan() || bu < ub || pc > ub { bu } else { ub };
        lb = if lb.is_nan() || bl > lb || pc < lb { bl } else { lb };
        let prev_up = if i > 0 && !line[i - 1].is_nan() { dir[i - 1] } else { c[i] >= mid };
        let up = if prev_up { c[i] >= lb } else { c[i] > ub };
        dir[i] = up;
        line[i] = if up { lb } else { ub };
    }
    (line, dir)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_is_left_over_on_flat_stretches() {
        // 大きな出来高のあとに、出来高 0・値動きなしが続く
        let n = 60;
        let c: Vec<f64> = (0..n).map(|i| if i < 30 { 100.1 + (i as f64 * 0.7).sin() * 3.3 } else { 101.7 }).collect();
        let v: Vec<f64> = (0..n).map(|i| if i < 30 { 1234.567 * (1.0 + (i as f64 * 1.3).cos().abs()) } else { 0.0 }).collect();
        assert_eq!(sma(&v, 10)[45], 0.0);
        assert!(vwma(&c, &v, 10)[45].is_nan());
        assert_eq!((mfi(&c, &v, 10)[45], cci(&c, 10)[45]), (50.0, 0.0));
        // 途中の平均は、毎回足し直したものと同じ
        for i in 9..n {
            let want = c[i - 9..=i].iter().sum::<f64>() / 10.0;
            assert!((sma(&c, 10)[i] - want).abs() < 1e-12);
        }
    }

    #[test]
    fn psar_never_sits_inside_the_reversal_bar() {
        // 上昇のあと、高値を更新してから大きく下げた足で反転する
        let h = [10.0, 11.0, 12.0, 13.0, 15.0];
        let l = [9.0, 10.0, 11.0, 12.0, 5.0];
        assert_eq!(psar(&h, &l, 0.02, 0.02, 0.2)[4], 15.0);
    }

    #[test]
    fn basics() {
        let s = [1.0, 2.0, 3.0, 4.0, 5.0];
        assert_eq!(sma(&s, 3)[2..], [2.0, 3.0, 4.0]);
        assert!(sma(&s, 3)[1].is_nan());
        let e = ema(&s, 3);
        assert_eq!(e[2], 2.0);
        assert_eq!(e[3], 3.0);
        assert_eq!(wma(&s, 3)[2], (1.0 + 4.0 + 9.0) / 6.0);
        assert_eq!(highest(&s, 2)[4], 5.0);
        assert_eq!(lowest(&s, 2)[4], 4.0);
        // 上がり続ける系列の RSI は 100
        assert_eq!(rsi(&s, 2)[4], 100.0);
        assert!((stdev(&s, 5)[4] - 2f64.sqrt()).abs() < 1e-12);
        assert!((linreg(&s, 3)[4] - 5.0).abs() < 1e-12);
    }
}
