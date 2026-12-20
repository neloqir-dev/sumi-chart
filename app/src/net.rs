//! 端末間の同期(sumi-serve の /state)と、AI(Claude API)への問い合わせ。
//! どちらも結果はあとから届くので、受け口にためておいて毎フレーム取り出す。

use serde_json::{json, Value};
use std::sync::mpsc::{channel, Receiver, Sender};
use crate::cloud::{self, FbConfig, Pre, Session};
use crate::supa::{self, SbConfig};

pub enum NetMsg {
    /// 同期データを受け取った: (版の印, 中身)。Ok(None) は置き場にまだ何もない
    /// 先頭は頼んだときの世代。同期先を変えたあとに届いた、前の同期先の返事を捨てるために使う
    Pulled(u64, Result<Option<(String, Value)>, String>),
    /// 送れた(新しい版の印)・ほかの端末が先に書いていた・失敗
    Pushed(u64, Result<String, PushErr>),
    /// ログインした・トークンを取り直した。先頭は同期先の種類(1 = Firebase、2 = Supabase)
    Auth(u8, Result<Session, String>),
    /// ログインが切れていて、トークンを取り直せない(もう一度ログインしてもらう)
    AuthLost(u8, String),
    /// アラートの通知先に送った結果
    Hook(Result<(), String>),
    /// ブラウザ版: 配っている場所に置かれた Firebase の設定(firebase-config.json)
    #[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
    FbConfig(Option<FbConfig>),
    Ai(Result<Value, String>),
    /// MT5 の銘柄一覧と、MT5 側のプログラムが動いているか
    Mt5(Result<Value, String>),
    /// MT5 の一括取り寄せの進み具合。bool は「始める・止めるなどを頼んだ返事か」
    Bulk(Result<Value, String>, bool),
}

pub enum PushErr {
    /// 前に読んだあとで、ほかの端末が書いていた(読み直してマージする)
    Conflict,
    Other(String),
}

/// 同期の置き場
#[derive(Clone)]
pub enum Target {
    /// 自分で動かす sumi-serve
    Serve { url: String, key: String },
    /// Firebase(Firestore)
    Fire { cfg: FbConfig, session: Session },
    /// Supabase(Postgres の表)
    Supa { cfg: SbConfig, session: Session },
}

/// 印だけ、または書いた行が返ってきたか
fn supa_body(r: &ehttp::Response) -> Value {
    serde_json::from_slice(&r.bytes).unwrap_or(Value::Null)
}

pub struct Net {
    tx: Sender<NetMsg>,
    pub rx: Receiver<NetMsg>,
    ctx: egui::Context,
    /// 同期先の世代。変えるたびに増やす
    pub sync_gen: u64,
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

/// Firestore の誤り(権限・ログイン切れを読める文に)
fn fire_fail(res: &ehttp::Response) -> String {
    match res.status {
        401 => crate::t("ログインが切れました", "Signed out").into(),
        403 => crate::t("権限がありません(Firestore のルールを確かめてください)", "Permission denied (check Firestore rules)").into(),
        _ => fail(res),
    }
}

fn fail(res: &ehttp::Response) -> String {
    let text = res.text().unwrap_or("").trim_start();
    // 別のサーバーの案内ページ(HTML)をそのまま出しても読めない
    if text.starts_with('<') {
        return format!("HTTP {} {}", res.status, crate::t("(sumi-serve ではないサーバーから返事が来ました。同期の「サーバー」の欄を確かめてください)", "(the reply is not from sumi-serve; check the server address under Settings → Sync)"));
    }
    let body = text.chars().take(200).collect::<String>();
    format!("HTTP {} {}", res.status, body)
}

impl Net {
    pub fn new(ctx: egui::Context) -> Self {
        let (tx, rx) = channel();
        Net { tx, rx, ctx, sync_gen: 0 }
    }

    fn fetch(&self, req: ehttp::Request, map: impl FnOnce(Result<ehttp::Response, String>) -> NetMsg + Send + 'static) {
        let (tx, ctx) = (self.tx.clone(), self.ctx.clone());
        ehttp::fetch(req, move |res| {
            let _ = tx.send(map(res));
            ctx.request_repaint();
        });
    }

