//! MetaTrader 5 との橋渡し。
//! MT5 側で動かす SumiBridge(EA)が、こちらの「欲しいもの一覧」(/mt5/want)を毎秒見に来て、
//! 足のデータ・銘柄の一覧・現在値を送ってくる。アプリは /mt5/bars などで受け取る。
//! 受け取った足はファイルにも残すので、MT5 を閉じていても前に見た分は表示できる。

use crate::clock::{self, Rule};
use std::collections::{HashMap, VecDeque};
use std::io::Read;
use std::path::PathBuf;
use std::time::Instant;

type Bar = (i64, [f64; 5]);

#[derive(Default)]
struct Series {
    /// 時刻(UTCのミリ秒)の古い順
    bars: Vec<Bar>,
    /// さかのぼって届いた古い足。新しい順にためておき、読むときに bars の前へまとめてつなぐ
    /// (かたまりが届くたびに前へ差し込むと、何百万本もある1分足で遅くなるため)
    older: Vec<Bar>,
    /// MT5 が持っている一番古い足まで受け取り済み
    complete: bool,
    dirty: bool,
    saved: Option<Instant>,
    /// MT5 から最後に届いた時
    updated: Option<Instant>,
    /// 裏での取り寄せを最後に頼んだ時(順番に回すため)
    tried: Option<Instant>,
    /// 最後に読み書きした時(しばらく使っていないものをメモリから外すため)
    used: Option<Instant>,
    /// 時刻をどの夏時間の決まりで UTC に直してあるか。None は、MT5 側が「今の時差」を引いただけのもの
    clock: Option<Rule>,
    /// clock が None のとき、その「今」がいつか(UTCのミリ秒)
    asked: i64,
}

fn now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

pub struct Store {
    dir: PathBuf,
    series: HashMap<(String, String), Series>,
    wants: HashMap<(String, String), Instant>,
    /// 画面には出ていないが、取り寄せておきたいもの(リストの銘柄)
    warm: HashMap<(String, String), Instant>,
    want_quotes: HashMap<String, Instant>,
    quotes: HashMap<String, (f64, f64)>,
    symbols: Vec<[String; 3]>,
    ea_seen: Option<Instant>,
    swept: Option<Instant>,
    bulk: Bulk,
    /// 細かい足(1・3・5分)も最古まで取るか。取らないときは直近 FINE_DAYS 日分だけ
    fine_full: bool,
    /// 一括取り寄せで同時に頼む数
    at_once: usize,
    /// 業者の夏時間の決まり(まだ分からなければ None)
    clock: Option<Rule>,
    /// MT5 側が引いている時差(ミリ秒)。送ってこない版なら None
    off: Option<i64>,
    /// 業者の冬の時差(ミリ秒)
    base: Option<i64>,
    /// 決まりを最後に見分けようとした時
    looked: Option<Instant>,
}

const FINE: [&str; 3] = ["M1", "M3", "M5"];
/// 細かい足を過去まで取らない設定のとき、取っておく日数
const FINE_DAYS: i64 = 31;

/// 全銘柄・全時間足の一括取り寄せ。1つずつ順番に、最古の足まで取りきる
#[derive(Default)]
struct Bulk {
    queue: VecDeque<(String, String)>,
    total: usize,
    done: usize,
    failed: Vec<String>,
    /// いま取り寄せ中のもの(本数と、最後に本数が増えた時)
    active: Vec<((String, String), usize, Instant)>,
    /// 一度後回しにしたもの(2度目に止まったら、取れなかったものに数える)
    retried: std::collections::HashSet<(String, String)>,
}

/// 一括取り寄せで同時に進める数
const BULK_AT_ONCE: usize = 8; // MT5 は待たずに取り寄せを頼めるので、何銘柄か同時に
/// 一括取り寄せで、この秒数のあいだ足が1本も増えなければ後回しにする。
/// 業者のサーバーが遠いと、1分足の履歴(1銘柄数百MB)の取り寄せに十数分かかることがある
const BULK_STALL_SECS: u64 = 3600; // 同時に取るぶん1つずつは遅くなるので長めに

const TFS: [&str; 11] = ["M1", "M3", "M5", "M15", "M30", "H1", "H2", "H4", "D1", "W1", "MN1"];
const BODY_MAX: u64 = 8 * 1024 * 1024;
/// アプリが最後に求めてから、この秒数だけ MT5 に送り続けてもらう
const WANT_SECS: u64 = 30;
/// 裏で取り寄せる銘柄は、アプリが最後に頼んでからこの秒数だけ続ける
const WARM_SECS: u64 = 90;
/// MT5 側からこの秒数のうちに便りがあれば「動いている」。業者から履歴を取り寄せているあいだは
/// MT5 側が数秒〜十数秒ほど黙ることがあるので、長めにとる
const ALIVE_SECS: u64 = 30;

fn file_name(sym: &str, tf: &str) -> String {
    let safe: String = sym.bytes().map(|b| if b.is_ascii_alphanumeric() || b == b'.' || b == b'-' { (b as char).to_string() } else { format!("~{b:02x}") }).collect();
    format!("{safe}@{tf}.bin")
}

fn decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'%' => {
                let hex = b.get(i + 1..i + 3).and_then(|h| std::str::from_utf8(h).ok()).and_then(|h| u8::from_str_radix(h, 16).ok());
                match hex {
                    Some(v) => {
                        out.push(v);
                        i += 3;
                    }
                    None => {
                        out.push(b'%');
                        i += 1;
                    }
                }
            }
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            c => {
                out.push(c);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).to_string()
}

fn query(url: &str) -> HashMap<String, String> {
    url.split_once('?').map(|x| x.1).unwrap_or("").split('&').filter_map(|kv| kv.split_once('=')).map(|(k, v)| (k.to_string(), decode(v))).collect()
}

fn json_str(s: &str) -> String {
    let mut o = String::with_capacity(s.len() + 2);
    o.push('"');
    for c in s.chars() {
        match c {
            '"' => o.push_str("\\\""),
            '\\' => o.push_str("\\\\"),
            c if (c as u32) < 0x20 => o.push(' '),
            c => o.push(c),
        }
    }
    o.push('"');
    o
}

fn num(v: f64) -> String {
    if v.is_finite() { format!("{v}") } else { "null".into() }
}

impl Series {
    /// ためておいた古い足を bars の前につなぐ
    fn flatten(&mut self) {
        if !self.older.is_empty() {
            let mut all = std::mem::take(&mut self.older);
            all.reverse();
            all.append(&mut self.bars);
            self.bars = all;
        }
    }

    /// 持っている足の時刻を、その決まりの UTC に直す
    fn set_clock(&mut self, rule: Rule) {
        if self.clock == Some(rule) {
            return;
        }
        self.flatten();
        let (was, asked) = (self.clock, self.asked);
        for b in self.bars.iter_mut() {
            b.0 = match was {
                Some(old) => rule.from_wall(old.wall(b.0)),
                None => rule.from_ea(b.0, rule.extra(asked)),
            };
        }
        self.bars.sort_by_key(|b| b.0);
        self.bars.dedup_by_key(|b| b.0);
        self.clock = Some(rule);
        self.dirty |= !self.bars.is_empty();
    }

    fn oldest(&self) -> Option<i64> {
        self.older.last().or(self.bars.first()).map(|b| b.0)
    }
}

/// 1時間より長い足か
fn slow(tf: &str) -> bool {
    matches!(tf, "H2" | "H4" | "D1" | "W1" | "MN1")
}
/// MT5 に「この時刻から後ろ」と頼むときの時刻(秒)。業者の時差が1時間動くと、いま動いている足が
/// 範囲から外れて止まる(月足なら月末まで)ので、長い足は少し手前から頼む
fn ask_from(tf: &str, last_ms: Option<i64>) -> i64 {
    last_ms.map_or(0, |t| t / 1000 - if slow(tf) { 3700 } else { 0 })
}

