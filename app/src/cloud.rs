//! Firebase(Auth と Firestore)に同期データを置く。どちらも REST で呼ぶので、アプリ版とブラウザ版で同じ。
//!
//! 置き場: `users/{uid}/sumi/head` と `users/{uid}/sumi/c0..`。
//! 中身は JSON を圧縮して base64 にし、Firestore の1文書の上限(1 MiB)に収まるよう分けて置く。
//! head には分けた数と書き込みの印(w)を置き、各片にも同じ w を置いて、食い違いを見分ける。
//! 書き込みは1回の commit でまとめて行い、head の updateTime が前に読んだときと同じ場合だけ通す
//! (ほかの端末が先に書いていたら通らず、読み直してマージする)。

use base64::Engine;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

/// Firestore の1文書に入れる文字数(上限 1 MiB に余裕を持たせる)
const CHUNK: usize = 800_000;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct FbConfig {
    /// Firebase の「ウェブ API キー」(公開してよい識別子。権限は Firestore のルールで守る)
    pub api_key: String,
    pub project: String,
    /// 開発用: エミュレーターのホスト(例 127.0.0.1)。空なら本物の Firebase
    pub emulator: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Session {
    pub uid: String,
    pub email: String,
    pub id_token: String,
    pub refresh_token: String,
    /// id_token が切れる時刻(UTCミリ秒)
    pub exp_ms: i64,
}

impl FbConfig {
    pub fn ready(&self) -> bool {
        !self.api_key.trim().is_empty() && !self.project.trim().is_empty()
    }
    fn emu(&self) -> Option<&str> {
        Some(self.emulator.trim()).filter(|h| !h.is_empty())
    }
    pub fn auth_url(&self, method: &str) -> String {
        let base = match self.emu() {
            Some(h) => format!("http://{h}:9099/identitytoolkit.googleapis.com"),
            None => "https://identitytoolkit.googleapis.com".into(),
        };
        format!("{base}/v1/accounts:{method}?key={}", self.api_key.trim())
    }
    pub fn token_url(&self) -> String {
        let base = match self.emu() {
            Some(h) => format!("http://{h}:9099/securetoken.googleapis.com"),
            None => "https://securetoken.googleapis.com".into(),
        };
        format!("{base}/v1/token?key={}", self.api_key.trim())
    }
    fn root(&self) -> String {
        format!("projects/{}/databases/(default)/documents", self.project.trim())
    }
    fn api(&self) -> String {
        match self.emu() {
            Some(h) => format!("http://{h}:8080/v1"),
            None => "https://firestore.googleapis.com/v1".into(),
        }
    }
    pub fn doc_name(&self, uid: &str, id: &str) -> String {
        format!("{}/users/{uid}/sumi/{id}", self.root())
    }
    pub fn doc_url(&self, uid: &str, id: &str) -> String {
        format!("{}/{}", self.api(), self.doc_name(uid, id))
    }
    pub fn batch_get_url(&self) -> String {
        format!("{}/{}:batchGet", self.api(), self.root())
    }
    pub fn commit_url(&self) -> String {
        format!("{}/{}:commit", self.api(), self.root())
    }
}

/// サインイン・登録の応答からセッションを作る
pub fn session_from_auth(v: &Value, now_ms: i64) -> Option<Session> {
    let s = |k: &str| v[k].as_str().map(str::to_string);
    let secs: i64 = s("expiresIn").and_then(|x| x.parse().ok()).unwrap_or(3600);
    Some(Session { uid: s("localId")?, email: s("email").unwrap_or_default(), id_token: s("idToken")?, refresh_token: s("refreshToken")?, exp_ms: now_ms + secs * 1000 })
}

/// トークンを取り直したときの応答(securetoken は名前の付け方が違う)
pub fn session_from_refresh(old: &Session, v: &Value, now_ms: i64) -> Option<Session> {
    let s = |k: &str| v[k].as_str().map(str::to_string);
    let secs: i64 = s("expires_in").and_then(|x| x.parse().ok()).unwrap_or(3600);
    Some(Session { uid: s("user_id").unwrap_or_else(|| old.uid.clone()), email: old.email.clone(), id_token: s("id_token")?, refresh_token: s("refresh_token").unwrap_or_else(|| old.refresh_token.clone()), exp_ms: now_ms + secs * 1000 })
}

/// Firebase の誤りを、読める文にする
/// もう一度ログインしてもらわないと直らない誤りか(通信の失敗や混雑なら、あとで試し直せばよい)
pub fn auth_lost(v: &Value) -> bool {
    matches!(v["error"]["message"].as_str().unwrap_or("").split(' ').next().unwrap_or(""), "TOKEN_EXPIRED" | "INVALID_REFRESH_TOKEN" | "USER_NOT_FOUND" | "USER_DISABLED")
}

pub fn auth_error(v: &Value, status: u16) -> String {
    let code = v["error"]["message"].as_str().unwrap_or("");
    let ja = match code.split(' ').next().unwrap_or("") {
        "EMAIL_EXISTS" => "このメールアドレスはもう登録されています。ログインしてください",
        "EMAIL_NOT_FOUND" | "INVALID_PASSWORD" | "INVALID_LOGIN_CREDENTIALS" => "メールアドレスかパスワードが違います",
        "WEAK_PASSWORD" => "パスワードが短すぎます(6文字以上)",
        "INVALID_EMAIL" => "メールアドレスの形が正しくありません",
        "TOO_MANY_ATTEMPTS_TRY_LATER" => "試した回数が多すぎます。しばらく待ってください",
        "USER_DISABLED" => "このアカウントは止められています",
        "TOKEN_EXPIRED" | "INVALID_REFRESH_TOKEN" | "USER_NOT_FOUND" => "ログインが切れました。もう一度ログインしてください",
        "OPERATION_NOT_ALLOWED" => "Firebase でメール・パスワードのログインが有効になっていません",
        _ if code.contains("API key not valid") => "API キーが正しくありません",
        _ => "",
    };
    if ja.is_empty() || !crate::is_ja() { format!("HTTP {status} {code}") } else { ja.to_string() }
}

pub fn encode(doc: &Value) -> Vec<String> {
    let raw = doc.to_string();
    let z = miniz_oxide::deflate::compress_to_vec(raw.as_bytes(), 6);
    let b = base64::engine::general_purpose::STANDARD.encode(z);
    let mut out = Vec::new();
    let mut rest = b.as_str();
    loop {
        let n = rest.len().min(CHUNK);
        out.push(rest[..n].to_string());
        rest = &rest[n..];
        if rest.is_empty() {
            break;
        }
    }
    out
}

pub fn decode(chunks: &[String]) -> Result<Value, String> {
    let b = base64::engine::general_purpose::STANDARD.decode(chunks.concat()).map_err(|e| e.to_string())?;
    let raw = miniz_oxide::inflate::decompress_to_vec_with_limit(&b, 64 * 1024 * 1024).map_err(|e| format!("{e:?}"))?;
    serde_json::from_slice(&raw).map_err(|e| e.to_string())
}

fn sv(s: &str) -> Value {
    json!({ "stringValue": s })
}
fn iv(n: i64) -> Value {
    json!({ "integerValue": n.to_string() })
}

/// 書き込みの前提
pub enum Pre<'a> {
    /// 前に読んだ head の updateTime と同じときだけ
    At(&'a str),
    /// まだ何も無いときだけ
    Missing,
    /// 前提なし(この端末の中身で上書きする)
    Any,
}

/// 書き込み1回ぶんの中身
pub fn commit_body(cfg: &FbConfig, uid: &str, doc: &Value, pre: Pre, w: &str, now_ms: i64) -> Value {
    let parts = encode(doc);
    let mut writes: Vec<Value> = parts
        .iter()
        .enumerate()
        .map(|(i, p)| json!({ "update": { "name": cfg.doc_name(uid, &format!("c{i}")), "fields": { "d": sv(p), "w": sv(w) } } }))
        .collect();
    let mut head = json!({ "update": { "name": cfg.doc_name(uid, "head"), "fields": { "chunks": iv(parts.len() as i64), "w": sv(w), "at": iv(now_ms) } } });
    match pre {
        Pre::At(t) => head["currentDocument"] = json!({ "updateTime": t }),
        Pre::Missing => head["currentDocument"] = json!({ "exists": false }),
        Pre::Any => {}
    }
    writes.push(head);
    json!({ "writes": writes })
}

/// 書き込みが通ったあとの head の updateTime(最後に書いたのが head)
pub fn commit_time(v: &Value) -> Option<String> {
    v["writeResults"].as_array()?.last()?["updateTime"].as_str().map(str::to_string)
}

/// head 文書から (分けた数, 書き込みの印)
pub fn head_info(head: &Value) -> Option<(usize, String)> {
    let f = &head["fields"];
    let n = f["chunks"]["integerValue"].as_str()?.parse().ok()?;
    Some((n, f["w"]["stringValue"].as_str()?.to_string()))
}

/// batchGet の応答から、head と各片をそろえて中身に戻す。Ok(None) は「まだ何も無い」
pub fn assemble(cfg: &FbConfig, uid: &str, rows: &Value) -> Result<Option<(String, Value)>, String> {
    let rows = rows.as_array().ok_or("unexpected response")?;
    let found = |id: &str| {
        let name = cfg.doc_name(uid, id);
        rows.iter().find(|r| r["found"]["name"] == name.as_str()).map(|r| &r["found"])
    };
    let Some(head) = found("head") else { return Ok(None) };
    let (n, w) = head_info(head).ok_or("head が読めません")?;
    let token = head["updateTime"].as_str().unwrap_or("").to_string();
    let mut parts = Vec::with_capacity(n);
    for i in 0..n {
        let c = found(&format!("c{i}")).ok_or("データの一部が見つかりません")?;
        if c["fields"]["w"]["stringValue"] != w.as_str() {
            return Err("書き込みの途中でした。もう一度読みます".into());
        }
        parts.push(c["fields"]["d"]["stringValue"].as_str().unwrap_or("").to_string());
    }
    decode(&parts).map(|v| Some((token, v)))
}

/// head と各片を一度に読む(同じ時点の中身がそろう)
pub fn batch_body(cfg: &FbConfig, uid: &str, n: usize) -> Value {
    let mut docs = vec![cfg.doc_name(uid, "head")];
    docs.extend((0..n).map(|i| cfg.doc_name(uid, &format!("c{i}"))));
    json!({ "documents": docs })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_through_firestore_shapes() {
        let cfg = FbConfig { api_key: "k".into(), project: "p".into(), emulator: String::new() };
        // 大きなリスト(圧縮しても複数の片に分かれる大きさ)
        let syms: Vec<String> = (0..300_000).map(|i| format!("SYM{:x}{}", i * 2654435761u64 % 1_000_003, i)).collect();
        let doc = json!({ "lists": [{ "name": "全部", "symbols": syms }], "theme": "Sumi" });
        let body = commit_body(&cfg, "u1", &doc, Pre::At("2026-01-01T00:00:00Z"), "w1", 1);
        let writes = body["writes"].as_array().unwrap();
        assert!(writes.len() >= 3, "分けて置く");
        assert_eq!(writes.last().unwrap()["currentDocument"]["updateTime"], "2026-01-01T00:00:00Z");
        // Firestore が返す形にして読み戻す
        let rows: Vec<Value> = writes
            .iter()
            .map(|w| {
                let mut f = w["update"].clone();
                f["updateTime"] = json!("T1");
                json!({ "found": f })
            })
            .collect();
        let (token, back) = assemble(&cfg, "u1", &Value::Array(rows.clone())).unwrap().unwrap();
        assert_eq!(token, "T1");
        assert_eq!(back, doc);
        // 片の印が食い違っていたら読まない
        let mut bad = rows.clone();
        bad[0]["found"]["fields"]["w"] = json!({ "stringValue": "old" });
        assert!(assemble(&cfg, "u1", &Value::Array(bad)).is_err());
        // まだ何も無い
        assert!(assemble(&cfg, "u1", &json!([{ "missing": cfg.doc_name("u1", "head") }])).unwrap().is_none());
        assert_eq!(cfg.doc_url("u1", "head"), "https://firestore.googleapis.com/v1/projects/p/databases/(default)/documents/users/u1/sumi/head");
        assert_eq!(commit_body(&cfg, "u1", &doc, Pre::Missing, "w", 1)["writes"].as_array().unwrap().last().unwrap()["currentDocument"], json!({ "exists": false }));
    }
}
