//! 同期の三方向マージ。
//!
//! 前に同期したときの中身(base)・この端末の今(local)・サーバーの今(remote)を比べて、
//! 片方だけが変えた所はその変更を、両方が変えた所は項目ごとにまとめる。
//! 2台で同時に別の線を描いても、別の銘柄を足しても、両方が残る。
//!
//! 配列の扱い:
//! - `uid` を持つもの(指標)・`name` を持つもの(リスト・スクリプト・テンプレート)は、その値で同じ項目を見分ける
//! - `id` を持つもの(描画・アラート)は、その番号で見分ける。線を動かしても同じ線として扱える
//! - 文字列や、見分ける印のない中身(リストの銘柄)は、中身そのもので見分ける(足した・消したを両方生かす)
//! - 数の並び(指標の設定値・色・座標など)は1つの値として扱う
//! - `panes`(画面の並び)は位置で対応させる
//!
//! 両方が同じ所を違う値に変えたときは、この端末(local)の値を残す。`next_uid` は大きい方。

use serde_json::{Map, Value};
use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};

pub fn merge3(base: &Value, local: &Value, remote: &Value) -> Value {
    merge_at(&mut Vec::new(), base, local, remote)
}

fn merge_at(path: &mut Vec<String>, b: &Value, l: &Value, r: &Value) -> Value {
    if l == r || r == b {
        return l.clone();
    }
    if l == b {
        return r.clone();
    }
    // 両方が変えた
    match (l, r) {
        (Value::Object(lo), Value::Object(ro)) => {
            let empty = Map::new();
            let bo = b.as_object().unwrap_or(&empty);
            let mut out = Map::new();
            let keys: Vec<&String> = lo.keys().chain(ro.keys().filter(|k| !lo.contains_key(*k))).collect();
            for k in keys {
                path.push(k.clone());
                if let Some(v) = merge_opt(path, bo.get(k), lo.get(k), ro.get(k)) {
                    out.insert(k.clone(), v);
                }
                path.pop();
            }
            Value::Object(out)
        }
        (Value::Array(la), Value::Array(ra)) => {
            let empty = Vec::new();
            let ba = b.as_array().unwrap_or(&empty);
            if path.len() == 1 && path[0] == "panes" {
                return Value::Array(merge_positional(path, ba, la, ra));
            }
            // 段や線ごとの見た目は並び順に意味があるので、まとめて1つの値として扱う
            if path.last().is_some_and(|k| matches!(k.as_str(), "levels" | "plots" | "fills")) {
                return l.clone();
            }
            match item_key(ba, la, ra) {
                Some(key) => Value::Array(merge_items(path, key, ba, la, ra)),
                // 数の並びなどは1つの値。両方が変えたらこの端末の値
                None => l.clone(),
            }
        }
        (Value::Number(ln), Value::Number(rn)) if path.last().is_some_and(|k| k == "next_uid") => {
            if rn.as_u64() > ln.as_u64() { r.clone() } else { l.clone() }
        }
        _ => l.clone(),
    }
}

/// 項目があるかないかも含めて比べる。None は「その項目が無い」
fn merge_opt(path: &mut Vec<String>, b: Option<&Value>, l: Option<&Value>, r: Option<&Value>) -> Option<Value> {
    if l == r || r == b {
        return l.cloned();
    }
    if l == b {
        return r.cloned();
    }
    match (l, r) {
        (Some(l), Some(r)) => Some(merge_at(path, b.unwrap_or(&Value::Null), l, r)),
        // 片方が消して、もう片方が変えた: 変えた方を残す(消えるより安全)
        (Some(x), None) | (None, Some(x)) => Some(x.clone()),
        (None, None) => None,
    }
}

/// 番号の無い描画・アラート(以前の版のもの)に番号を付ける。
/// どの端末で付けても同じ番号になるよう、中身から作る
pub fn fill_ids(doc: &mut Value) {
    fn fill(list: &mut Vec<Value>, seed: &str, keys: &[&str]) {
        let mut seen: HashMap<u64, u64> = HashMap::new();
        for v in list {
            if !v.is_object() || v["id"].as_u64().is_some_and(|i| i > 0) {
                continue;
            }
            let mut h = std::collections::hash_map::DefaultHasher::new();
            seed.hash(&mut h);
            for k in keys {
                v[*k].to_string().hash(&mut h);
            }
            let k = h.finish();
            let n = seen.entry(k).or_insert(0);
            *n += 1;
            // JSON にしてもずれないよう 2^53 より小さくする
            v["id"] = (((k ^ n.wrapping_mul(0x9E37_79B9_7F4A_7C15)) >> 11).max(1)).into();
        }
    }
    if let Some(m) = doc["drawings"].as_object_mut() {
        for (sym, list) in m {
            if let Some(l) = list.as_array_mut() {
                fill(l, sym, &["kind", "pts"]);
            }
        }
    }
    if let Some(l) = doc["alerts"].as_array_mut() {
        fill(l, "alert", &["symbol", "price", "cond"]);
    }
}

