//! Supabase(Auth と Postgres)に同期データを置く。どちらも REST で呼ぶ。
//!
//! 置き場は表 `sumi_sync` の、1人1行(作り方は supabase/sumi_sync.sql)。行のきまり(RLS)で、本人しか読み書きできない。
//! 中身は Firebase と同じく、JSON を圧縮して base64 にしたもの。
//! 行には書くたびに変わる印(rev)を付け、前に読んだ印のままのときだけ書きかえる。

use crate::cloud::{self, Session};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SbConfig {
    /// プロジェクトの URL(https://xxxx.supabase.co)
    pub url: String,
    /// 公開してよいキー(publishable / anon)。権限は行のきまりで守る
    pub key: String,
}

/// 入れてはいけない、何でもできるキー(secret / service_role)か
pub fn is_secret_key(key: &str) -> bool {
    use base64::Engine;
    let k = key.trim();
    if k.starts_with("sb_secret_") {
        return true;
    }
    // 古い形のキーは JWT。真ん中に役割が書いてある
    let body = k.split('.').nth(1).and_then(|b| base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(b.trim_end_matches('=')).ok());
    body.and_then(|b| serde_json::from_slice::<Value>(&b).ok()).is_some_and(|v| v["role"] == "service_role")
}

impl SbConfig {
    fn base(&self) -> &str {
        self.url.trim().trim_end_matches('/')
    }
    /// 使える設定か。パスワードを送るので、https か、この PC の中だけ
    pub fn ready(&self) -> bool {
        let u = self.base();
        let safe = u.strip_prefix("https://").is_some_and(|h| !h.is_empty()) || crate::local_url(u);
        safe && !self.key.trim().is_empty() && !is_secret_key(&self.key)
    }
    pub fn token_url(&self, grant: &str) -> String {
        format!("{}/auth/v1/token?grant_type={grant}", self.base())
    }
    pub fn signup_url(&self) -> String {
        format!("{}/auth/v1/signup", self.base())
    }
    pub fn read_url(&self, uid: &str) -> String {
        format!("{}/rest/v1/sumi_sync?user_id=eq.{}&select=rev,data", self.base(), plain(uid))
    }
    /// 前に読んだ印のままの行だけ
    pub fn update_url(&self, uid: &str, rev: &str) -> String {
        format!("{}/rest/v1/sumi_sync?user_id=eq.{}&rev=eq.{}&select=rev", self.base(), plain(uid), plain(rev))
    }
    pub fn insert_url(&self) -> String {
        format!("{}/rest/v1/sumi_sync?on_conflict=user_id&select=rev", self.base())
    }
    /// 登録やログイン前は session なし
    pub fn headers(&self, req: &mut ehttp::Request, session: Option<&Session>) {
        // 初めから入っている Content-Type と重ならないよう、作り直す
        req.headers = ehttp::Headers::new(&[("Accept", "application/json"), ("Content-Type", "application/json"), ("apikey", self.key.trim())]);
        if let Some(s) = session {
            req.headers.insert("Authorization", format!("Bearer {}", s.id_token));
        }
    }
}

/// URL の条件に入れてよい文字だけ(番号と印は、英数字とハイフンだけでできている)
fn plain(s: &str) -> String {
    s.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-').collect()
}

/// ログイン・登録・取り直しの応答からセッションを作る
pub fn session(v: &Value, now_ms: i64) -> Option<Session> {
    let s = |k: &str| v[k].as_str().map(str::to_string);
    let user = &v["user"];
    Some(Session {
        uid: user["id"].as_str()?.to_string(),
        email: user["email"].as_str().unwrap_or("").to_string(),
        id_token: s("access_token")?,
        refresh_token: s("refresh_token")?,
        exp_ms: now_ms + v["expires_in"].as_i64().unwrap_or(3600) * 1000,
    })
}

fn code(v: &Value) -> &str {
    v["error_code"].as_str().or(v["error"].as_str()).unwrap_or("")
}

/// もう一度ログインしてもらわないと直らない誤りか
pub fn auth_lost(v: &Value) -> bool {
    matches!(code(v), "refresh_token_not_found" | "refresh_token_already_used" | "session_not_found" | "session_expired" | "user_not_found" | "user_banned")
        // 形の違う取り直しの印(中身が欠けたときなど)
        || (code(v) == "validation_failed" && v["msg"].as_str().is_some_and(|m| m.contains("Refresh token")))
}

