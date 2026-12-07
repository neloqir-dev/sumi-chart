//! 端末間の同期(sumi-serve の /state)と、AI(Claude API)への問い合わせ。
//! どちらも結果はあとから届くので、受け口にためておいて毎フレーム取り出す。

use serde_json::{json, Value};
use std::sync::mpsc::{channel, Receiver, Sender};

pub enum NetMsg {
    /// 同期データを受け取った。Ok(None) はサーバーにまだ何もない
    Pulled(Result<Option<Value>, String>),
    Pushed(Result<i64, String>),
    Ai(Result<Value, String>),
    /// MT5 の銘柄一覧と、MT5 側のプログラムが動いているか
    Mt5(Result<Value, String>),
    /// MT5 の一括取り寄せの進み具合
    Bulk(Result<Value, String>),
}

pub struct Net {
    tx: Sender<NetMsg>,
    pub rx: Receiver<NetMsg>,
    ctx: egui::Context,
}

pub const AI_MODELS: [(&str, &str); 4] = [
    ("claude-opus-5-5", "Claude Opus 5.5"),
    ("claude-sonnet-5-5", "Claude Sonnet 5.5"),
    ("claude-haiku-5-5", "Claude Haiku 5.5"),
    ("claude-fable-5-2", "Claude Fable 5.2"),
];

fn state_url(base: &str) -> String {
    let b = base.trim().trim_end_matches('/');
    if b.is_empty() {
        // ブラウザ版は、開いているサーバー自身に置く
        if cfg!(target_arch = "wasm32") { "/state".into() } else { "http://127.0.0.1:4174/state".into() }
    } else {
        format!("{b}/state")
    }
}

fn fail(res: &ehttp::Response) -> String {
    let body = res.text().unwrap_or("").chars().take(200).collect::<String>();
    format!("HTTP {} {}", res.status, body)
}

impl Net {
    pub fn new(ctx: egui::Context) -> Self {
        let (tx, rx) = channel();
        Net { tx, rx, ctx }
    }

    fn fetch(&self, req: ehttp::Request, map: impl FnOnce(Result<ehttp::Response, String>) -> NetMsg + Send + 'static) {
        let (tx, ctx) = (self.tx.clone(), self.ctx.clone());
        ehttp::fetch(req, move |res| {
            let _ = tx.send(map(res));
            ctx.request_repaint();
        });
    }

    pub fn pull(&self, base: &str, key: &str) {
        let mut req = ehttp::Request::get(state_url(base));
        if !key.is_empty() {
            req.headers.insert("X-Sumi-Key", key);
        }
        self.fetch(req, |res| {
            NetMsg::Pulled(match res {
                Err(e) => Err(e),
                Ok(r) if r.status == 404 => Ok(None),
                Ok(r) if !r.ok => Err(fail(&r)),
                Ok(r) => serde_json::from_slice::<Value>(&r.bytes).map(Some).map_err(|e| e.to_string()),
            })
        });
    }

    pub fn push(&self, base: &str, key: &str, saved_at: i64, data: Value) {
        let body = json!({ "saved_at": saved_at, "data": data }).to_string().into_bytes();
        let mut req = ehttp::Request::post(state_url(base), body);
        req.headers.insert("Content-Type", "application/json");
        if !key.is_empty() {
            req.headers.insert("X-Sumi-Key", key);
        }
        self.fetch(req, move |res| {
            NetMsg::Pushed(match res {
                Err(e) => Err(e),
                Ok(r) if !r.ok => Err(fail(&r)),
                Ok(_) => Ok(saved_at),
            })
        });
    }

    pub fn mt5_symbols(&self, url: String, key: &str) {
        let mut req = ehttp::Request::get(url);
        if !key.is_empty() {
            req.headers.insert("X-Sumi-Key", key);
        }
        self.fetch(req, |res| {
            NetMsg::Mt5(match res {
                Err(e) => Err(e),
                Ok(r) if !r.ok => Err(fail(&r)),
                Ok(r) => serde_json::from_slice::<Value>(&r.bytes).map_err(|e| e.to_string()),
            })
        });
    }

    /// MT5 の一括取り寄せ。body が無ければ進み具合を聞くだけ、あれば(query 付きで)始める・止める
    pub fn mt5_bulk(&self, url: String, key: &str, body: Option<String>) {
        let mut req = match body {
            Some(b) => ehttp::Request::post(url, b.into_bytes()),
            None => ehttp::Request::get(url),
        };
        if !key.is_empty() {
            req.headers.insert("X-Sumi-Key", key);
        }
        self.fetch(req, |res| {
            NetMsg::Bulk(match res {
                Err(e) => Err(e),
                Ok(r) if !r.ok => Err(fail(&r)),
                Ok(r) => serde_json::from_slice::<Value>(&r.bytes).map_err(|e| e.to_string()),
            })
        });
    }