    /// 同期データを読む
    pub fn pull(&self, target: &Target) {
        let gen = self.sync_gen;
        match target.clone() {
            Target::Serve { url, key } => {
                let mut req = ehttp::Request::get(state_url(&url));
                if !key.is_empty() {
                    req.headers.insert("X-Sumi-Key", key);
                }
                self.fetch(req, move |res| {
                    NetMsg::Pulled(gen, match res {
                        Err(e) => Err(e),
                        Ok(r) if r.status == 404 => Ok(None),
                        Ok(r) if !r.ok => Err(fail(&r)),
                        Ok(r) => serde_json::from_slice::<Value>(&r.bytes)
                            .map_err(|e| e.to_string())
                            .map(|env| Some((env["saved_at"].as_i64().unwrap_or(0).to_string(), env["data"].clone()))),
                    })
                });
            }
            Target::Fire { cfg, session } => {
                // まず head だけ見て、分けた数がわかったら head と各片を同じ時点でまとめて読む
                let mut req = ehttp::Request::get(cfg.doc_url(&session.uid, "head"));
                req.headers.insert("Authorization", format!("Bearer {}", session.id_token));
                let (tx, ctx) = (self.tx.clone(), self.ctx.clone());
                ehttp::fetch(req, move |res| {
                    let n = match res {
                        Err(e) => Err(e),
                        Ok(r) if r.status == 404 => Ok(None),
                        Ok(r) if !r.ok => Err(fire_fail(&r)),
                        Ok(r) => serde_json::from_slice::<Value>(&r.bytes).ok().and_then(|h| cloud::head_info(&h)).map(|(n, _)| Some(n)).ok_or_else(|| "head が読めません".to_string()),
                    };
                    match n {
                        Ok(Some(n)) => {
                            let body = cloud::batch_body(&cfg, &session.uid, n).to_string().into_bytes();
                            let mut req = ehttp::Request::post(cfg.batch_get_url(), body);
                            req.headers.insert("Content-Type", "application/json");
                            req.headers.insert("Authorization", format!("Bearer {}", session.id_token));
                            let ctx2 = ctx.clone();
                            ehttp::fetch(req, move |res| {
                                let out = match res {
                                    Err(e) => Err(e),
                                    Ok(r) if !r.ok => Err(fire_fail(&r)),
                                    Ok(r) => serde_json::from_slice::<Value>(&r.bytes).map_err(|e| e.to_string()).and_then(|rows| cloud::assemble(&cfg, &session.uid, &rows)),
                                };
                                let _ = tx.send(NetMsg::Pulled(gen, out));
                                ctx2.request_repaint();
                            });
                        }
                        other => {
                            let _ = tx.send(NetMsg::Pulled(gen, other.map(|_| None)));
                            ctx.request_repaint();
                        }
                    }
                });
            }
            Target::Supa { cfg, session } => {
                let mut req = ehttp::Request::get(cfg.read_url(&session.uid));
                cfg.headers(&mut req, Some(&session));
                self.fetch(req, move |res| {
                    NetMsg::Pulled(gen, match res {
                        Err(e) => Err(e),
                        Ok(r) if !r.ok => Err(supa::table_error(&supa_body(&r), r.status)),
                        Ok(r) => supa::read(&supa_body(&r)),
                    })
                });
            }
        }
    }

    /// 同期データを書く。expect は前に読んだ版の印(None は「まだ何も無いはず」)。force なら前提なしで上書き
    pub fn push(&self, target: &Target, expect: Option<&str>, force: bool, data: Value) {
        let gen = self.sync_gen;
        match target {
            Target::Serve { url, key } => {
                let saved_at = crate::now_ms().max(expect.and_then(|e| e.parse::<i64>().ok()).unwrap_or(0) + 1);
                let mut env = json!({ "saved_at": saved_at, "data": data });
                if !force {
                    env["base"] = expect.and_then(|e| e.parse::<i64>().ok()).map(Value::from).unwrap_or(Value::Null);
                }
                let mut req = ehttp::Request::post(state_url(url), env.to_string().into_bytes());
                req.headers.insert("Content-Type", "application/json");
                if !key.is_empty() {
                    req.headers.insert("X-Sumi-Key", key);
                }
                self.fetch(req, move |res| {
                    NetMsg::Pushed(gen, match res {
                        Err(e) => Err(PushErr::Other(e)),
                        Ok(r) if r.status == 409 => Err(PushErr::Conflict),
                        Ok(r) if !r.ok => Err(PushErr::Other(fail(&r))),
                        Ok(_) => Ok(saved_at.to_string()),
                    })
                });
            }
            Target::Fire { cfg, session } => {
                let pre = if force { Pre::Any } else { expect.map(Pre::At).unwrap_or(Pre::Missing) };
                let w = format!("{:016x}", crate::rand_u64());
                let body = cloud::commit_body(cfg, &session.uid, &data, pre, &w, crate::now_ms()).to_string().into_bytes();
                let mut req = ehttp::Request::post(cfg.commit_url(), body);
                req.headers.insert("Content-Type", "application/json");
                req.headers.insert("Authorization", format!("Bearer {}", session.id_token));
                self.fetch(req, move |res| {
                    NetMsg::Pushed(gen, match res {
                        Err(e) => Err(PushErr::Other(e)),
                        // 前提が崩れた(ほかの端末が先に書いた・もうある)
                        Ok(r) if r.status == 409 || (r.status == 400 && r.text().unwrap_or("").contains("FAILED_PRECONDITION")) => Err(PushErr::Conflict),
                        Ok(r) if !r.ok => Err(PushErr::Other(fire_fail(&r))),
                        Ok(r) => serde_json::from_slice::<Value>(&r.bytes).ok().and_then(|v| cloud::commit_time(&v)).ok_or_else(|| PushErr::Other("応答が読めません".into())),
                    })
                });
            }
            Target::Supa { cfg, session } => self.push_supa(cfg, session, expect, force, &data),
        }
    }