impl Store {
    pub fn new(dir: PathBuf) -> Self {
        let bulk = Self::load_bulk(&dir);
        let set = std::fs::read_to_string(dir.join("settings.txt")).unwrap_or_default();
        let fine_full = set.lines().any(|l| l.trim() == "fine_full=1");
        let clock = set.lines().find_map(|l| l.trim().strip_prefix("clock=")).and_then(Rule::parse);
        let base = set.lines().find_map(|l| l.trim().strip_prefix("base=")).and_then(|x| x.parse::<i64>().ok()).map(|s| s * 1000);
        let mut st = Store { clock, off: None, base, looked: None, dir, series: HashMap::new(), wants: HashMap::new(), warm: HashMap::new(), want_quotes: HashMap::new(), quotes: HashMap::new(), symbols: Vec::new(), ea_seen: None, bulk, fine_full, at_once: BULK_AT_ONCE, swept: None };
        if let Ok(txt) = std::fs::read_to_string(st.dir.join("symbols.txt")) {
            st.apply_symbols(&txt);
        }
        if st.clock.is_none() {
            st.look_on_disk();
        }
        st
    }

    fn set_fine_full(&mut self, on: bool) {
        self.fine_full = on;
        self.save_settings();
    }

    fn save_settings(&self) {
        let _ = std::fs::create_dir_all(&self.dir);
        let clock = self.clock.map(|r| format!("clock={}\n", r.name())).unwrap_or_default();
        let base = self.base.map(|b| format!("base={}\n", b / 1000)).unwrap_or_default();
        let _ = std::fs::write(self.dir.join("settings.txt"), format!("fine_full={}\n{clock}{base}", self.fine_full as u8));
    }

    /// 前に保存した足から、業者の夏時間の決まりを知る
    fn look_on_disk(&mut self) {
        let names: Vec<String> = std::fs::read_dir(&self.dir).map(|d| d.flatten().filter_map(|e| e.file_name().into_string().ok()).collect()).unwrap_or_default();
        // 1度見分けたあとなら、どのファイルの先頭にも番号が入っている
        for n in names.iter().filter(|n| n.ends_with(".bin")) {
            let mut one = [0u8; 1];
            if std::fs::File::open(self.dir.join(n)).and_then(|mut f| f.read_exact(&mut one)).is_ok() {
                if let Some(r) = Rule::from_code(one[0] >> 1) {
                    self.clock = Some(r);
                    return self.save_settings();
                }
            }
        }
        for n in &names {
            let Some((sym, tf)) = n.strip_suffix(".bin").and_then(|x| x.rsplit_once('@')) else { continue };
            if tf == "H1" && clock::is_fx(sym) && !sym.contains('~') {
                let (sym, tf) = (sym.to_string(), tf.to_string());
                self.look(&sym, &tf);
                self.release(&(sym, tf));
            }
            if self.clock.is_some() {
                return;
            }
        }
    }

    /// 為替の1時間以下の足から、業者の夏時間の決まりを見分ける。分かったら、持っている足をすべて直す
    /// (ファイルにあるものは、次に読むときに直す)
    fn look(&mut self, sym: &str, tf: &str) {
        let s = self.series(sym, tf);
        s.flatten();
        let times: Vec<i64> = s.bars.iter().map(|b| b.0).collect();
        let Some(rule) = clock::detect(&times) else { return };
        println!("MT5 の業者の夏時間: {}", match rule {
            Rule::Fixed => "なし(1年じゅう同じ時差)",
            Rule::Us => "米国と同じ日に切り替わる",
            Rule::Eu => "欧州と同じ日に切り替わる",
        });
        self.clock = Some(rule);
        self.learn_base(now_ms());
        self.save_settings();
        for s in self.series.values_mut() {
            s.set_clock(rule);
        }
    }

    /// MT5 側が引いている時差から、業者の冬の時差を知る。切り替わりの前後は、
    /// 業者の時計がもう変わったのか分からないので、前に知ったものを使う
    fn learn_base(&mut self, now: i64) {
        let (Some(r), Some(off)) = (self.clock, self.off) else { return };
        let fits = self.base.is_some_and(|b| [0, clock::HOUR].contains(&(off - b)));
        let base = off - r.extra(now);
        if (!fits || !r.near_switch(now)) && self.base != Some(base) {
            self.base = Some(base);
            self.save_settings();
        }
    }

    /// MT5 側が、冬の時差より余計に引いている分
    fn shift(&self, r: Rule, now: i64) -> i64 {
        match (self.off, self.base) {
            (Some(off), Some(base)) if r != Rule::Fixed => off - base,
            _ => r.extra(now),
        }
    }

    /// MT5 側の数え方(今の時差を引いただけ)での時刻
    fn ea_time(&self, t: i64) -> i64 {
        self.clock.map_or(t, |r| r.to_ea(t, self.shift(r, now_ms())))
    }

    /// 細かい足を直近だけにするときの、取る範囲の始まり(UTCのミリ秒)
    fn floor(&self, tf: &str) -> Option<i64> {
        (!self.fine_full && FINE.contains(&tf)).then(|| now_ms() - FINE_DAYS * 86_400_000)
    }

    /// MT5 に伝える「最古まで済み」。細かい足は、決めた範囲まで届いていれば済みとする
    fn done_flag(&mut self, sym: &str, tf: &str) -> u8 {
        let floor = self.floor(tf);
        let s = self.series(sym, tf);
        (s.complete || floor.is_some_and(|f| s.oldest().is_some_and(|o| o <= f))) as u8
    }

    /// 一括取り寄せの残りは bulk.txt に残し、sumi-serve を起動し直しても続ける
    fn load_bulk(dir: &std::path::Path) -> Bulk {
        let mut b = Bulk::default();
        let Ok(txt) = std::fs::read_to_string(dir.join("bulk.txt")) else { return b };
        let mut lines = txt.lines();
        let head: Vec<usize> = lines.next().unwrap_or("").split('\t').filter_map(|x| x.parse().ok()).collect();
        for l in lines {
            match l.split_once('\t') {
                Some(("!", name)) => b.failed.push(name.to_string()),
                Some((sym, tf)) if TFS.contains(&tf) => b.queue.push_back((sym.to_string(), tf.to_string())),
                _ => {}
            }
        }
        if head.len() == 2 {
            (b.total, b.done) = (head[0], head[1]);
        }
        b
    }

    fn save_bulk(&self) {
        let b = &self.bulk;
        let mut out = format!("{}\t{}\n", b.total, b.done);
        for (k, _, _) in &b.active {
            out.push_str(&format!("{}\t{}\n", k.0, k.1));
        }
        for k in &b.queue {
            out.push_str(&format!("{}\t{}\n", k.0, k.1));
        }
        for f in &b.failed {
            out.push_str(&format!("!\t{f}\n"));
        }
        let _ = std::fs::create_dir_all(&self.dir);
        let _ = std::fs::write(self.dir.join("bulk.txt"), out);
    }

    /// 保存済みのファイルが「最古まで受け取り済み」か(中身は読まない)
    fn complete_on_disk(&self, sym: &str, tf: &str) -> bool {
        if let Some(s) = self.series.get(&(sym.to_string(), tf.to_string())) {
            return s.complete;
        }
        let mut one = [0u8; 1];
        std::fs::File::open(self.dir.join(file_name(sym, tf))).and_then(|mut f| f.read_exact(&mut one)).is_ok() && one[0] & 1 == 1
    }