    /// アラートが鳴ったことを、利用者が設定したURLへ知らせる(結果は見ない)
    pub fn hook(&self, url: &str, body: Value) {
        let mut req = ehttp::Request::post(url.trim(), body.to_string().into_bytes());
        req.headers.insert("Content-Type", "application/json");
        ehttp::fetch(req, |_| {});
    }

    /// Claude API (Messages) に問い合わせる。鍵は利用者が設定に入れたものだけを使う
    pub fn ask(&self, api_key: &str, model: &str, system: &str, messages: &[Value]) {
        let mut body = json!({
            "model": model,
            "max_tokens": 16000,
            "system": system,
            "thinking": { "type": "adaptive" },
            "output_config": { "effort": "medium" },
            "messages": messages,
        });
        // 安全上の理由で応答を断られたとき、別のモデルで続ける(Haiku は対象外)
        let fallback = !model.contains("haiku");
        if fallback {
            body["fallbacks"] = json!("default");
        }
        let mut req = ehttp::Request::post("https://api.anthropic.com/v1/messages", body.to_string().into_bytes());
        req.headers.insert("Content-Type", "application/json");
        req.headers.insert("x-api-key", api_key.trim());
        req.headers.insert("anthropic-version", "2026-10-21");
        if fallback {
            req.headers.insert("anthropic-beta", "server-side-fallback-2026-07-01");
        }
        if cfg!(target_arch = "wasm32") {
            req.headers.insert("anthropic-dangerous-direct-browser-access", "true");
        }
        self.fetch(req, |res| {
            NetMsg::Ai(match res {
                Err(e) => Err(e),
                Ok(r) => {
                    let v: Value = serde_json::from_slice(&r.bytes).unwrap_or(Value::Null);
                    if r.ok {
                        Ok(v)
                    } else {
                        let msg = v["error"]["message"].as_str().map(str::to_string).unwrap_or_else(|| fail(&r));
                        Err(match r.status {
                            401 => format!("APIキーが正しくありません / invalid API key ({msg})"),
                            429 => format!("利用上限に達しました。少し待ってください / rate limited ({msg})"),
                            s if s >= 500 => format!("Claude 側の一時的な不調です / server error {s} ({msg})"),
                            s => format!("HTTP {s}: {msg}"),
                        })
                    }
                }
            })
        });
    }
}

/// 応答から、画面に出す文章を取り出す
pub fn reply_text(v: &Value) -> String {
    let mut out = String::new();
    for b in v["content"].as_array().map(|a| &a[..]).unwrap_or(&[]) {
        if b["type"] == "text" {
            out.push_str(b["text"].as_str().unwrap_or(""));
        }
    }
    match v["stop_reason"].as_str() {
        Some("refusal") => {
            let why = v["stop_details"]["explanation"].as_str().unwrap_or("");
            out.push_str(&format!("\n\n({} {why})", crate::t("この質問には答えられませんでした。", "The model declined this request.")));
        }
        Some("max_tokens") => out.push_str(crate::t("\n\n(長さの上限で途中までです)", "\n\n(cut off at the length limit)")),
        _ => {}
    }
    out.trim().to_string()
}

/// 文章の中の最初のコード部分(``` で囲まれたところ)
pub fn first_code_block(text: &str) -> Option<String> {
    let start = text.find("```")?;
    let rest = &text[start + 3..];
    let rest = &rest[rest.find('\n')? + 1..];
    let end = rest.find("```")?;
    let code = rest[..end].trim_end();
    (code.contains("indicator(") || code.contains("strategy(")).then(|| format!("{code}\n"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reply_and_code_block() {
        let v = json!({"stop_reason":"end_turn","content":[{"type":"thinking","thinking":""},{"type":"text","text":"こうです\n```pine\nindicator(\"x\")\nplot(close)\n```\n以上"}]});
        let t = reply_text(&v);
        assert!(t.starts_with("こうです"));
        assert_eq!(first_code_block(&t).unwrap(), "indicator(\"x\")\nplot(close)\n");
        assert!(first_code_block("```\nprint(1)\n```").is_none());
        assert_eq!(state_url("http://a:1/"), "http://a:1/state");
    }
}
