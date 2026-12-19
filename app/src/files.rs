//! 画像と CSV を、ファイルとして渡す(デスクトップ版はダウンロードフォルダ、ブラウザ版はブラウザのダウンロード)。

use egui::{Color32, ColorImage, Rect};

/// 画面の写しから area の所だけを切り出して PNG にする
pub fn png_of(img: &ColorImage, area: Rect, ppp: f32) -> Vec<u8> {
    let [w, h] = img.resolution();
    let px = |v: f32, max: usize| ((v * ppp).round().max(0.0) as usize).min(max);
    let (x0, x1, y0, y1) = (px(area.left(), w), px(area.right(), w), px(area.top(), h), px(area.bottom(), h));
    let rows = (y0..y1).map(|y| &img.pixels()[y * w + x0..y * w + x1.max(x0)]);
    png(x1.saturating_sub(x0), y1.saturating_sub(y0), rows)
}

fn png<'a>(w: usize, h: usize, rows: impl Iterator<Item = &'a [Color32]>) -> Vec<u8> {
    let mut raw = Vec::with_capacity(h * (1 + w * 3));
    for r in rows {
        raw.push(0); // この行は加工なし
        for c in r {
            raw.extend_from_slice(&[c.r(), c.g(), c.b()]);
        }
    }
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut chunk = |kind: &[u8; 4], data: &[u8]| {
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        let at = out.len();
        out.extend_from_slice(kind);
        out.extend_from_slice(data);
        let crc = crc32(&out[at..]);
        out.extend_from_slice(&crc.to_be_bytes());
    };
    let mut head = Vec::new();
    head.extend_from_slice(&(w as u32).to_be_bytes());
    head.extend_from_slice(&(h as u32).to_be_bytes());
    head.extend_from_slice(&[8, 2, 0, 0, 0]); // 8ビット・RGB
    chunk(b"IHDR", &head);
    chunk(b"IDAT", &miniz_oxide::deflate::compress_to_vec_zlib(&raw, 6));
    chunk(b"IEND", &[]);
    out
}

fn crc32(data: &[u8]) -> u32 {
    let mut c = !0u32;
    for b in data {
        c ^= *b as u32;
        for _ in 0..8 {
            c = if c & 1 == 1 { (c >> 1) ^ 0xEDB8_8320 } else { c >> 1 };
        }
    }
    !c
}

/// ファイル名に使えない文字を _ にする
pub fn clean_name(s: &str) -> String {
    s.chars().map(|c| if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') { c } else { '_' }).collect()
}

/// 保存して、どこに置いたかを返す。同じ名前があれば番号を付けて、前のものを消さない
#[cfg(not(target_arch = "wasm32"))]
pub fn save(name: &str, _mime: &str, data: &[u8]) -> Result<String, String> {
    let dir = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).map(|h| std::path::PathBuf::from(h).join("Downloads")).filter(|d| d.is_dir()).unwrap_or_else(|| std::path::PathBuf::from("."));
    let path = free_path(&dir, name);
    std::fs::write(&path, data).map_err(|e| e.to_string())?;
    Ok(path.display().to_string())
}

#[cfg(not(target_arch = "wasm32"))]
fn free_path(dir: &std::path::Path, name: &str) -> std::path::PathBuf {
    let (stem, ext) = name.rsplit_once('.').unwrap_or((name, ""));
    (1..).map(|k| dir.join(if k == 1 { name.to_string() } else { format!("{stem}-{k}.{ext}") })).find(|p| !p.exists()).unwrap()
}

#[cfg(target_arch = "wasm32")]
pub fn save(name: &str, mime: &str, data: &[u8]) -> Result<String, String> {
    use eframe::wasm_bindgen::JsCast as _;
    let go = || -> Result<(), eframe::wasm_bindgen::JsValue> {
        let parts = js_sys::Array::of1(&js_sys::Uint8Array::from(data));
        let opt = web_sys::BlobPropertyBag::new();
        opt.set_type(mime);
        let blob = web_sys::Blob::new_with_u8_array_sequence_and_options(&parts, &opt)?;
        let url = web_sys::Url::create_object_url_with_blob(&blob)?;
        let doc = web_sys::window().and_then(|w| w.document()).ok_or("no document")?;
        let a: web_sys::HtmlElement = doc.create_element("a")?.unchecked_into();
        a.set_attribute("href", &url)?;
        a.set_attribute("download", name)?;
        a.click();
        Ok(())
    };
    go().map(|_| name.to_string()).map_err(|e| format!("{e:?}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn png_is_well_formed() {
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
        let img = ColorImage::new([4, 3], (0..12).map(|i| Color32::from_rgb(i, 0, 0)).collect());
        let out = png_of(&img, Rect::from_min_max(egui::pos2(0.5, 0.5), egui::pos2(1.5, 1.5)), 2.0);
        assert_eq!(&out[..8], b"\x89PNG\r\n\x1a\n");
        assert_eq!((&out[16..20], &out[20..24]), (&[0u8, 0, 0, 2][..], &[0u8, 0, 0, 2][..]));
        let at = out.windows(4).position(|w| w == b"IDAT").unwrap();
        let n = u32::from_be_bytes(out[at - 4..at].try_into().unwrap()) as usize;
        let raw = miniz_oxide::inflate::decompress_to_vec_zlib(&out[at + 4..at + 4 + n]).unwrap();
        assert_eq!(raw, [0, 5, 0, 0, 6, 0, 0, 0, 9, 0, 0, 10, 0, 0]);
    }

    #[test]
    fn never_overwrites() {
        let dir = std::env::temp_dir().join(format!("sumi-files-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.csv"), b"x").unwrap();
        assert_eq!(free_path(&dir, "a.csv"), dir.join("a-2.csv"));
        assert_eq!(free_path(&dir, "b.csv"), dir.join("b.csv"));
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(clean_name("日経/BTC_1h.png"), "___BTC_1h.png");
    }
}