    /// 一括取り寄せを始める。時間足の長い順(全銘柄の日足が先にそろう)に並べる
    fn start_bulk(&mut self, syms: &[String], tfs: &[String]) {
        let mut b = Bulk::default();
        let fine_full = self.fine_full;
        for tf in TFS.iter().rev().filter(|t| tfs.iter().any(|x| x == *t)).filter(|t| fine_full || !FINE.contains(t)) {
            for s in syms {
                b.queue.push_back((s.clone(), tf.to_string()));
            }
        }
        b.total = b.queue.len();
        self.bulk = b;
        self.save_bulk();
    }

    /// 進めている一括取り寄せに足す。済み・予定済みのものは飛ばし、
    /// 時間足の長い順が崩れないよう、同じ長さの時間足の後ろに差し込む
    fn add_bulk(&mut self, syms: &[String], tfs: &[String]) {
        if self.bulk.queue.is_empty() && self.bulk.active.is_empty() {
            return self.start_bulk(syms, tfs);
        }
        let rank = |tf: &str| TFS.iter().position(|t| *t == tf).unwrap_or(0);
        let mut have: std::collections::HashSet<(String, String)> = self.bulk.queue.iter().cloned().collect();
        have.extend(self.bulk.active.iter().map(|a| a.0.clone()));
        let fine_full = self.fine_full;
        for tf in TFS.iter().rev().filter(|t| tfs.iter().any(|x| x == *t)).filter(|t| fine_full || !FINE.contains(t)) {
            let r = rank(tf);
            for s in syms {
                let k = (s.clone(), tf.to_string());
                if !have.insert(k.clone()) {
                    continue;
                }
                let at = self.bulk.queue.iter().position(|q| rank(&q.1) < r).unwrap_or(self.bulk.queue.len());
                self.bulk.queue.insert(at, k);
                self.bulk.total += 1;
            }
        }
        self.save_bulk();
    }

    /// 取れなかったものを、もう一度最後に並べる
    fn retry_failed(&mut self) {
        let failed = std::mem::take(&mut self.bulk.failed);
        for f in failed {
            if let Some((sym, tf)) = f.rsplit_once(' ') {
                let k = (sym.to_string(), tf.to_string());
                self.bulk.retried.remove(&k);
                self.bulk.queue.push_back(k);
                self.bulk.done = self.bulk.done.saturating_sub(1);
            }
        }
        self.save_bulk();
    }

    fn stop_bulk(&mut self) {
        let keys: Vec<(String, String)> = self.bulk.active.iter().map(|a| a.0.clone()).collect();
        self.bulk = Bulk::default();
        for k in keys {
            self.release(&k);
        }
        let _ = std::fs::remove_file(self.dir.join("bulk.txt"));
    }

    /// 書き残して、表示にも裏の取り寄せにも使っていなければメモリから外す
    fn release(&mut self, k: &(String, String)) {
        let dir = self.dir.clone();
        if let Some(s) = self.series.get_mut(k) {
            if s.dirty {
                Self::save(&dir, &k.0, &k.1, s);
            }
        }
        if !self.wants.contains_key(k) && !self.warm.contains_key(k) {
            self.series.remove(k);
        }
    }

    /// 一括取り寄せを1歩進め、MT5 に頼む行を out に足す
    fn bulk_step(&mut self, out: &mut String) {
        if self.bulk.queue.is_empty() && self.bulk.active.is_empty() {
            return;
        }
        let alive = self.ea_alive();
        let mut changed = false;
        let active = std::mem::take(&mut self.bulk.active);
        for (k, n0, moved) in active {
            let s = self.series(&k.0, &k.1);
            let (n, complete) = (s.bars.len() + s.older.len(), s.complete);
            if complete || (alive && n == n0 && moved.elapsed().as_secs() >= BULK_STALL_SECS) {
                if !complete && self.bulk.retried.insert(k.clone()) {
                    // 1度目は最後に回して、ほかを先に進める
                    self.release(&k);
                    self.bulk.queue.push_back(k);
                    changed = true;
                    continue;
                }
                if !complete {
                    self.bulk.failed.push(format!("{} {}", k.0, k.1));
                }
                self.bulk.done += 1;
                self.release(&k);
                changed = true;
            } else if n != n0 || !alive {
                // MT5 が止まっているあいだは、待った時間に数えない
                self.bulk.active.push((k, n, Instant::now()));
            } else {
                self.bulk.active.push((k, n0, moved));
            }
        }
        while self.bulk.active.len() < self.at_once {
            let Some(k) = self.bulk.queue.pop_front() else { break };
            changed = true;
            if self.complete_on_disk(&k.0, &k.1) {
                self.bulk.done += 1;
                continue;
            }
            self.bulk.active.push((k, usize::MAX, Instant::now()));
        }
        if changed {
            self.save_bulk();
        }
        for i in 0..self.bulk.active.len() {
            let k = self.bulk.active[i].0.clone();
            if self.wants.contains_key(&k) {
                continue; // 画面に出ているので、もう頼んである
            }
            let complete = self.series(&k.0, &k.1).complete;
            let (first, last) = self.span(&k.0, &k.1);
            out.push_str(&format!("B\t{}\t{}\t{last}\t{first}\t{}\t10\n", k.0, k.1, complete as u8));
        }
    }

    fn bulk_json(&self) -> String {
        let b = &self.bulk;
        let active: Vec<String> = b.active.iter().map(|(k, _, _)| {
            let n = self.series.get(k).map(|s| s.bars.len() + s.older.len()).unwrap_or(0);
            format!("[{},{},{n}]", json_str(&k.0), json_str(&k.1))
        }).collect();
        let failed: Vec<String> = b.failed.iter().take(50).map(|f| json_str(f)).collect();
        let disk: u64 = std::fs::read_dir(&self.dir).map(|d| d.flatten().filter_map(|e| e.metadata().ok()).map(|m| m.len()).sum()).unwrap_or(0);
        format!(
            "{{\"fine_full\":{},\"ea\":{},\"total\":{},\"done\":{},\"left\":{},\"nfailed\":{},\"failed\":[{}],\"active\":[{}],\"disk\":{disk}}}",
            self.fine_full,
            // 業者から履歴を取り寄せているあいだ MT5 側は長く黙るので、ここでは3分まで待つ
            self.ea_seen.is_some_and(|t| t.elapsed().as_secs() < 180), b.total, b.done, b.queue.len() + b.active.len(), b.failed.len(), failed.join(","), active.join(",")
        )
    }

    fn ea_alive(&self) -> bool {
        self.ea_seen.is_some_and(|t| t.elapsed().as_secs() < ALIVE_SECS)
    }

    /// MT5 に伝える、持っている最古と最新の足の時刻(MT5 側の数え方の秒。まだ無ければ 0)
    fn span(&mut self, sym: &str, tf: &str) -> (i64, i64) {
        let s = self.series(sym, tf);
        let (first, last) = (s.oldest(), s.bars.last().map(|b| b.0));
        (first.map_or(0, |t| self.ea_time(t) / 1000), ask_from(tf, last.map(|t| self.ea_time(t))))
    }

