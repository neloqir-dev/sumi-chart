//! 同期データの暗号化。端末の中で暗号化してから送るので、置き場(sumi-serve・Firebase・Supabase)からは中身が読めない。
//!
//! 合言葉から Argon2id で鍵を作り、XChaCha20-Poly1305 で包む。端末に残すのは鍵だけで、合言葉そのものは残さない。
//! 合言葉も鍵も、置き場には送らない。忘れると、置き場のデータは開けない。

use argon2::{Algorithm, Argon2, Params, Version};
use base64::{engine::general_purpose::STANDARD as B64, Engine};
use chacha20poly1305::aead::{Aead, Payload};
use chacha20poly1305::{KeyInit, XChaCha20Poly1305, XNonce};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

/// 包み方の版。鍵の作り方の強さもここで決めうちにする
/// (置き場に書かれた強さを信じると、置き場を書きかえた人に弱くされる)
const VERSION: u64 = 1;
const MEM_KIB: u32 = 19 * 1024;
const PASSES: u32 = 2;
const AAD: &[u8] = b"sumi-sync-1";
/// 合言葉の最短の文字数
pub const MIN_PASS: usize = 8;

/// この端末が持つ鍵
#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Seal {
    salt: String,
    key: String,
    /// この鍵で包んだものを、置き場で見たか置いたことがある。
    /// そのあとで平文になっていたら、だれかが置きかえたか、ほかの端末で暗号化をやめたということ
    pub seen: bool,
}

// 鍵を記録に出さない
impl std::fmt::Debug for Seal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Seal(..)")
    }
}

#[derive(Debug, PartialEq)]
pub enum OpenErr {
    /// 別の合言葉で包まれている(塩が違う)
    OtherKey,
    /// 合言葉が違うか、中身が壊れている・書きかえられている
    Bad,
    /// 新しい版のアプリが包んだもの
    Newer,
}

fn random<const N: usize>() -> Result<[u8; N], String> {
    let mut b = [0u8; N];
    getrandom::getrandom(&mut b).map_err(|e| e.to_string())?;
    Ok(b)
}

/// 包まれているか
pub fn sealed(v: &Value) -> bool {
    v.get("sumi_enc").is_some()
}

impl Seal {
    fn derive(pass: &str, salt: &[u8]) -> Result<Seal, String> {
        let params = Params::new(MEM_KIB, PASSES, 1, Some(32)).map_err(|e| e.to_string())?;
        let mut key = [0u8; 32];
        Argon2::new(Algorithm::Argon2id, Version::V0x13, params).hash_password_into(pass.trim().as_bytes(), salt, &mut key).map_err(|e| e.to_string())?;
        Ok(Seal { salt: B64.encode(salt), key: B64.encode(key), seen: false })
    }

    /// 新しい合言葉で始める
    pub fn create(pass: &str) -> Result<Seal, String> {
        Self::derive(pass, &random::<16>()?)
    }

    /// 置き場にある包みに合わせて、合言葉から鍵を作る(合っているかは open で確かめる)
    pub fn for_remote(pass: &str, v: &Value) -> Result<Seal, String> {
        let salt = v["salt"].as_str().and_then(|s| B64.decode(s).ok()).filter(|s| s.len() == 16).ok_or("salt")?;
        Self::derive(pass, &salt)
    }

    fn cipher(&self) -> Option<XChaCha20Poly1305> {
        XChaCha20Poly1305::new_from_slice(&B64.decode(&self.key).ok()?).ok()
    }

    pub fn wrap(&self, doc: &Value) -> Result<Value, String> {
        let nonce = random::<24>()?;
        let raw = miniz_oxide::deflate::compress_to_vec(doc.to_string().as_bytes(), 6);
        let data = self.cipher().ok_or("key")?.encrypt(XNonce::from_slice(&nonce), Payload { msg: &raw, aad: AAD }).map_err(|e| e.to_string())?;
        Ok(json!({
            "sumi_enc": VERSION, "salt": self.salt, "nonce": B64.encode(nonce), "data": B64.encode(data),
            // 暗号化を知らない前の版のアプリが、空の設定と取り違えて上書きしないよう、読めない形の項目を置く
            "panes": "encrypted", "lists": "encrypted", "drawings": "encrypted", "scripts": "encrypted", "tz_min": "encrypted", "layout": "encrypted",
        }))
    }

    pub fn open(&self, v: &Value) -> Result<Value, OpenErr> {
        if v["sumi_enc"].as_u64() != Some(VERSION) {
            return Err(OpenErr::Newer);
        }
        if v["salt"].as_str() != Some(self.salt.as_str()) {
            return Err(OpenErr::OtherKey);
        }
        let part = |k: &str| v[k].as_str().and_then(|s| B64.decode(s).ok()).ok_or(OpenErr::Bad);
        let (nonce, data) = (part("nonce")?, part("data")?);
        if nonce.len() != 24 {
            return Err(OpenErr::Bad);
        }
        let raw = self.cipher().ok_or(OpenErr::Bad)?.decrypt(XNonce::from_slice(&nonce), Payload { msg: &data, aad: AAD }).map_err(|_| OpenErr::Bad)?;
        let raw = miniz_oxide::inflate::decompress_to_vec_with_limit(&raw, 64 * 1024 * 1024).map_err(|_| OpenErr::Bad)?;
        serde_json::from_slice(&raw).map_err(|_| OpenErr::Bad)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_right_passphrase_opens() {
        let doc = json!({ "lists": [{ "name": "日本株", "symbols": ["7203.T"] }], "theme": "Sumi" });
        let a = Seal::create("ひみつの合言葉です").unwrap();
        let box1 = a.wrap(&doc).unwrap();
        assert!(sealed(&box1) && !sealed(&doc));
        // 中身も鍵も、外から見えるところに出ない
        let text = box1.to_string();
        assert!(!text.contains("7203") && !text.contains("日本株") && !text.contains(&a.key));
        assert_eq!(a.open(&box1).unwrap(), doc);
        // 同じ中身でも、包むたびに違う形になる
        assert_ne!(a.wrap(&doc).unwrap()["data"], box1["data"]);
        // もう1台: 同じ合言葉なら開き、違えば開かない
        let b = Seal::for_remote(" ひみつの合言葉です ", &box1).unwrap();
        assert_eq!(b.open(&box1).unwrap(), doc);
        assert_eq!(Seal::for_remote("ちがう合言葉です", &box1).unwrap().open(&box1), Err(OpenErr::Bad));
        assert_eq!(Seal::create("ひみつの合言葉です").unwrap().open(&box1), Err(OpenErr::OtherKey));
        // 1文字でも書きかえたら開かない
        let mut bad = box1.clone();
        let mut raw = B64.decode(bad["data"].as_str().unwrap()).unwrap();
        raw[3] ^= 1;
        bad["data"] = json!(B64.encode(raw));
        assert_eq!(a.open(&bad), Err(OpenErr::Bad));
        let mut newer = box1.clone();
        newer["sumi_enc"] = json!(2);
        assert_eq!(a.open(&newer), Err(OpenErr::Newer));
        assert!(!format!("{a:?}").contains(&a.key));
    }
}