    /// Supabase の行を書く。前に読んだ印のままの行だけを書きかえる(無いはずなら足すだけ)
    fn push_supa(&self, cfg: &SbConfig, session: &Session, expect: Option<&str>, force: bool, data: &Value) {
        let gen = self.sync_gen;
        let rev = format!("{:016x}", crate::rand_u64());
        let body = supa::row(&session.uid, &rev, data).to_string().into_bytes();
        let (url, prefer, method) = match expect {
            _ if force => (cfg.insert_url(), "return=representation,resolution=merge-duplicates", ehttp::Method::POST),
            Some(old) => (cfg.update_url(&session.uid, old), "return=representation", ehttp::Method::PATCH),
            None => (cfg.insert_url(), "return=representation", ehttp::Method::POST),
        };
        let mut req = ehttp::Request::post(url, body);
        req.method = method;
        cfg.headers(&mut req, Some(session));
        req.headers.insert("Prefer", prefer);
        self.fetch(req, move |res| {
            NetMsg::Pushed(gen, match res {
                Err(e) => Err(PushErr::Other(e)),
                Ok(r) => {
                    let v = supa_body(&r);
                    match v.as_array() {
                        // 印の違う行は書きかわらず、空で返る
                        Some(rows) if r.ok && rows.is_empty() => Err(PushErr::Conflict),
                        Some(_) if r.ok => Ok(rev),
                        // もう行がある
                        _ if v["code"] == "23505" => Err(PushErr::Conflict),
                        _ => Err(PushErr::Other(supa::table_error(&v, r.status))),
                    }
                }
            })
        });
    }

    /// Supabase にログインする(signup なら新しく登録する)
    pub fn supa_sign_in(&self, cfg: &SbConfig, email: &str, password: &str, signup: bool) {
        let body = json!({ "email": email.trim(), "password": password }).to_string().into_bytes();
        let mut req = ehttp::Request::post(if signup { cfg.signup_url() } else { cfg.token_url("password") }, body);
        cfg.headers(&mut req, None);
        self.supa_auth(req);
    }

    pub fn supa_refresh(&self, cfg: &SbConfig, session: &Session) {
        let mut req = ehttp::Request::post(cfg.token_url("refresh_token"), json!({ "refresh_token": session.refresh_token }).to_string().into_bytes());
        cfg.headers(&mut req, None);
        self.supa_auth(req);
    }

    fn supa_auth(&self, req: ehttp::Request) {
        self.fetch(req, |res| {
            let r = match res {
                Err(e) => return NetMsg::Auth(2, Err(e)),
                Ok(r) => r,
            };
            let v = supa_body(&r);
            if !r.ok {
                let why = supa::auth_error(&v, r.status);
                return if supa::auth_lost(&v) { NetMsg::AuthLost(2, why) } else { NetMsg::Auth(2, Err(why)) };
            }
            // 登録できたが、確認メールを開くまでログインの印は来ない
            NetMsg::Auth(2, supa::session(&v, crate::now_ms()).ok_or_else(|| crate::t("確認メールを送りました。メールのリンクを開いてから、ログインしてください", "Check your email, open the link, then sign in").into()))
        });
    }