    /// なければファイルから読む
    fn series(&mut self, sym: &str, tf: &str) -> &mut Series {
        let key = (sym.to_string(), tf.to_string());
        let dir = self.dir.clone();
        let clock = self.clock;
        let s = self.series.entry(key).or_insert_with(|| {
            let path = dir.join(file_name(sym, tf));
            let saved = path.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_millis() as i64);
            let mut s = Series { asked: saved.unwrap_or_else(now_ms), ..Default::default() };
            if let Ok(raw) = std::fs::read(&path) {
                if raw.len() >= 1 && (raw.len() - 1) % 48 == 0 {
                    s.complete = raw[0] & 1 == 1;
                    s.clock = Rule::from_code(raw[0] >> 1);
                    s.bars = raw[1..]
                        .chunks_exact(48)
                        .map(|c| {
                            let f = |k: usize| f64::from_le_bytes(c[k * 8..k * 8 + 8].try_into().unwrap());
                            (i64::from_le_bytes(c[0..8].try_into().unwrap()), [f(1), f(2), f(3), f(4), f(5)])
                        })
                        .collect();
                }
            }
            // 直す前の版が保存したものは、ここで直す
            if let Some(r) = clock {
                s.set_clock(r);
            }
            s
        });
        s.used = Some(Instant::now());
        s
    }

    /// 前に見た銘柄の足をいつまでもメモリに持たないよう、age のあいだ使っていないものを外す(ファイルには残る)
    fn sweep(&mut self, age: std::time::Duration) {
        let old: Vec<(String, String)> = self.series.iter().filter(|(k, s)| !self.bulk.active.iter().any(|a| a.0 == **k) && s.used.is_none_or(|t| t.elapsed() >= age)).map(|(k, _)| k.clone()).collect();
        for k in old {
            self.release(&k);
        }
    }

    fn save(dir: &PathBuf, sym: &str, tf: &str, s: &mut Series) {
        s.flatten();
        let mut raw = Vec::with_capacity(1 + s.bars.len() * 48);
        raw.push(s.complete as u8 | s.clock.map_or(0, Rule::code) << 1);
        for (t, v) in &s.bars {
            raw.extend_from_slice(&t.to_le_bytes());
            for x in v {
                raw.extend_from_slice(&x.to_le_bytes());
            }
        }
        let _ = std::fs::create_dir_all(dir);
        let path = dir.join(file_name(sym, tf));
        let tmp = path.with_extension("tmp");
        if std::fs::write(&tmp, &raw).and_then(|_| std::fs::rename(&tmp, &path)).is_ok() {
            s.dirty = false;
            s.saved = Some(Instant::now());
        }
    }

    /// 業者の夏時間が切り替わると、MT5 側の時差の計算が1時間動き、もう持っている足が1時間ずれた時刻で
    /// 届き直す。それを見分けて、二重に持たないようにする
    fn undo_clock_change(tf: &str, have: &[Bar], add: &mut Vec<Bar>) {
        const HOUR: i64 = 3_600_000;
        let Some(last) = have.last() else { return };
        // 同じ足がその後も動いたもの: 始値は同じで、高値・安値は広がるだけ
        let grown = |old: &Bar, new: &Bar| old.1[0] == new.1[0] && new.1[1] >= old.1[1] && new.1[2] <= old.1[2] && new.1[4] >= old.1[4];
        if slow(tf) {
            for b in add.iter_mut() {
                if have.iter().rev().take(3).any(|h| h.0 == b.0) {
                    continue;
                }
                if let Some(h) = have.iter().rev().take(3).find(|h| (h.0 - b.0).abs() == HOUR && grown(h, b)) {
                    b.0 = h.0;
                }
            }
            return;
        }
        // 1時間以下の足: 最後の1時間ぶんが、そっくり1時間あとの時刻で届いたとき
        let tail: Vec<&Bar> = have.iter().rev().take_while(|h| h.0 >= last.0 - HOUR).collect();
        let again = |h: &Bar, exact: bool| add.iter().any(|b| b.0 == h.0 + HOUR && if exact { b.1 == h.1 } else { grown(h, b) });
        if last.1[4] > 0.0 && tail.iter().enumerate().all(|(k, h)| again(h, k > 0 || tail.len() == 1)) {
            let times: Vec<i64> = tail.iter().map(|h| h.0 + HOUR).collect();
            add.retain(|b| !times.contains(&b.0));
        }
    }

    /// add の時刻は、MT5 側が「今の時差」を引いただけのもの
    fn push(&mut self, sym: &str, tf: &str, mut add: Vec<Bar>, done: bool) {
        if let Some(r) = self.clock {
            let shift = self.shift(r, now_ms());
            for b in add.iter_mut() {
                b.0 = r.from_ea(b.0, shift);
            }
        }
        add.sort_by_key(|b| b.0);
        add.dedup_by_key(|b| b.0);
        let dir = self.dir.clone();
        let s = self.series(sym, tf);
        if add.last().zip(s.bars.last()).is_some_and(|(a, h)| a.0 >= h.0 - 3_600_000) {
            Self::undo_clock_change(tf, &s.bars, &mut add);
            add.sort_by_key(|b| b.0);
            add.dedup_by_key(|b| b.0);
        }
        if let (Some(a0), Some(a1)) = (add.first().map(|b| b.0), add.last().map(|b| b.0)) {
            if s.oldest().is_some_and(|o| a1 < o) {
                // さかのぼって届いた分。新しい順にためるだけ
                s.older.extend(add.into_iter().rev());
            } else if s.bars.is_empty() || a0 > s.bars[s.bars.len() - 1].0 {
                s.flatten();
                s.bars.append(&mut add);
            } else {
                s.flatten();
                for b in add {
                    match s.bars.binary_search_by_key(&b.0, |x| x.0) {
                        Ok(i) => s.bars[i] = b,
                        Err(i) => s.bars.insert(i, b),
                    }
                }
            }
            s.dirty = true;
        }
        s.updated = Some(Instant::now());
        if done && !s.complete {
            s.complete = true;
            s.dirty = true;
        }
        // 書き込みは間をあける(現在の足は毎秒届くため)。本数が多いほど長くあける
        let gap = 20 + (s.bars.len() + s.older.len()) as u64 / 50_000;
        if s.dirty && (done || s.saved.is_none_or(|t| t.elapsed().as_secs() >= gap)) {
            Self::save(&dir, sym, tf, s);
        }
        // 業者の夏時間がまだ分からなければ、為替の足が届いたときに見分ける
        if self.clock.is_none() && !slow(tf) && clock::is_fx(sym) && self.looked.is_none_or(|t| t.elapsed().as_secs() >= 20) {
            self.looked = Some(Instant::now());
            self.look(sym, tf);
        }
    }

    /// MT5 側に伝える「欲しいもの」。1行に1つ、タブ区切り
    fn want_text(&mut self) -> String {
        if self.swept.is_none_or(|t| t.elapsed().as_secs() >= 60) {
            self.swept = Some(Instant::now());
            self.sweep(std::time::Duration::from_secs(600));
        }
        self.wants.retain(|_, t| t.elapsed().as_secs() < WANT_SECS);
        self.want_quotes.retain(|_, t| t.elapsed().as_secs() < WANT_SECS);
        let keys: Vec<(String, String)> = self.wants.keys().cloned().collect();
        let mut out = String::new();
        for (sym, tf) in keys {
            let done = self.done_flag(&sym, &tf);
            let (first, last) = self.span(&sym, &tf);
            out.push_str(&format!("B\t{sym}\t{tf}\t{last}\t{first}\t{done}\n"));
        }
        // 裏での取り寄せ: 過去がまだ揃っていないか、30秒以上更新していないものを、毎回2つずつ順番に。
        // 1回に送る古い足のかたまりも少なめ(末尾の 2)にして、MT5 の負担を抑える
        self.warm.retain(|_, t| t.elapsed().as_secs() < WARM_SECS);
        let mut cand: Vec<((String, String), Option<Instant>)> = Vec::new();
        let keys: Vec<(String, String)> = self.warm.keys().filter(|k| !self.wants.contains_key(*k)).cloned().collect();
        for k in keys {
            let done = self.done_flag(&k.0, &k.1) == 1;
            let s = self.series(&k.0, &k.1);
            if !done || s.updated.is_none_or(|t| t.elapsed().as_secs() >= 30) {
                cand.push((k, s.tried));
            }
        }
        cand.sort_by_key(|c| c.1);
        for (k, _) in cand.into_iter().take(2) {
            let done = self.done_flag(&k.0, &k.1);
            self.series(&k.0, &k.1).tried = Some(Instant::now());
            let (first, last) = self.span(&k.0, &k.1);
            out.push_str(&format!("B\t{}\t{}\t{last}\t{first}\t{done}\t2\n", k.0, k.1));
        }
        self.bulk_step(&mut out);
        for s in self.want_quotes.keys() {
            out.push_str(&format!("Q\t{s}\n"));
        }
        out
    }

    fn apply_symbols(&mut self, body: &str) {
        let before = self.symbols.len();
        self.symbols = body
            .lines()
            .filter_map(|l| {
                let mut p = l.split('\t');
                let name = p.next()?.trim();
                (!name.is_empty()).then(|| [name.to_string(), p.next().unwrap_or("").trim().to_string(), p.next().unwrap_or("").trim().to_string()])
            })
            .take(50_000)
            .collect();
        // 起動し直した直後(MT5 が一覧を送り直すまで)も使えるよう、ファイルにも残す
        if !self.symbols.is_empty() && (self.symbols.len() != before || !self.dir.join("symbols.txt").exists()) {
            let _ = std::fs::create_dir_all(&self.dir);
            let _ = std::fs::write(self.dir.join("symbols.txt"), body);
        }
    }

    fn apply_quotes(&mut self, body: &str) {
        for l in body.lines() {
            let mut p = l.split('\t');
            if let (Some(s), Some(last), Some(prev)) = (p.next(), p.next().and_then(|x| x.trim().parse::<f64>().ok()), p.next().and_then(|x| x.trim().parse::<f64>().ok())) {
                self.quotes.insert(s.to_string(), (last, prev));
            }
        }
    }

    /// 足の行("時刻(UTC秒),始,高,安,終,出来高")を取り込む。取り込んだ本数を返す
    fn apply_push(&mut self, sym: &str, tf: &str, body: &str, done: bool) -> usize {
        let bars: Vec<Bar> = body
            .lines()
            .filter_map(|l| {
                let mut p = l.split(',').map(|x| x.trim());
                let t = p.next()?.parse::<i64>().ok()?;
                let mut v = [0.0f64; 5];
                for x in v.iter_mut() {
                    *x = p.next()?.parse::<f64>().ok()?;
                }
                (v[..4].iter().all(|x| x.is_finite())).then_some((t * 1000, v))
            })
            .collect();
        let n = bars.len();
        self.push(sym, tf, bars, done);
        n
    }

    /// MT5 側が書いたファイル1つ分を取り込む。1行目が種類、2行目からが中身
    fn apply_message(&mut self, msg: &str) {
        let (head, body) = msg.split_once('\n').unwrap_or((msg, ""));
        let mut h = head.trim_end_matches('\r').split('\t');
        match h.next() {
            Some("symbols") => self.apply_symbols(body),
            Some("quotes") => self.apply_quotes(body),
            Some("push") => {
                if let (Some(sym), Some(tf)) = (h.next(), h.next()) {
                    if !sym.is_empty() && TFS.contains(&tf) {
                        let done = h.next() == Some("1");
                        // MT5 側が引いた時差(秒)。前の版は送ってこない
                        self.off = h.next().and_then(|x| x.trim().parse::<i64>().ok()).map(|s| s * 1000);
                        self.learn_base(now_ms());
                        self.apply_push(sym, tf, body, done);
                    }
                }
            }
            _ => {}
        }
    }
}