/// 指標が指しているスクリプトの名前を付け替える(画面・テンプレート・控えのどこにあっても)
pub fn rename_script_refs(v: &mut Value, old: &str, new: &str) {
    match v {
        Value::Object(o) => {
            for (k, x) in o.iter_mut() {
                if k == "Script" && x.as_str() == Some(old) {
                    *x = new.into();
                } else {
                    rename_script_refs(x, old, new);
                }
            }
        }
        Value::Array(a) => a.iter_mut().for_each(|x| rename_script_refs(x, old, new)),
        _ => {}
    }
}

/// まだ使われていない名前にする(「名前」「名前 2」「名前 3」…)
pub fn free_name(want: &str, taken: impl Fn(&str) -> bool) -> String {
    if !taken(want) {
        return want.to_string();
    }
    (2..).map(|k| format!("{want} {k}")).find(|n| !taken(n)).unwrap_or_default()
}

/// 2台が別々に作ったスクリプトやテンプレートの名前がぶつかっていたら、この端末の方の名前を変えて両方残す。
/// 変えたスクリプトの (前の名前, 新しい名前) を返す
pub fn split_names(base: &Value, local: &mut Value, remote: &Value) -> Vec<(String, String)> {
    let mut renamed = Vec::new();
    for key in ["scripts", "templates"] {
        let find = |doc: &Value, n: &str| doc[key].as_array().and_then(|a| a.iter().find(|v| v["name"] == n)).cloned();
        let names: Vec<String> = local[key].as_array().into_iter().flatten().filter_map(|v| v["name"].as_str().map(String::from)).collect();
        for n in names {
            let clash = find(base, &n).is_none() && find(remote, &n).is_some_and(|r| find(local, &n).as_ref() != Some(&r));
            if !clash {
                continue;
            }
            let new = free_name(&n, |x| find(local, x).is_some() || find(remote, x).is_some());
            if let Some(v) = local[key].as_array_mut().and_then(|a| a.iter_mut().find(|v| v["name"] == n.as_str())) {
                v["name"] = new.as_str().into();
            }
            if key == "scripts" {
                rename_script_refs(local, &n, &new);
                renamed.push((n, new));
            }
        }
    }
    renamed
}

#[derive(Clone, Copy)]
enum Key {
    Id,
    Uid,
    Name,
    /// 中身そのもの
    Whole,
}

/// 配列の項目を見分ける方法。None は「1つの値として扱う」
fn item_key(b: &[Value], l: &[Value], r: &[Value]) -> Option<Key> {
    let all = || b.iter().chain(l).chain(r);
    if all().next().is_none() {
        return None;
    }
    if all().all(|v| v.get("id").and_then(|u| u.as_u64()).is_some_and(|u| u > 0)) {
        return Some(Key::Id);
    }
    if all().all(|v| v.get("uid").is_some_and(|u| u.is_u64())) {
        return Some(Key::Uid);
    }
    if all().all(|v| v.get("name").is_some_and(|n| n.is_string())) {
        return Some(Key::Name);
    }
    if all().all(|v| v.is_string() || v.is_object()) {
        return Some(Key::Whole);
    }
    None
}

/// 項目ごとの印。同じ中身が2つあっても別のものとして数える
fn keyed(key: Key, items: &[Value]) -> Vec<String> {
    let mut seen: HashMap<String, usize> = HashMap::new();
    items
        .iter()
        .map(|v| {
            let k = match key {
                Key::Id => format!("i{}", v["id"]),
                Key::Uid => format!("u{}", v["uid"]),
                Key::Name => format!("n{}", v["name"]),
                Key::Whole => format!("w{v}"),
            };
            let n = seen.entry(k.clone()).or_insert(0);
            *n += 1;
            format!("{k}#{n}")
        })
        .collect()
}