    /// Firebase にログインする(signup なら新しく登録する)
    pub fn sign_in(&self, cfg: &FbConfig, email: &str, password: &str, signup: bool) {
        let body = json!({ "email": email.trim(), "password": password, "returnSecureToken": true }).to_string().into_bytes();
        let mut req = ehttp::Request::post(cfg.auth_url(if signup { "signUp" } else { "signInWithPassword" }), body);
        req.headers.insert("Content-Type", "application/json");
        self.fetch(req, |res| {
            NetMsg::Auth(1, match res {
                Err(e) => Err(e),
                Ok(r) => {
                    let v: Value = serde_json::from_slice(&r.bytes).unwrap_or(Value::Null);
                    if r.ok { cloud::session_from_auth(&v, crate::now_ms()).ok_or_else(|| "応答が読めません".into()) } else { Err(cloud::auth_error(&v, r.status)) }
                }
            })
        });
    }

    /// 1時間で切れるトークンを取り直す
    pub fn refresh(&self, cfg: &FbConfig, session: &Session) {
        let body = format!("grant_type=refresh_token&refresh_token={}", session.refresh_token).into_bytes();
        let mut req = ehttp::Request::post(cfg.token_url(), body);
        req.headers.insert("Content-Type", "application/x-www-form-urlencoded");
        let old = session.clone();
        self.fetch(req, move |res| {
            if let Ok(r) = &res {
                let v: Value = serde_json::from_slice(&r.bytes).unwrap_or(Value::Null);
                if !r.ok && cloud::auth_lost(&v) {
                    return NetMsg::AuthLost(1, cloud::auth_error(&v, r.status));
                }
            }
            NetMsg::Auth(1, match res {
                Err(e) => Err(e),
                Ok(r) => {
                    let v: Value = serde_json::from_slice(&r.bytes).unwrap_or(Value::Null);
                    if r.ok { cloud::session_from_refresh(&old, &v, crate::now_ms()).ok_or_else(|| "応答が読めません".into()) } else { Err(cloud::auth_error(&v, r.status)) }
                }
            })
        });
    }

    /// ブラウザ版: 配っている場所の firebase-config.json を読む(無ければ None)
    #[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
    pub fn fb_config(&self) {
        self.fetch(ehttp::Request::get("firebase-config.json"), |res| {
            NetMsg::FbConfig(res.ok().filter(|r| r.ok).and_then(|r| serde_json::from_slice::<Value>(&r.bytes).ok()).and_then(|v| {
                let s = |k: &str| v[k].as_str().unwrap_or("").to_string();
                let c = FbConfig { api_key: s("apiKey"), project: s("projectId"), emulator: s("emulator") };
                c.ready().then_some(c)
            }))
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
        let asked = body.is_some();
        let mut req = match body {
            Some(b) => ehttp::Request::post(url, b.into_bytes()),
            None => ehttp::Request::get(url),
        };
        if !key.is_empty() {
            req.headers.insert("X-Sumi-Key", key);
        }
        self.fetch(req, move |res| {
            NetMsg::Bulk(match res {
                Err(e) => Err(e),
                Ok(r) if !r.ok => Err(fail(&r)),
                Ok(r) => serde_json::from_slice::<Value>(&r.bytes).map_err(|e| e.to_string()),
            }, asked)
        });
    }

    /// アラートが鳴ったことを、利用者が設定したURLへ知らせる
    pub fn hook(&self, url: &str, text: &str, body: Value) {
        let mut req = ehttp::Request::post(url.trim(), hook_body(url, text, body).to_string().into_bytes());
        req.headers.insert("Content-Type", "application/json");
        self.fetch(req, |res| {
            NetMsg::Hook(match res {
                Err(e) => Err(e),
                Ok(r) if !r.ok => Err(fail(&r)),
                Ok(_) => Ok(()),
            })
        });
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

/// 通知の中身。Discord は content、Slack は text を読む。ほかの相手には、値段なども付けて送る
fn hook_body(url: &str, text: &str, mut body: Value) -> Value {
    let host = url.trim().split("://").nth(1).unwrap_or("").split('/').next().unwrap_or("");
    if host.ends_with("discord.com") || host.ends_with("discordapp.com") {
        return json!({ "content": text });
    }
    if host == "hooks.slack.com" {
        return json!({ "text": text });
    }
    body["text"] = text.into();
    body["content"] = text.into();
    body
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
    fn webhook_bodies() {
        let b = || json!({"symbol": "X", "price": 1.0});
        assert_eq!(hook_body("https://discord.com/api/webhooks/1/a", "hi", b()), json!({"content": "hi"}));
        assert_eq!(hook_body(" https://hooks.slack.com/services/a", "hi", b()), json!({"text": "hi"}));
        assert_eq!(hook_body("https://my.example/x", "hi", b()), json!({"symbol": "X", "price": 1.0, "text": "hi", "content": "hi"}));
    }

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