/// MT5 のデータフォルダ(MQL5 フォルダの親)を探す
pub fn find_terminal() -> Option<PathBuf> {
    if let Some(home) = std::env::var_os("HOME") {
        // Mac 版(Wine の中に入っている)
        let p = PathBuf::from(home).join("Library/Application Support/net.metaquotes.wine.metatrader5/drive_c/Program Files/MetaTrader 5");
        if p.join("MQL5").is_dir() {
            return Some(p);
        }
    }
    if let Some(app) = std::env::var_os("APPDATA") {
        // Windows 版。いちばん最近使われたものを選ぶ
        let root = PathBuf::from(app).join("MetaQuotes").join("Terminal");
        let mut found: Vec<(std::time::SystemTime, PathBuf)> = std::fs::read_dir(root).ok()?.flatten().map(|e| e.path()).filter(|p| p.join("MQL5").is_dir()).map(|p| (p.join("MQL5").metadata().and_then(|m| m.modified()).unwrap_or(std::time::UNIX_EPOCH), p)).collect();
        found.sort();
        return found.pop().map(|x| x.1);
    }
    None
}

const BRIDGE_SRC: &str = include_str!("../../mt5/SumiBridge.mq5");

/// SumiBridge を MT5 の Experts フォルダに置き、できればコンパイルまで済ませる
pub fn install(terminal: &std::path::Path) -> String {
    let experts = terminal.join("MQL5").join("Experts");
    let (src, ex5) = (experts.join("SumiBridge.mq5"), experts.join("SumiBridge.ex5"));
    let was = std::fs::read(&src).ok();
    if was.as_deref() == Some(BRIDGE_SRC.as_bytes()) && ex5.exists() {
        return "SumiBridge は MT5 に入っています".into();
    }
    if std::fs::create_dir_all(&experts).and_then(|_| std::fs::write(&src, BRIDGE_SRC)).is_err() {
        return format!("SumiBridge.mq5 を {} に書けませんでした", experts.display());
    }
    // 前の版は、新しい版ができるまで取っておく(コンパイルできなかったときに、MT5 から EA が消えないように)
    let keep = experts.join("SumiBridge.ex5.old");
    let kept = std::fs::rename(&ex5, &keep).is_ok();
    // Mac 版は、MT5 に付いている Wine で MetaEditor を動かしてコンパイルする
    let wine = PathBuf::from("/Applications/MetaTrader 5.app/Contents/SharedSupport/wine/bin/wine");
    let prefix = terminal.ancestors().nth(3).map(PathBuf::from);
    let mut cmd = match (wine.exists(), prefix, terminal.join("metaeditor64.exe").exists()) {
        (true, Some(prefix), true) => {
            let mut c = std::process::Command::new(wine);
            c.env("WINEPREFIX", prefix).env("WINEDEBUG", "-all").arg("metaeditor64.exe");
            c
        }
        (false, _, true) if cfg!(windows) => std::process::Command::new(terminal.join("metaeditor64.exe")),
        _ => {
            if kept {
                let _ = std::fs::rename(&keep, &ex5);
            }
            return "SumiBridge.mq5 を MT5 に置きました。MetaEditor で開いてコンパイル(F7)してください".into();
        }
    };
    // Wine はコンパイルのついでに裏の世話役(wineserver)を残し、MT5 もそれを使う。
    // sumi-serve と同じ組のままだと、sumi-serve を止めたときに MT5 まで落ちるので切り離す
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut cmd, 0);
    let _ = cmd.current_dir(terminal).arg("/compile:MQL5\\Experts\\SumiBridge.mq5").arg("/log:MQL5\\Experts\\SumiBridge.log").stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
    // MT5 の画面が固まっていると、MetaEditor は返事を待って終わらない。ふだんは数秒なので、1分であきらめる
    if let Ok(mut child) = cmd.spawn() {
        let start = Instant::now();
        while child.try_wait().is_ok_and(|s| s.is_none()) {
            if start.elapsed().as_secs() >= 60 {
                let _ = child.kill();
                let _ = child.wait();
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(200));
        }
    }
    if ex5.exists() {
        let _ = std::fs::remove_file(&keep);
        return "SumiBridge を MT5 に入れてコンパイルしました。MT5 を再起動すると新しい版に替わります".into();
    }
    if kept {
        // 前の版に戻す。ソースも戻しておくと、次に起動したときにもう一度試す
        let _ = std::fs::rename(&keep, &ex5);
        if let Some(w) = was {
            let _ = std::fs::write(&src, w);
        }
        return "SumiBridge の新しい版をコンパイルできませんでした(前の版のまま動きます)。MT5 を再起動してから、sumi-serve を起動し直してください".into();
    }
    "SumiBridge.mq5 を MT5 に置きましたが、コンパイルできませんでした。MetaEditor で開いてコンパイル(F7)してください".into()
}