pub fn auth_error(v: &Value, status: u16) -> String {
    let ja = match code(v) {
        "validation_failed" if auth_lost(v) => "ログインが切れました。もう一度ログインしてください",
        "invalid_credentials" => "メールアドレスかパスワードが違います",
        "email_not_confirmed" => "確認メールのリンクを開いてから、ログインしてください",
        "user_already_exists" | "email_exists" => "このメールアドレスはもう登録されています。ログインしてください",
        "weak_password" => "パスワードが短いか、簡単すぎます",
        "validation_failed" | "email_address_invalid" => "メールアドレスの形が正しくありません",
        "signup_disabled" => "Supabase で新しい登録が止められています",
        "email_provider_disabled" => "Supabase でメールのログインが有効になっていません",
        "over_request_rate_limit" | "over_email_send_rate_limit" => "試した回数が多すぎます。しばらく待ってください",
        "user_banned" => "このアカウントは止められています",
        _ if auth_lost(v) => "ログインが切れました。もう一度ログインしてください",
        _ if status == 401 => "キーが正しくありません",
        _ => "",
    };
    let msg = v["msg"].as_str().or(v["message"].as_str()).unwrap_or("");
    if ja.is_empty() || !crate::is_ja() { format!("HTTP {status} {} {msg}", code(v)) } else { ja.to_string() }
}

/// 表の読み書きの誤り
pub fn table_error(v: &Value, status: u16) -> String {
    match (status, v["code"].as_str().unwrap_or("")) {
        (_, "PGRST301" | "PGRST302" | "PGRST303") => crate::t("ログインが切れました", "Signed out").into(),
        (_, "PGRST205" | "42P01") => crate::t("表 sumi_sync がありません。supabase/sumi_sync.sql を Supabase の SQL Editor で実行してください", "Table sumi_sync is missing; run supabase/sumi_sync.sql in the Supabase SQL editor").into(),
        (_, "42501") => crate::t("権限がありません(supabase/sumi_sync.sql をもう一度実行してください)", "Permission denied (run supabase/sumi_sync.sql again)").into(),
        (_, "23514") => crate::t("同期データが大きすぎます", "The synced data is too large").into(),
        (401, _) => crate::t("ログインが切れました", "Signed out").into(),
        (_, c) => format!("HTTP {status} {c} {}", v["message"].as_str().unwrap_or("")),
    }
}

pub fn row(uid: &str, rev: &str, doc: &Value) -> Value {
    json!({ "user_id": uid, "rev": rev, "data": cloud::encode(doc).concat() })
}

/// 読んだ行から (印, 中身)。行がなければ None
pub fn read(v: &Value) -> Result<Option<(String, Value)>, String> {
    let rows = v.as_array().ok_or("unexpected response")?;
    let Some(r) = rows.first() else { return Ok(None) };
    let (Some(rev), Some(data)) = (r["rev"].as_str(), r["data"].as_str()) else { return Err("unexpected response".into()) };
    cloud::decode(&[data.to_string()]).map(|d| Some((rev.to_string(), d)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_and_shapes() {
        let c = |u: &str, k: &str| SbConfig { url: u.into(), key: k.into() };
        assert!(c("https://abc.supabase.co/", "sb_publishable_x").ready() && c("http://127.0.0.1:54321", "k").ready());
        assert!(!c("http://abc.example", "k").ready() && !c("http://127.0.0.1.evil.example", "k").ready() && !c("https://", "k").ready());
        assert!(!c("https://abc.supabase.co", "sb_secret_x").ready());
        // {"role":"service_role"} / {"role":"anon"} を真ん中に入れた形
        assert!(is_secret_key("h.eyJyb2xlIjoic2VydmljZV9yb2xlIn0.s") && !is_secret_key("h.eyJyb2xlIjoiYW5vbiJ9.s"));
        assert_eq!(c("https://a.b/", "k").update_url("u-1", "x&y=1"), "https://a.b/rest/v1/sumi_sync?user_id=eq.u-1&rev=eq.xy1&select=rev");
        let doc = json!({ "theme": "墨" });
        assert_eq!(read(&json!([row("u", "r1", &doc)])).unwrap(), Some(("r1".into(), doc)));
        assert_eq!(read(&json!([])).unwrap(), None);
        assert!(read(&json!({ "message": "x" })).is_err());
        // 確認メール待ちの登録は、印がまだ来ない
        assert!(session(&json!({ "id": "u", "email": "a@b" }), 0).is_none());
        let s = session(&json!({ "access_token": "a", "refresh_token": "r", "expires_in": 60, "user": { "id": "u", "email": "a@b" } }), 1000).unwrap();
        assert_eq!((s.uid.as_str(), s.exp_ms), ("u", 61_000));
        assert!(auth_lost(&json!({ "error_code": "refresh_token_not_found" })) && !auth_lost(&json!({ "error_code": "over_request_rate_limit" })));
        assert!(auth_lost(&json!({ "error_code": "validation_failed", "msg": "Refresh token is not valid" })) && !auth_lost(&json!({ "error_code": "validation_failed", "msg": "x" })));
    }
}