fn merge_items(path: &mut Vec<String>, key: Key, b: &[Value], l: &[Value], r: &[Value]) -> Vec<Value> {
    let (bk, lk, rk) = (keyed(key, b), keyed(key, l), keyed(key, r));
    let bm: HashMap<&String, &Value> = bk.iter().zip(b).collect();
    let rm: HashMap<&String, &Value> = rk.iter().zip(r).collect();
    let lset: HashSet<&String> = lk.iter().collect();
    // この端末の並びを土台に、サーバー側で消されたものを除く
    let mut out: Vec<(String, Value)> = Vec::new();
    for (k, lv) in lk.iter().zip(l) {
        let bv = bm.get(k).copied();
        match rm.get(k) {
            Some(rv) => {
                path.push(k.clone());
                out.push((k.clone(), merge_at(path, bv.unwrap_or(&Value::Null), lv, rv)));
                path.pop();
            }
            None => {
                // サーバー側で消された。この端末が変えていなければ消す
                if bv.is_none() || bv != Some(lv) {
                    out.push((k.clone(), lv.clone()));
                }
            }
        }
    }
    // サーバー側で増えたもの(またはこの端末が消したがサーバー側で変えたもの)を、サーバーでの並びの位置に入れる
    for (i, (k, rv)) in rk.iter().zip(r).enumerate() {
        if lset.contains(k) {
            continue;
        }
        let bv = bm.get(k).copied();
        if bv == Some(rv) {
            continue; // この端末が消した
        }
        let after = rk[..i].iter().rev().find_map(|p| out.iter().position(|(ok, _)| ok == p));
        let at = after.map(|p| p + 1).unwrap_or(0);
        out.insert(at, (k.clone(), rv.clone()));
    }
    out.into_iter().map(|(_, v)| v).collect()
}