/// ファイル経由の橋渡し。MT5 の MQL5/Files/SumiBridge を見張り続ける(戻らない)。
///   want.txt  … こちらが書く。1行目は「A <最後に取り込んだファイル名> <いまの時刻(UTC秒)>」、続けて欲しいもの
///   alive.txt … MT5 側が書く。新しければ MT5 側が動いている
///   out/*.msg … MT5 側が書く。取り込んだら消す
pub fn file_bridge(store: std::sync::Arc<std::sync::Mutex<Store>>, files: PathBuf) {
    let dir = files.join("SumiBridge");
    let inbox = dir.join("out");
    let _ = std::fs::create_dir_all(&inbox);
    let mut ack = String::new();
    loop {
        let mut names: Vec<PathBuf> = std::fs::read_dir(&inbox).map(|d| d.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "msg")).collect()).unwrap_or_default();
        names.sort();
        let alive = dir.join("alive.txt").metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|d| d.as_secs() < ALIVE_SECS);
        let want = {
            let mut st = match store.lock() {
                Ok(s) => s,
                Err(p) => p.into_inner(),
            };
            for p in &names {
                if let Ok(raw) = std::fs::read(p) {
                    st.apply_message(&String::from_utf8_lossy(&raw));
                    ack = p.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
                }
                let _ = std::fs::remove_file(p);
            }
            if alive {
                st.ea_seen = Some(Instant::now());
            }
            st.want_text()
        };
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
        let tmp = dir.join("want.tmp");
        if std::fs::write(&tmp, format!("A\t{ack}\t{now}\n{want}")).is_ok() {
            // MT5 側が読んでいる最中だと置き換えに失敗することがある。次の回でまた書く
            let _ = std::fs::rename(&tmp, dir.join("want.txt"));
        }
        std::thread::sleep(std::time::Duration::from_millis(if names.is_empty() { 250 } else { 30 }));
    }
}


fn text(req: tiny_http::Request, status: u16, body: String) {
    crate::respond(req, status, "text/plain; charset=utf-8", body.into_bytes());
}

fn json(req: tiny_http::Request, body: String) {
    crate::respond(req, 200, "application/json", body.into_bytes());
}

pub fn handle(mut req: tiny_http::Request, url: &str, store: &std::sync::Mutex<Store>, gate: &crate::Gate) {
    if let Some((code, why)) = crate::refuse(&req, gate) {
        return text(req, code, why.into());
    }
    let path = url.split('?').next().unwrap_or("");
    let q = query(url);
    let get = |k: &str| q.get(k).cloned().unwrap_or_default();
    // 銘柄の名前は MT5 へ渡すファイルの1行に入るので、行や列を足せる文字は受け付けない
    if q.values().any(|v| v.chars().any(|c| c.is_control())) {
        return text(req, 400, "使えない文字が入っています".into());
    }
    let is_post = *req.method() == tiny_http::Method::Post;
    let mut body = String::new();
    if is_post {
        let mut raw = Vec::new();
        if req.as_reader().take(BODY_MAX + 1).read_to_end(&mut raw).is_err() || raw.len() as u64 > BODY_MAX {
            return text(req, 413, "too large".into());
        }
        // 終わりに付いてくる 0 は捨てる
        while raw.last() == Some(&0) {
            raw.pop();
        }
        body = String::from_utf8_lossy(&raw).to_string();
    }
    let mut st = match store.lock() {
        Ok(s) => s,
        Err(p) => p.into_inner(),
    };
    match (path, is_post) {
        ("/mt5/status", false) => {
            let age = st.ea_seen.map(|t| t.elapsed().as_secs_f64());
            json(req, format!("{{\"ea\":{},\"ea_age\":{},\"symbols\":{}}}", st.ea_alive(), age.map(num).unwrap_or("null".into()), st.symbols.len()));
        }
        ("/mt5/symbols", false) => {
            let rows: Vec<String> = st.symbols.iter().map(|s| format!("[{},{},{}]", json_str(&s[0]), json_str(&s[1]), json_str(&s[2]))).collect();
            json(req, format!("{{\"ea\":{},\"symbols\":[{}]}}", st.ea_alive(), rows.join(",")));
        }
        ("/mt5/symbols", true) => {
            st.apply_symbols(&body);
            text(req, 200, "ok".into());
        }
        ("/mt5/bars", false) => {
            let (sym, tf) = (get("symbol"), get("tf"));
            if sym.is_empty() || !TFS.contains(&tf.as_str()) {
                return text(req, 400, "symbol と tf が必要です".into());
            }
            st.wants.insert((sym.clone(), tf.clone()), Instant::now());
            let limit = get("limit").parse::<usize>().unwrap_or(5000).clamp(1, 20_000);
            let before = get("before").parse::<i64>().ok();
            let alive = st.ea_alive();
            let floor = st.floor(&tf);
            let s = st.series(&sym, &tf);
            s.flatten();
            let end = before.map(|b| s.bars.partition_point(|x| x.0 < b)).unwrap_or(s.bars.len());
            let start = end.saturating_sub(limit);
            let rows: Vec<String> = s.bars[start..end].iter().map(|(t, v)| format!("[{t},{},{},{},{},{}]", num(v[0]), num(v[1]), num(v[2]), num(v[3]), num(v[4]))).collect();
            // これより古い足が、もう無いと分かっているか
            // 細かい足を直近だけにしている設定で、その範囲より前を聞かれた
            let capped = start == 0 && !s.complete && floor.is_some_and(|f| s.bars.first().is_some_and(|b| b.0 <= f));
            let no_older = (s.complete || capped) && start == 0;
            json(req, format!("{{\"ea\":{alive},\"complete\":{no_older},\"capped\":{capped},\"bars\":[{}]}}", rows.join(",")));
        }
        ("/mt5/warm", false) => {
            let now = Instant::now();
            let tfs: Vec<String> = get("tfs").split(',').filter(|t| TFS.contains(t)).map(str::to_string).collect();
            let mut n = 0;
            for s in get("symbols").split(',').filter(|s| !s.is_empty()).take(300) {
                for tf in &tfs {
                    st.warm.insert((s.to_string(), tf.clone()), now);
                    n += 1;
                }
            }
            text(req, 200, format!("ok {n}"));
        }
        // 一括取り寄せ。GET で進み具合、POST(本文に銘柄を1行ずつ、tfs=…)で開始、POST ?stop=1 で中止
        ("/mt5/bulk", false) => json(req, st.bulk_json()),
        // 細かい足(1・3・5分)も過去まで取るか。?fine_full=1 / 0
        ("/mt5/config", true) => {
            if let Ok(v) = get("fine_full").parse::<u8>() {
                st.set_fine_full(v == 1);
            }
            let out = st.bulk_json();
            json(req, out);
        }
        ("/mt5/bulk", true) => {
            if get("stop") == "1" {
                st.stop_bulk();
            } else if get("retry") == "1" {
                st.retry_failed();
            } else {
                let tfs: Vec<String> = get("tfs").split(',').filter(|t| TFS.contains(t)).map(str::to_string).collect();
                let syms: Vec<String> = body.lines().map(str::trim).filter(|s| !s.is_empty() && !s.contains('\t')).take(20_000).map(str::to_string).collect();
                if tfs.is_empty() || syms.is_empty() {
                    return text(req, 400, "銘柄と時間足が必要です".into());
                }
                if get("add") == "1" {
                    st.add_bulk(&syms, &tfs);
                } else {
                    st.stop_bulk();
                    st.start_bulk(&syms, &tfs);
                }
            }
            let out = st.bulk_json();
            json(req, out);
        }
        ("/mt5/quotes", false) => {
            let now = Instant::now();
            let mut rows = Vec::new();
            for s in get("symbols").split(',').filter(|s| !s.is_empty()).take(200) {
                st.want_quotes.insert(s.to_string(), now);
                if let Some((last, prev)) = st.quotes.get(s) {
                    rows.push(format!("[{},{},{}]", json_str(s), num(*last), num(*prev)));
                }
            }
            json(req, format!("{{\"q\":[{}]}}", rows.join(",")));
        }
        ("/mt5/quotes", true) => {
            st.apply_quotes(&body);
            text(req, 200, "ok".into());
        }
        // MT5 側(EA)が毎秒読む。1行に1つ、タブ区切り
        //   B <銘柄> <時間足> <持っている最新の足の時刻(秒)> <最古の足の時刻(秒)> <最古まで受け取り済みなら1>
        //   Q <銘柄>
        ("/mt5/want", false) => {
            st.ea_seen = Some(Instant::now());
            let out = st.want_text();
            text(req, 200, out);
        }
        ("/mt5/push", true) => {
            let (sym, tf) = (get("symbol"), get("tf"));
            if sym.is_empty() || !TFS.contains(&tf.as_str()) {
                return text(req, 400, "symbol と tf が必要です".into());
            }
            let n = st.apply_push(&sym, &tf, &body, get("done") == "1");
            text(req, 200, format!("ok {n}"));
        }
        _ => text(req, 404, "not found".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn broker_clock_change_does_not_duplicate_bars() {
        const H: i64 = 3_600_000;
        let dir = std::env::temp_dir().join(format!("sumi-mt5-dst-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let b = |t: i64, c: f64, v: f64| (t, [c, c + 1.0, c - 1.0, c, v]);
        let mut st = Store::new(dir.clone());
        let times = |st: &mut Store, tf: &str| {
            let s = st.series("X", tf);
            s.flatten();
            s.bars.iter().map(|x| (x.0 / H, x.1[4])).collect::<Vec<_>>()
        };
        // 月足が、1時間あと・1時間前の時刻で届き直しても、同じ足のまま新しくなる
        st.push("X", "MN1", vec![b(0, 1.0, 5.0), b(720 * H, 2.0, 5.0)], false);
        st.push("X", "MN1", vec![(721 * H, [2.0, 3.5, 1.0, 3.2, 9.0])], false);
        st.push("X", "MN1", vec![(719 * H, [2.0, 3.6, 1.0, 3.3, 10.0])], false);
        assert_eq!(times(&mut st, "MN1"), [(0, 5.0), (720, 10.0)]);
        // 1時間足: 金曜の最後の2本が1時間あとで届き直し、そのあとに新しい足が続く
        st.push("X", "H1", vec![b(8 * H, 1.0, 3.0), b(9 * H, 2.0, 4.0), b(10 * H, 3.0, 5.0)], false);
        st.push("X", "H1", vec![b(10 * H, 2.0, 4.0), b(11 * H, 3.0, 5.0), b(60 * H, 4.0, 6.0)], false);
        assert_eq!(times(&mut st, "H1"), [(8, 3.0), (9, 4.0), (10, 5.0), (60, 6.0)]);
        // ふつうの続きは、そのまま足される
        st.push("X", "H1", vec![b(60 * H, 4.0, 7.0), b(61 * H, 4.0, 1.0)], false);
        assert_eq!(times(&mut st, "H1")[3..], [(60, 7.0), (61, 1.0)]);
        st.push("X", "H4", vec![b(0, 1.0, 3.0), b(4 * H, 2.0, 4.0)], false);
        st.push("X", "H4", vec![b(4 * H, 2.0, 5.0), b(8 * H, 2.0, 1.0)], false);
        assert_eq!(times(&mut st, "H4"), [(0, 3.0), (4, 5.0), (8, 1.0)]);
        assert_eq!((ask_from("H1", Some(7_200_000)), ask_from("D1", Some(7_200_000)), ask_from("D1", None)), (7200, 3500, 0));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 前の版が保存した足も、届く足も、足ごとの夏冬の時差で直る。2度直したりしない
    #[test]
    fn summer_bars_are_put_right() {
        const H: i64 = 3_600_000;
        let dir = std::env::temp_dir().join(format!("sumi-mt5-summer-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        // 米国式の業者の為替(1時間足、日曜 17:00 開始)。2025-01-05 22:00 UTC から60週
        let us = Rule::Us;
        let truth: Vec<i64> = (0..60 * 168).map(|h| 1_736_114_400_000 + h * H).filter(|t| {
            let ny = t - if us.summer(*t) { 4 * H } else { 5 * H };
            // 1970-01-04 17:00 が日曜の始まり
            (ny - (3 * 24 + 17) * H).rem_euclid(168 * H) < 120 * H
        }).collect();
        let now = now_ms();
        let ea: Vec<Bar> = truth.iter().map(|t| (us.to_ea(*t, us.extra(now)), [1.0, 1.0, 1.0, *t as f64, 1.0])).collect();
        let right = |st: &mut Store, sym: &str, tf: &str| {
            let s = st.series(sym, tf);
            s.flatten();
            !s.bars.is_empty() && s.bars.iter().all(|b| b.0 as f64 == b.1[3])
        };
        let mut st = Store::new(dir.clone());
        // 株だけでは決められない。届いたまま残す
        st.push("NVDA", "H1", ea[..3000].to_vec(), true);
        assert!(st.clock.is_none() && !right(&mut st, "NVDA", "H1"));
        // 為替が届くと分かり、先に持っていた株も直る
        let mid = ea.len() - 7000;
        st.push("EURUSD", "H1", ea[mid..].to_vec(), false);
        assert_eq!(st.clock, Some(us));
        assert!(right(&mut st, "NVDA", "H1") && right(&mut st, "EURUSD", "H1"));
        // 続きの古い足は、MT5 側の数え方で頼み、直して足す
        assert_eq!(st.span("EURUSD", "H1"), (ea[mid].0 / 1000, ea[ea.len() - 1].0 / 1000));
        st.push("EURUSD", "H1", ea[..mid].to_vec(), true);
        assert!(right(&mut st, "EURUSD", "H1") && st.series("EURUSD", "H1").bars.len() == ea.len());
        st.release(&("NVDA".into(), "H1".into()));
        // 起動し直しても、もう一度は直さない。設定の行が消えても、ファイルの印から分かる
        st.set_fine_full(true);
        for again in 0..2 {
            let mut st = Store::new(dir.clone());
            assert_eq!((st.clock, st.fine_full), (Some(us), again == 0));
            assert!(right(&mut st, "NVDA", "H1") && right(&mut st, "EURUSD", "H1"));
            assert!(st.complete_on_disk("EURUSD", "H1") && st.series("EURUSD", "H1").complete);
            let _ = std::fs::remove_file(dir.join("settings.txt"));
        }
        // 業者の時計が暦より遅れて(早く)切り替わっても、引いた時差が届いていれば正しく直る
        let (before, after) = (1_772_928_000_000 - 2 * H, 1_772_928_000_000 + 30 * H); // 2026-03-08 00:00 UTC の前後
        assert!(!us.summer(before) && us.summer(after) && us.near_switch(before) && us.near_switch(after));
        let mut st = Store::new(dir.clone());
        (st.off, st.base) = (Some(2 * H), None);
        st.learn_base(1_768_000_000_000); // 2026年1月
        assert_eq!((st.base, st.shift(us, before)), (Some(2 * H), 0));
        st.learn_base(after); // 暦はもう夏、業者はまだ冬の時差
        assert_eq!((st.base, st.shift(us, after)), (Some(2 * H), 0));
        st.off = Some(3 * H);
        st.learn_base(after);
        assert_eq!((st.base, st.shift(us, after)), (Some(2 * H), H));
        // 業者を替えた
        st.off = Some(-4 * H);
        st.learn_base(after);
        assert_eq!(st.base, Some(-5 * H));
        assert_eq!(Store::new(dir.clone()).base, Some(-5 * H));
        // MT5 側の文から時差を読む。前の版の文(時差なし)も読める
        let july = 1_784_000_000 / 3600 * 3600;
        let extra = us.extra(now) / 1000;
        for off in [format!("\t{}", 7200 + extra), String::new()] {
            let mut st = Store::new(dir.clone());
            st.base = Some(2 * H);
            st.apply_message(&format!("push\tGBPUSD\tH1\t0{off}\n{},1,2,0.5,1.5,9\n", july + 3600 - extra));
            assert_eq!((st.off.is_some(), st.base), (!off.is_empty(), Some(2 * H)));
            assert_eq!(st.series[&("GBPUSD".into(), "H1".into())].bars[0].0, july * 1000);
            let _ = std::fs::remove_file(dir.join(file_name("GBPUSD", "H1")));
        }
        // 設定の行を手で書き換えると、その決まりで直し直す
        std::fs::write(dir.join("settings.txt"), "clock=fixed\n").unwrap();
        let mut st = Store::new(dir.clone());
        let s = st.series("EURUSD", "H1");
        assert!(s.bars.iter().all(|b| b.0 == us.wall(b.1[3] as i64)));
        // 前の版の形(印なし)に戻したファイルも、起動のときに見分けて直す
        for sym in ["NVDA", "EURUSD"] {
            let s = &ea[..if sym == "NVDA" { 3000 } else { ea.len() }];
            let mut s = Series { bars: s.to_vec(), complete: true, ..Default::default() };
            Store::save(&dir, sym, "H1", &mut s);
        }
        let _ = std::fs::remove_file(dir.join("settings.txt"));
        let mut st = Store::new(dir.clone());
        assert_eq!(st.clock, Some(us));
        assert!(right(&mut st, "NVDA", "H1") && right(&mut st, "EURUSD", "H1"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn push_merges_in_any_order_and_survives_reload() {
        let dir = std::env::temp_dir().join(format!("sumi-mt5-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let b = |t: i64, c: f64| (t, [c, c, c, c, 1.0]);
        let mut st = Store::new(dir.clone());
        st.push("USDJPY.r", "H1", vec![b(3000, 3.0), b(4000, 4.0)], false);
        st.push("USDJPY.r", "H1", vec![b(1000, 1.0), b(2000, 2.0)], false);
        st.push("USDJPY.r", "H1", vec![b(4000, 4.5), b(5000, 5.0)], true);
        st.push("USDJPY.r", "H1", vec![b(500, 0.5)], false);
        st.push("USDJPY.r", "H1", vec![b(100, 0.1), b(200, 0.2)], false);
        let s = st.series("USDJPY.r", "H1");
        assert_eq!(s.oldest(), Some(100));
        s.flatten();
        assert_eq!(s.bars.iter().map(|x| x.0).collect::<Vec<_>>(), vec![100, 200, 500, 1000, 2000, 3000, 4000, 5000]);
        s.bars.drain(..3);
        assert_eq!(s.bars.iter().map(|x| x.0).collect::<Vec<_>>(), vec![1000, 2000, 3000, 4000, 5000]);
        assert_eq!(s.bars[3].1[3], 4.5);
        let mut again = Store::new(dir.clone());
        let s2 = again.series("USDJPY.r", "H1");
        assert!(s2.complete && s2.bars.len() == 5);
        again.at_once = 2;
        // 一括取り寄せ: 済んでいるものは飛ばし、残りを2つずつ頼む。起動し直しても続きから
        again.start_bulk(&["USDJPY.r".into(), "EURUSD".into(), "GBPUSD".into()], &["H1".into(), "D1".into()]);
        let mut out = String::new();
        again.bulk_step(&mut out);
        assert_eq!(out.lines().count(), 2);
        assert!(out.starts_with("B\tUSDJPY.r\tD1\t") && out.ends_with("\t10\n"));
        let resumed = Store::new(dir.clone());
        assert_eq!((resumed.bulk.total, resumed.bulk.queue.len()), (6, 6));
        again.push("USDJPY.r", "D1", vec![b(1000, 1.0)], true);
        let mut out = String::new();
        again.bulk_step(&mut out);
        assert_eq!(again.bulk.done, 1);
        assert!(out.contains("EURUSD\tD1") && out.contains("GBPUSD\tD1"));
        // 足すときは、重なる分を飛ばし、時間足の長い順を保つ
        again.add_bulk(&["XAUUSD".into(), "EURUSD".into()], &["D1".into(), "H1".into()]);
        let order: Vec<String> = again.bulk.queue.iter().map(|k| format!("{}@{}", k.0, k.1)).collect();
        assert_eq!(order, ["XAUUSD@D1", "USDJPY.r@H1", "EURUSD@H1", "GBPUSD@H1", "XAUUSD@H1"]);
        assert_eq!(again.bulk.total, 8);
        // 細かい足は既定では直近だけ。範囲まで届けば MT5 に「済み」と伝える
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() as i64;
        again.push("EURUSD", "M1", vec![b(now - 3_600_000, 1.0)], false);
        assert_eq!(again.done_flag("EURUSD", "M1"), 0);
        again.push("EURUSD", "M1", vec![b(now - 40 * 86_400_000, 1.0)], false);
        assert_eq!(again.done_flag("EURUSD", "M1"), 1);
        again.set_fine_full(true);
        assert_eq!(again.done_flag("EURUSD", "M1"), 0);
        assert!(Store::new(dir.clone()).fine_full);
        // 使っていない足はメモリから外れ、次に読むときファイルから戻る
        again.bulk = Bulk::default();
        again.push("SILVER", "H1", vec![b(1000, 1.0), b(2000, 2.0)], false);
        again.wants.insert(("SILVER".into(), "D1".into()), Instant::now());
        again.series("SILVER", "D1");
        again.sweep(std::time::Duration::from_secs(600));
        assert!(again.series.contains_key(&("SILVER".to_string(), "H1".to_string())));
        again.sweep(std::time::Duration::ZERO);
        assert_eq!(again.series.keys().cloned().collect::<Vec<_>>(), [("SILVER".to_string(), "D1".to_string())]);
        assert_eq!(again.series("SILVER", "H1").bars.len(), 2);
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(decode("%23AAPL+x%2"), "#AAPL x%2");
        assert_eq!(query("/mt5/bars?symbol=EURUSD%2B&tf=H1")["symbol"], "EURUSD+");
    }
}