fn merge_positional(path: &mut Vec<String>, b: &[Value], l: &[Value], r: &[Value]) -> Vec<Value> {
    // 画面の数を変えた方に合わせる(両方変えたらこの端末)
    let n = if l.len() != b.len() || r.len() == b.len() { l.len() } else { r.len() };
    let null = Value::Null;
    (0..n)
        .map(|i| {
            path.push(i.to_string());
            let v = merge_at(path, b.get(i).unwrap_or(&null), l.get(i).unwrap_or(&null), r.get(i).unwrap_or(&null));
            path.pop();
            v
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn same_new_name_on_two_devices_keeps_both() {
        let base = json!({"scripts": [{"name": "A", "src": "a"}], "templates": []});
        let mut local = json!({"scripts": [{"name": "A", "src": "a2"}, {"name": "S 7", "src": "mine"}], "templates": [], "global_inds": [{"uid": 1, "kind": {"Script": "S 7"}}]});
        let remote = json!({"scripts": [{"name": "A", "src": "a"}, {"name": "S 7", "src": "theirs"}], "templates": []});
        assert_eq!(split_names(&base, &mut local, &remote), vec![("S 7".to_string(), "S 7 2".to_string())]);
        assert_eq!(local["global_inds"][0]["kind"]["Script"], "S 7 2");
        let m = merge3(&base, &local, &remote);
        let src = |n: &str| m["scripts"].as_array().unwrap().iter().find(|s| s["name"] == n).map(|s| s["src"].clone());
        assert_eq!((src("A"), src("S 7"), src("S 7 2")), (Some(json!("a2")), Some(json!("theirs")), Some(json!("mine"))));
        // そろったあとは、もう変えない
        let mut again = m.clone();
        assert!(split_names(&remote, &mut again, &m).is_empty());
    }

    fn doc() -> Value {
        json!({
            "theme": "Sumi",
            "next_uid": 10,
            "lists": [{"name": "メイン", "symbols": ["A", "B", "C"]}, {"name": "FX", "symbols": ["X"]}],
            "drawings": {"BTC": [{"kind": "HLine", "pts": [[1, 100.0]]}]},
            "panes": [{"symbol": "BTC", "tf": "H1", "inds": [{"uid": 1, "params": [20.0, 0.0]}, {"uid": 2, "params": [14.0]}]}],
            "alerts": [],
        })
    }

    #[test]
    fn both_sides_survive() {
        let b = doc();
        let mut l = b.clone();
        let mut r = b.clone();
        // この端末: 線を足し、リストに D を足し、指標1の設定を変える
        l["drawings"]["BTC"].as_array_mut().unwrap().push(json!({"kind": "Trend", "pts": [[1, 1.0], [2, 2.0]]}));
        l["lists"][0]["symbols"].as_array_mut().unwrap().push(json!("D"));
        l["panes"][0]["inds"][0]["params"] = json!([50.0, 0.0]);
        l["next_uid"] = json!(12);
        // ほかの端末: 別の線を足し、B を消し、新しいリストを作り、指標2を消し、配色を変える
        r["drawings"]["BTC"].as_array_mut().unwrap().push(json!({"kind": "Rect", "pts": [[3, 1.0], [4, 2.0]]}));
        r["drawings"]["ETH"] = json!([{"kind": "VLine", "pts": [[5, 0.0]]}]);
        r["lists"][0]["symbols"] = json!(["A", "C"]);
        r["lists"].as_array_mut().unwrap().push(json!({"name": "株", "symbols": ["7203.T"]}));
        r["panes"][0]["inds"].as_array_mut().unwrap().remove(1);
        r["theme"] = json!("Washi");
        r["next_uid"] = json!(15);

        let m = merge3(&b, &l, &r);
        let kinds: Vec<&str> = m["drawings"]["BTC"].as_array().unwrap().iter().map(|d| d["kind"].as_str().unwrap()).collect();
        assert_eq!(kinds, ["HLine", "Rect", "Trend"].iter().copied().filter(|k| kinds.contains(k)).collect::<Vec<_>>());
        assert_eq!(kinds.len(), 3);
        assert_eq!(m["drawings"]["ETH"].as_array().unwrap().len(), 1);
        assert_eq!(m["lists"][0]["symbols"], json!(["A", "C", "D"]));
        assert_eq!(m["lists"].as_array().unwrap().iter().map(|x| x["name"].as_str().unwrap()).collect::<Vec<_>>(), ["メイン", "FX", "株"]);
        assert_eq!(m["panes"][0]["inds"], json!([{"uid": 1, "params": [50.0, 0.0]}]));
        assert_eq!(m["theme"], json!("Washi"));
        assert_eq!(m["next_uid"], json!(15));
    }

    #[test]
    fn moving_the_same_line_on_both_sides_keeps_one_line() {
        let mut b = doc();
        b["alerts"] = json!([{"symbol": "BTC", "price": 90.0, "cond": "Cross", "active": true}]);
        let (mut l, mut r) = (b.clone(), b.clone());
        // 別々の端末で番号を付けても、同じ番号になる
        for d in [&mut b, &mut l, &mut r] {
            fill_ids(d);
        }
        assert_eq!(b, l);
        l["drawings"]["BTC"][0]["pts"] = json!([[1, 101.0]]);
        r["drawings"]["BTC"][0]["pts"] = json!([[1, 102.0]]);
        // 片方でアラートの値段を変え、もう片方では鳴って止まった
        l["alerts"][0]["price"] = json!(91.0);
        r["alerts"][0]["active"] = json!(false);
        let m = merge3(&b, &l, &r);
        assert_eq!(m["drawings"]["BTC"].as_array().unwrap().len(), 1);
        assert_eq!(m["drawings"]["BTC"][0]["pts"], json!([[1, 101.0]]));
        assert_eq!((m["alerts"].as_array().unwrap().len(), &m["alerts"][0]["price"], &m["alerts"][0]["active"]), (1, &json!(91.0), &json!(false)));
        // 中身の同じ線が2本あっても、番号は別
        let mut two = json!({"drawings": {"X": [{"kind": "HLine", "pts": [[1, 1.0]]}, {"kind": "HLine", "pts": [[1, 1.0]]}]}});
        fill_ids(&mut two);
        assert_ne!(two["drawings"]["X"][0]["id"], two["drawings"]["X"][1]["id"]);
    }

    #[test]
    fn deletes_and_moves() {
        let b = doc();
        let mut l = b.clone();
        let mut r = b.clone();
        // この端末で線を動かす(古い線を消して新しい線)、ほかの端末で FX のリストを消す
        l["drawings"]["BTC"] = json!([{"kind": "HLine", "pts": [[1, 105.0]]}]);
        r["lists"].as_array_mut().unwrap().remove(1);
        let m = merge3(&b, &l, &r);
        assert_eq!(m["drawings"]["BTC"], json!([{"kind": "HLine", "pts": [[1, 105.0]]}]));
        assert_eq!(m["lists"].as_array().unwrap().len(), 1);
        // 数の並びは混ぜない: 両方が設定値を変えたら、この端末の値
        let mut l2 = b.clone();
        let mut r2 = b.clone();
        l2["panes"][0]["inds"][0]["params"] = json!([30.0, 1.0]);
        r2["panes"][0]["inds"][0]["params"] = json!([40.0]);
        assert_eq!(merge3(&b, &l2, &r2)["panes"][0]["inds"][0]["params"], json!([30.0, 1.0]));
        // 片方だけが変えたら、その変更
        assert_eq!(merge3(&b, &b, &r2), r2);
        assert_eq!(merge3(&b, &l2, &b), l2);
    }

    #[test]
    fn pane_count_follows_the_side_that_changed_it() {
        let b = doc();
        let mut l = b.clone();
        let mut r = b.clone();
        r["panes"].as_array_mut().unwrap().push(json!({"symbol": "ETH", "tf": "H4", "inds": []}));
        l["panes"][0]["symbol"] = json!("SOL");
        let m = merge3(&b, &l, &r);
        assert_eq!(m["panes"].as_array().unwrap().len(), 2);
        assert_eq!(m["panes"][0]["symbol"], json!("SOL"));
        assert_eq!(m["panes"][1]["symbol"], json!("ETH"));
    }
}
