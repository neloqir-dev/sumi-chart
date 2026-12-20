//! アプリ全体: ツールバー、描画ツール、銘柄リスト、チャートの分割表示、各種の設定窓。

mod looks;
mod lot;
mod tools;

use crate::chart::{Cx, Pane};
use crate::net::{self, Net, NetMsg};
use serde_json::{json, Value};
use crate::data::{self, Hub, Tf};
use crate::model::*;
use crate::seal::{OpenErr, Seal};
use crate::t;
use crate::theme::{ink, Theme, ThemeKind, LINE_MIN};
use egui::{pos2, vec2, Align2, Color32, Pos2, Rect, Sense, Stroke, StrokeKind, Ui};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use sumi_core::indicators::{self, PALETTE};
use sumi_core::script::{Script, EXAMPLES};

/// (列, 行)
const LAYOUTS: [(usize, usize); 8] = [(1, 1), (2, 1), (1, 2), (3, 1), (2, 2), (3, 2), (4, 2), (3, 3)];

#[derive(Serialize, Deserialize)]
#[serde(default)]
struct Saved {
    panes: Vec<PaneCfg>,
    /// 別ウィンドウに出したチャート(端末ごと。次に起動したときも開き直す)
    pops: Vec<PaneCfg>,
    layout: usize,
    active: usize,
    watch: Vec<String>,
    drawings: HashMap<String, Vec<Drawing>>,
    alerts: Vec<Alert>,
    scripts: Vec<ScriptDoc>,
    theme: ThemeKind,
    jp_candles: bool,
    tz_min: i32,
    magnet: bool,
    sync_symbol: bool,
    sync_tf: bool,
    sync_cross: bool,
    show_side: bool,
    yahoo_proxy: String,
    draw_color: [u8; 4],
    /// 道具ごとに「次からもこの設定で描く」にした見た目
    presets: Presets,
    /// お気に入りの道具(この順に並び、1〜9 のキーで選べる)
    favs: Vec<Tool>,
    /// お気に入りバーを出すか(None なら、スマホの大きさのときだけ隠す)・置き場所(空いている幅と高さに対する割合)。端末ごと
    fav_bar: Option<bool>,
    fav_pos: Option<[f32; 2]>,
    next_uid: u64,
    english: bool,
    /// 銘柄リスト(複数持てる)
    lists: Vec<WatchList>,
    list_sel: usize,
    /// すべての画面で共通の指標
    global_inds: Vec<IndCfg>,
    add_global: bool,
    /// 分割したときの列の幅・行の高さの比
    col_w: Vec<f32>,
    row_h: Vec<f32>,
    custom_candles: bool,
    up_rgb: [u8; 3],
    down_rgb: [u8; 3],
    bg_custom: bool,
    bg_rgb: [u8; 3],
    /// 入力した銘柄が MT5 にあれば、MT5 から取る(既定でオン)
    mt5_pref: bool,
    sync_url: String,
    sync_key: String,
    /// 自動同期を止めている(既定は自動で同期する)
    sync_manual_only: bool,
    /// 前に同期したときの版の印(sumi-serve は保存時刻、Firebase は更新時刻)
    sync_token: String,
    /// 前に同期したときの中身(JSON)。三方向マージの土台
    sync_base: String,
    sync_hash: u64,
    /// 同期先: 0 = sumi-serve、1 = Firebase、2 = Supabase
    sync_backend: u8,
    fb: crate::cloud::FbConfig,
    fb_session: Option<crate::cloud::Session>,
    sb: crate::supa::SbConfig,
    sb_session: Option<crate::cloud::Session>,
    /// 同期データを暗号化する鍵。なければ、暗号化せずに送る
    sync_seal: Option<Seal>,
    ai_key: String,
    ai_model: String,
    templates: Vec<IndTemplate>,
    keep_tool: bool,
    lock_draw: bool,
    hide_draw: bool,
    hide_legend: bool,
    alert_webhook: String,
    /// sync_base がどのアカウントのものか。ログインし直しても同じ人なら、前の続きから同期する
    sync_uid: String,
    /// 初めての同期・手動の受け取りで置きかわる前の、この端末の中身(1回分だけ)
    sync_backup: String,
    /// ロット計算の口座の設定。残高が入るので、同期では送らない
    lot: lot::LotCfg,
}

/// 暗号化のせいで同期を止めているわけ。止めている間は、置き場に何も書かない
#[derive(Clone, Copy, PartialEq, Debug)]
enum Lock {
    No,
    /// 置き場の中身を開ける鍵がない
    NeedPass,
    /// 暗号化していたはずの置き場が、平文になっている
    Plain,
    /// 開けない(中身が壊れているか、アプリが古い)
    Broken,
}

/// 指標の設定で、別ウィンドウの画面を指すときに足す番号
const POP: usize = 1000;

/// 端末ごとに持つ項目。同期では送らないし、受け取っても上書きしない
const LOCAL_KEYS: [&str; 25] = ["sb", "sb_session", "sync_seal", "lot", "fav_bar", "fav_pos", "sync_uid", "sync_backup", "pops", "alert_webhook", "sync_url", "sync_key", "sync_manual_only", "sync_token", "sync_base", "sync_hash", "sync_backend", "fb", "fb_session", "ai_key", "yahoo_proxy", "show_side", "watch", "active", "sync_rev"];

/// 新しい番号。ほかの端末と同期しても重ならないよう、時刻と乱数から作る
fn fresh_uid(next: &mut u64) -> u64 {
    // 2^53 を超えないので、JSON にしてもずれない
    let t = (crate::now_ms().max(0) as u64) * 1000 + crate::rand_u64() % 1000;
    *next = (*next + 1).max(t);
    *next
}

/// 番号の無い描画・アラート(以前の版のもの)に番号を付ける
fn fill_ids(s: &mut Saved) {
    if s.drawings.values().flatten().all(|d| d.id > 0) && s.alerts.iter().all(|a| a.id > 0) {
        return;
    }
    let mut v = json!({ "drawings": s.drawings, "alerts": s.alerts });
    crate::merge::fill_ids(&mut v);
    if let (Ok(d), Ok(a)) = (serde_json::from_value(v["drawings"].take()), serde_json::from_value(v["alerts"].take())) {
        (s.drawings, s.alerts) = (d, a);
    }
}

/// 同期の知らせに付ける今の時刻
fn now_label(tz_min: i32) -> String {
    sumi_core::timefmt::fmt_full(crate::now_ms(), tz_min)
}

fn hash_str(s: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    s.hash(&mut h);
    h.finish()
}

impl Default for Saved {
    fn default() -> Self {
        let ind = |uid: u64, id: &str, params: &[f64]| IndCfg::new(uid, IndKind::Builtin(id.into()), params.to_vec());
        let list = |name: &str, syms: &[&str]| WatchList { name: name.into(), symbols: syms.iter().map(|s| s.to_string()).collect() };
        Saved {
            panes: vec![PaneCfg {
                symbol: "BINANCE:BTCUSDT".into(),
                tf: Tf::H1,
                kind: ChartKind::Candle,
                log: false,
                compare: Vec::new(),
                vp: false,
                inds: vec![ind(1, "ema", &[20.0, 0.0]), ind(2, "sma", &[75.0, 0.0]), ind(3, "volume", &[20.0]), ind(4, "rsi", &[14.0, 0.0])],
            }],
            layout: 0,
            active: 0,
            watch: Vec::new(),
            lists: vec![
                list("メイン", &["BINANCE:BTCUSDT", "BINANCE:ETHUSDT", "BINANCE:SOLUSDT", "YAHOO:USDJPY=X", "YAHOO:EURUSD=X", "YAHOO:^N225", "YAHOO:7203.T", "YAHOO:^GSPC", "YAHOO:AAPL", "YAHOO:NVDA"]),
                list("FX", &["YAHOO:USDJPY=X", "YAHOO:EURJPY=X", "YAHOO:GBPJPY=X", "YAHOO:AUDJPY=X", "YAHOO:EURUSD=X", "YAHOO:GBPUSD=X"]),
                list("日本株", &["YAHOO:^N225", "YAHOO:7203.T", "YAHOO:6758.T", "YAHOO:9984.T", "YAHOO:8306.T", "YAHOO:6861.T"]),
            ],
            list_sel: 0,
            global_inds: Vec::new(),
            add_global: false,
            col_w: Vec::new(),
            row_h: Vec::new(),
            custom_candles: false,
            up_rgb: [226, 88, 62],
            down_rgb: [74, 134, 197],
            bg_custom: false,
            bg_rgb: [21, 19, 17],
            mt5_pref: true,
            sync_url: String::new(),
            sync_key: String::new(),
            sync_manual_only: false,
            sync_token: String::new(),
            sync_base: String::new(),
            sync_hash: 0,
            sync_backend: 0,
            fb: Default::default(),
            fb_session: None,
            sb: Default::default(),
            sb_session: None,
            sync_seal: None,
            ai_key: String::new(),
            ai_model: net::AI_MODELS[0].0.to_string(),
            templates: Vec::new(),
            keep_tool: false,
            lock_draw: false,
            hide_draw: false,
            hide_legend: false,
            alert_webhook: String::new(),
            sync_uid: String::new(),
            sync_backup: String::new(),
            lot: Default::default(),
            drawings: HashMap::new(),
            pops: Vec::new(),
            alerts: Vec::new(),
            scripts: EXAMPLES.iter().map(|(n, s)| ScriptDoc { name: n.to_string(), src: s.to_string() }).collect(),
            theme: ThemeKind::Sumi,
            jp_candles: true,
            tz_min: 540,
            magnet: true,
            sync_symbol: false,
            sync_tf: false,
            sync_cross: true,
            show_side: true,
            yahoo_proxy: String::new(),
            draw_color: PALETTE[0],
            presets: Presets::new(),
            favs: vec![Tool::Trend, Tool::HLine, Tool::Rect, Tool::Fib],
            fav_bar: None,
            fav_pos: None,
            next_uid: 100,
            english: false,
        }
    }
}

/// 上のバーの項目
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Bar { QuickTf, Tf, Kind, Inds, Scripts, Compare, Replay, Range, Save, Undo, Layout, Settings, Screener, Lot, Mt5, Tester, Ai, List, Theme }

impl Bar {
    /// 狭いときに残す順
    const ORDER: [Bar; 19] = [Bar::Tf, Bar::List, Bar::Inds, Bar::Kind, Bar::Undo, Bar::QuickTf, Bar::Layout, Bar::Settings, Bar::Range, Bar::Compare, Bar::Replay, Bar::Save, Bar::Scripts, Bar::Lot, Bar::Ai, Bar::Tester, Bar::Screener, Bar::Mt5, Bar::Theme];
    const LEFT: [Bar; 11] = [Bar::QuickTf, Bar::Tf, Bar::Kind, Bar::Inds, Bar::Scripts, Bar::Compare, Bar::Replay, Bar::Range, Bar::Save, Bar::Undo, Bar::Layout];
    /// 右端から
    const RIGHT: [Bar; 8] = [Bar::Settings, Bar::Screener, Bar::Lot, Bar::Mt5, Bar::Tester, Bar::Ai, Bar::List, Bar::Theme];
}

/// チャートを画像にしている途中
struct Shot {
    /// 隠したい窓が消えるまで待つ回数
    wait: u8,
    got: Option<std::sync::mpsc::Receiver<std::sync::Arc<egui::ColorImage>>>,
    sent: bool,
    frames: u32,
}

/// 中の入力欄やチェックを押しても閉じないメニュー
fn sticky_menu<R>(ui: &mut Ui, label: impl Into<String>, add: impl FnOnce(&mut Ui) -> R) {
    use egui::containers::menu::{is_in_menu, MenuButton, MenuConfig, SubMenuButton};
    let cfg = MenuConfig::new().close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside);
    let label: String = label.into();
    if is_in_menu(ui) {
        SubMenuButton::new(label).config(cfg).ui(ui, |ui| scrolled(ui, add));
    } else {
        MenuButton::new(label).config(cfg).ui(ui, |ui| scrolled(ui, add));
    }
}

/// 低い画面(横向きのスマホなど)で、メニューの下が切れないよう縦に送れるようにする
fn scrolled<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    let h = ui.ctx().content_rect().height() - 60.0;
    // メニューは、決めておかないと 400 で頭打ちになる
    ui.set_max_height(h);
    egui::ScrollArea::vertical().max_height(h).show(ui, add).inner
}

/// 窓を画面に収める。狭い画面では左右いっぱいに置き、入りきらない中身は横にも送れるようにする
fn fit<'a>(ctx: &egui::Context, win: egui::Window<'a>, pos: [f32; 2], size: [f32; 2]) -> egui::Window<'a> {
    let s = ctx.content_rect();
    let narrow = s.width() < NARROW;
    let room = s.size() - vec2(16.0, 56.0);
    let at = if narrow { [s.left() + 4.0, s.top() + 48.0] } else { [pos[0].min((s.right() - size[0] - 8.0).max(s.left() + 4.0)), pos[1]] };
    win.default_pos(at).default_size([size[0].min(room.x), size[1].min(room.y)]).max_width(room.x).max_height(room.y).hscroll(narrow)
}

/// これより狭ければスマホ向けの並びにする
const NARROW: f32 = 640.0;

/// バーリプレイ: end より後に起きたことを隠し、1本ずつ進める
struct Replay {
    /// 最後に見えている足が閉じた時刻。どの画面・どの時間足でも、この時刻までに起きたことだけを見せる
    end: i64,
    playing: bool,
    /// 1秒あたりに進める本数
    speed: f32,
    next: f64,
}

pub struct App {
    s: Saved,
    panes: Vec<Pane>,
    /// 別ウィンドウのチャート(番号, 画面, 銘柄の入力欄)
    pops: Vec<(u64, Pane, String)>,
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    next_pop: u64,
    /// ブラウザ版で「新しい窓」として開かれた、チャート1つだけの窓。設定は保存も同期もしない
    solo: bool,
    hub: Hub,
    tool: Tool,
    /// まとめた道具ごとに、最後に使ったもの(左のバーに出す絵)
    last_tool: [Tool; tools::GROUPS.len()],
    /// お気に入りバーの大きさ(前のフレーム)
    fav_size: egui::Vec2,
    /// 選んだ描画の、細かい設定の窓を開いている
    draw_cfg: bool,
    /// 描画を別ウィンドウで選んだときの、その番号
    sel_pop: Option<usize>,
    /// この足では隠す設定の描画も、薄く出す
    reveal: bool,
    /// スマホの大きさの画面(縦でも横でも)
    tiny: bool,
    pending: Vec<(i64, f64)>,
    selected: Option<(String, usize)>,
    compiled: HashMap<String, (u64, Result<Script, String>)>,
    cross: Option<(i64, usize)>,
    sym_input: String,
    watch_input: String,
    show_inds: bool,
    ind_filter: String,
    ind_settings: Option<(usize, u64)>,
    show_scripts: bool,
    /// 指で操作する端末(スマホ・タブレットのブラウザ)
    coarse: bool,
    /// 書きかけのスクリプトの名前 (今の名前, 入力中の名前)
    script_edit: Option<(String, String)>,
    script_sel: usize,
    show_settings: bool,
    /// 画面が狭い(スマホなど)。毎フレーム決め直す
    narrow: bool,
    /// 狭い画面で、チャートの代わりに銘柄リストを出している
    side_sheet: bool,
    /// チャートが並んでいる所(画像の保存で切り出す)
    chart_rect: Rect,
    shot: Option<Shot>,
    toasts: Vec<(String, f64)>,
    theme_applied: Option<u64>,
    net: Net,
    settings_tab: u8,
    hook_status: String,
    sync_status: String,
    sync_busy: bool,
    sync_manual: bool,
    sync_pulled: bool,
    sync_next: f64,
    sync_poll: f64,
    /// 送っている最中の中身(送れたら、次のマージの土台になる)
    sync_pending: Option<Value>,
    /// 暗号化のせいで同期を止めているわけ
    sync_lock: Lock,
    /// 入れてもらった合言葉。次に受け取ったときに、置き場の中身に合わせて鍵にする
    pass_try: Option<String>,
    pass_input: String,
    pass_show: bool,
    /// 暗号化をやめるところ(平文で置けたら、鍵を捨てる)
    unseal: bool,
    fb_email: String,
    fb_password: String,
    auth_busy: bool,
    auth_status: String,
    /// トークンを取り直せなかった回数と、次に試す時刻
    auth_fails: u32,
    auth_next: f64,
    show_ai: bool,
    ai_input: String,
    /// APIに送る会話そのもの
    ai_msgs: Vec<Value>,
    /// 画面に出す会話(自分の発言か, 本文)
    ai_view: Vec<(bool, String)>,
    ai_busy: bool,
    ai_err: Option<String>,
    ai_attach: bool,
    list_rename: Option<String>,
    drag_pane: Option<usize>,
    #[allow(dead_code)]
    profile_input: String,
    replay: Option<Replay>,
    cmp_input: String,
    tpl_name: String,
    /// 元に戻す・やり直すための控え(描画・画面ごとの設定・共通指標・分割)
    undo: Vec<String>,
    redo: Vec<String>,
    snap_cur: String,
    snap_next: f64,
    show_screener: bool,
    show_lot: bool,
    lot: lot::LotState,
    /// ポジションの描画がある銘柄の、チャートに出すロット数の計算のもと
    sizers: HashMap<String, crate::chart::Sizer>,
    show_bt: bool,
    show_mt5: bool,
    /// 銘柄の候補の窓が出ている場所(クリックで入力欄の焦点が外れても、候補を選べるように覚えておく)
    pop_rects: HashMap<&'static str, Rect>,
    warm_next: f64,
    /// ウォッチリストで今見えている行の銘柄(値段の取得と MT5 の先読みはここだけ)
    watch_vis: Vec<String>,
    /// リストの選択欄の絞り込み
    list_filter: String,
    /// 大きなリストの一括取り寄せは、2回押して始める(そのリストの番号と押した時刻)
    dl_confirm: Option<(u64, f64)>,
    /// ウォッチリストで選んだ銘柄(⌘/Ctrl・Shift を押しながらクリック)。どのリストでの選択か・起点の行
    watch_pick: std::collections::HashSet<String>,
    watch_pick_list: usize,
    watch_anchor: Option<usize>,
    mt5_syms: Vec<[String; 3]>,
    mt5_ea: bool,
    mt5_err: Option<String>,
    mt5_filter: String,
    mt5_next: f64,
    /// 一括取り寄せ: 選んだ分類と時間足、サーバーから届いた進み具合
    bulk_groups: Vec<String>,
    bulk_tfs: [bool; 11],
    bulk: Option<Value>,
    bulk_next: f64,
    /// 取り寄せを頼めたと分かってから出す知らせ
    bulk_note: Option<String>,
    /// 一括取り寄せに足す銘柄(分類とは別に、名前で指定)
    bulk_extra: String,
    /// リストへまとめて貼り付ける銘柄(開いているときだけ Some)
    list_paste: Option<String>,
    bt_sel: usize,
    scr_sort: (usize, bool),
    scr_filter: u8,
    scr_all: bool,
    scr_cache: HashMap<String, (u64, [f64; 6])>,
    #[allow(dead_code)]
    csv_tx: std::sync::mpsc::Sender<(String, Vec<u8>)>,
    csv_rx: std::sync::mpsc::Receiver<(String, Vec<u8>)>,
}

fn en_param(name: &'static str) -> &'static str {
    if crate::is_ja() {
        return name;
    }
    match name {
        "期間" => "Length",
        "ソース" => "Source",
        "倍率" => "Mult",
        "ATR期間" => "ATR length",
        "短期" => "Fast",
        "長期" => "Slow",
        "シグナル" => "Signal",
        "MA期間" => "MA length",
        "平滑" => "Smooth",
        "最短" => "Shortest",
        "間隔" => "Step",
        "乖離%" => "Percent",
        "転換線" => "Tenkan",
        "基準線" => "Kijun",
        "先行スパンB" => "Senkou B",
        "開始" => "Start",
        "加速" => "Increment",
        "最大" => "Max",
        "左右の本数" => "Bars each side",
        "RSI期間" => "RSI length",
        "ストキャス期間" => "Stoch length",
        "短" => "Short",
        "中" => "Mid",
        "長" => "Long",
        other => other,
    }
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let mut s: Saved = cc.storage.and_then(|st| eframe::get_value(st, eframe::APP_KEY)).unwrap_or_default();
        if s.panes.is_empty() {
            s.panes = Saved::default().panes;
        }
        s.layout = s.layout.min(LAYOUTS.len() - 1);
        if s.sync_uid.is_empty() && s.sync_backend == 1 {
            s.sync_uid = s.fb_session.as_ref().map(|x| x.uid.clone()).unwrap_or_default();
        }
        fill_ids(&mut s);
        split_twins(&mut s);
        // 以前の版の「1つだけのリスト」を引き継ぐ
        if !s.watch.is_empty() {
            let old = std::mem::take(&mut s.watch);
            if s.lists.first().is_some_and(|l| l.symbols != old) {
                s.lists[0].symbols = old;
            }
        }
        if s.lists.is_empty() {
            s.lists = Saved::default().lists;
        }
        let panes: Vec<Pane> = s.panes.iter().cloned().map(Pane::new).collect();
        let mut pops: Vec<(u64, Pane, String)> = s.pops.iter().cloned().enumerate().map(|(k, c)| (k as u64 + 1, Pane::new(c), String::new())).collect();
        // ブラウザ版: ?solo=画面の番号 で開かれたら、その画面1つだけを映す
        let solo_idx = solo_param();
        if let Some(i) = solo_idx {
            let cfg = s.panes.get(i).or(s.panes.first()).cloned().unwrap_or_else(|| Saved::default().panes[0].clone());
            pops = vec![(1, Pane::new(cfg), String::new())];
            // 元の窓の設定を書き換えないよう、同期も止める(保存は save で止める)
            s.sync_manual_only = true;
        }
        let next_pop = pops.len() as u64 + 1;
        let (csv_tx, csv_rx) = std::sync::mpsc::channel();
        let mut app = App {
            pops,
            next_pop,
            solo: solo_idx.is_some(),
            csv_tx,
            csv_rx,
            hub: Hub::new(cc.egui_ctx.clone()),
            net: Net::new(cc.egui_ctx.clone()),
            settings_tab: 0,
            hook_status: String::new(),
            sync_status: String::new(),
            sync_busy: false,
            sync_manual: false,
            sync_pulled: false,
            sync_next: 0.0,
            sync_poll: 0.0,
            sync_pending: None,
            sync_lock: Lock::No,
            pass_try: None,
            pass_input: String::new(),
            pass_show: false,
            unseal: false,
            fb_email: String::new(),
            fb_password: String::new(),
            auth_busy: false,
            auth_status: String::new(),
            auth_fails: 0,
            auth_next: 0.0,
            show_ai: false,
            ai_input: String::new(),
            ai_msgs: Vec::new(),
            ai_view: Vec::new(),
            ai_busy: false,
            ai_err: None,
            ai_attach: true,
            list_rename: None,
            drag_pane: None,
            profile_input: "2".into(),
            replay: None,
            cmp_input: String::new(),
            tpl_name: String::new(),
            undo: Vec::new(),
            redo: Vec::new(),
            snap_cur: String::new(),
            snap_next: 0.0,
            show_screener: false,
            show_lot: false,
            lot: Default::default(),
            sizers: HashMap::new(),
            show_bt: false,
            show_mt5: false,
            pop_rects: HashMap::new(),
            warm_next: 0.0,
            watch_vis: Vec::new(),
            list_filter: String::new(),
            dl_confirm: None,
            watch_pick: std::collections::HashSet::new(),
            watch_pick_list: 0,
            watch_anchor: None,
            mt5_syms: Vec::new(),
            mt5_ea: false,
            mt5_err: None,
            mt5_filter: String::new(),
            mt5_next: 0.0,
            bulk_groups: vec!["Forex".into()],
            // 1・3・5分足は1銘柄で数百MBになるので、最初は外しておく
            bulk_tfs: [false, false, false, true, true, true, true, true, true, true, true],
            bulk: None,
            bulk_next: 0.0,
            bulk_note: None,
            bulk_extra: String::new(),
            list_paste: None,
            bt_sel: 0,
            scr_sort: (2, true),
            scr_filter: 0,
            scr_all: false,
            scr_cache: HashMap::new(),
            s,
            panes,
            tool: Tool::Cursor,
            last_tool: tools::GROUPS.map(|g| g.1[0]),
            fav_size: vec2(160.0, 36.0),
            draw_cfg: false,
            sel_pop: None,
            reveal: false,
            tiny: false,
            pending: Vec::new(),
            selected: None,
            compiled: HashMap::new(),
            cross: None,
            sym_input: String::new(),
            watch_input: String::new(),
            show_inds: false,
            ind_filter: String::new(),
            ind_settings: None,
            show_scripts: false,
            coarse: coarse_pointer(),
            script_edit: None,
            script_sel: 0,
            show_settings: false,
            narrow: false,
            side_sheet: false,
            chart_rect: Rect::ZERO,
            shot: None,
            toasts: Vec::new(),
            theme_applied: None,
        };
        app.set_layout(app.s.layout);
        // ブラウザ版: Firebase で配っていれば、その設定を読む。ログイン中なら Yahoo の中継用の印を置き直す
        #[cfg(target_arch = "wasm32")]
        app.net.fb_config();
        if let Some(sess) = &app.s.fb_session {
            crate::set_session_cookie(&sess.id_token);
        }
        app
    }

    fn active(&mut self) -> &mut Pane {
        let k = self.s.active.min(self.panes.len() - 1);
        &mut self.panes[k]
    }

    fn toast(&mut self, msg: impl Into<String>) {
        self.toasts.push((msg.into(), -1.0));
    }

    /// リストに銘柄を足す。MT5 の銘柄は、その場で過去の足まで一括取り寄せに入れる
    fn add_to_list(&mut self, sel: usize, syms: Vec<String>) {
        let sel = sel.min(self.s.lists.len() - 1);
        let mut added: Vec<String> = Vec::new();
        for sym in syms.into_iter().filter(|s| !s.is_empty()) {
            if !self.s.lists[sel].symbols.contains(&sym) && !added.contains(&sym) {
                added.push(sym);
            }
        }
        if added.is_empty() {
            return;
        }
        self.s.lists[sel].symbols.extend(added.iter().cloned());
        let mt5: Vec<&str> = added.iter().filter(|s| data::source(s) == "MT5").map(|s| data::code(s)).collect();
        self.bulk_add(&mt5);
        let name = self.s.lists[sel].name.clone();
        if !mt5.is_empty() {
            self.bulk_note = Some(format!("MT5 {} {}", mt5.len(), t("銘柄の過去の足を取り寄せます(進み具合は MT5 の窓)", "symbols: downloading history (see the MT5 window)")));
        }
        self.toast(format!("{name} {} {} {}", t("に", "+"), added.len(), t("銘柄を追加しました", "symbols added")));
    }

    /// MT5 の銘柄を一括取り寄せに足す(過去の足まで全部)
    fn bulk_add(&mut self, mt5: &[&str]) {
        if mt5.is_empty() {
            return;
        }
        // 細かい足(1・3・5分)は「過去まで全部取る」設定のときだけ
        let fine = self.bulk.as_ref().is_some_and(|b| b["fine_full"] == true);
        let tfs = if fine { "M1,M3,M5,M15,M30,H1,H2,H4,D1,W1,MN1" } else { "M15,M30,H1,H2,H4,D1,W1,MN1" };
        self.net.mt5_bulk(self.hub.mt5_url(&format!("bulk?tfs={tfs}&add=1")), &self.s.sync_key, Some(mt5.join("\n")));
        self.bulk_next = 0.0;
    }

    /// リストの MT5 銘柄を、まとめて取り寄せる。大きいリストは2回押してから
    fn download_list(&mut self, k: usize, now: f64) {
        let Some(l) = self.s.lists.get(k) else { return };
        let (name, syms) = (l.name.clone(), l.symbols.clone());
        self.download_syms(&name, &syms, now);
    }

    /// 指定した銘柄の過去の足を、まとめて取り寄せる。MT5 の銘柄が200を超えるときは2回押してから
    fn download_syms(&mut self, name: &str, syms: &[String], now: f64) {
        let mt5: Vec<String> = syms.iter().filter(|s| data::source(s) == "MT5").map(|s| data::code(s).to_string()).collect();
        let others = syms.len() - mt5.len();
        let k = hash_str(&mt5.join(","));
        if mt5.is_empty() {
            self.toast(format!("{name}: {}", t("MT5 の銘柄がありません(Yahoo・Binance の銘柄は、チャートを開いたときに取ります)", "no MT5 symbols (Yahoo/Binance load when opened)")));
            return;
        }
        // MT5 は銘柄ごとに1分足の全履歴を業者から取るので、1銘柄あたり百数十MBになる
        let gb = mt5.len() as f64 * 0.15;
        if mt5.len() > 200 && self.dl_confirm.is_none_or(|(j, at)| j != k || now - at > 10.0) {
            self.dl_confirm = Some((k, now));
            self.toast(format!(
                "{name}: MT5 {} {} {gb:.0} GB{}",
                mt5.len(),
                t("銘柄。MT5 の履歴がおよそ", "symbols, about"),
                t(" 増えます。始めるなら、10秒以内にもう一度押してください", " of MT5 history. Press again within 10 s to start")
            ));
            return;
        }
        self.dl_confirm = None;
        let refs: Vec<&str> = mt5.iter().map(|s| s.as_str()).collect();
        self.bulk_add(&refs);
        let tail = if others > 0 { format!("{}{others}{}", t("(ほかの ", " ("), t(" 銘柄は Yahoo・Binance なので、開いたときに取ります)", " Yahoo/Binance symbols load when opened)")) } else { String::new() };
        self.bulk_note = Some(format!("{name}: MT5 {} {}{tail}", mt5.len(), t("銘柄を取り寄せに入れました。進み具合は MT5 の窓", "symbols queued. See the MT5 window")));
    }

    /// カンマ・空白・改行で区切った銘柄を、1つずつ決める
    fn pick_many(&self, input: &str) -> Vec<String> {
        input.split([',', ' ', '、', '，', '\n', '\t', ';']).map(str::trim).filter(|w| !w.is_empty()).map(|w| self.pick_source(w)).filter(|s| !s.is_empty()).collect()
    }

    /// 入力された文字から銘柄を決める。MT5 に同じ名前があれば MT5 を優先する
    fn pick_source(&self, input: &str) -> String {
        let typed = input.trim();
        let in_mt5 = (self.s.mt5_pref && !typed.contains(':')).then(|| self.mt5_syms.iter().find(|s| s[0].eq_ignore_ascii_case(typed)).map(|s| format!("MT5:{}", s[0]))).flatten();
        if let Some(m) = in_mt5 {
            m
        } else if typed.contains(':') && ["BINANCE", "YAHOO", "CSV", "MT5"].contains(&data::source(typed)) {
            typed.to_string()
        } else {
            data::resolve(typed)
        }
    }

    /// 入力中の文字に合う銘柄の候補。(名前, 説明, 銘柄)
    fn suggest(&self, q: &str) -> Vec<(String, String, String)> {
        let q = q.trim();
        if q.is_empty() {
            return Vec::new();
        }
        let ql = q.trim_start_matches("MT5:").trim_start_matches("mt5:").to_lowercase();
        let (mut head, mut rest): (Vec<&[String; 3]>, Vec<&[String; 3]>) = (Vec::new(), Vec::new());
        for s in &self.mt5_syms {
            let n = s[0].to_lowercase();
            if n.starts_with(&ql) {
                head.push(s);
            } else if rest.len() < 30 && ql.len() >= 2 && (n.contains(&ql) || s[1].to_lowercase().contains(&ql)) {
                rest.push(s);
            }
        }
        // 名前が短いもの(= 入力にいちばん近いもの)から
        head.sort_by_key(|s| s[0].len());
        let mut out: Vec<(String, String, String)> = head
            .into_iter()
            .chain(rest)
            .take(9)
            .map(|s| {
                let group = s[2].split('\\').next().unwrap_or("");
                (s[0].clone(), format!("{}  · MT5 {}", s[1], group), format!("MT5:{}", s[0]))
            })
            .collect();
        // MT5 以外(Yahoo / Binance)で取る場合
        let other = if q.contains(':') && data::source(q) != "MT5" { q.to_string() } else { data::resolve(q) };
        if !other.is_empty() && !out.iter().any(|o| o.2 == other) {
            let src = match data::source(&other) {
                "BINANCE" => "Binance",
                "CSV" => "CSV",
                _ => "Yahoo Finance",
            };
            out.push((data::display(&other).to_string(), src.to_string(), other));
        }
        out
    }

    /// 前の画面で候補の窓の上にポインタがあるか
    fn pop_over(&self, key: &'static str, ctx: &egui::Context) -> bool {
        self.pop_rects.get(key).zip(ctx.pointer_hover_pos()).is_some_and(|(r, p)| r.contains(p))
    }

    /// 入力欄の下に候補を出す。選ばれた銘柄を返す
    fn sym_popup(&mut self, ui: &Ui, edit: &egui::Response, key: &'static str, q: &str, th: &Theme) -> Option<String> {
        let over = self.pop_over(key, ui.ctx());
        let items = if edit.has_focus() || over { self.suggest(q) } else { Vec::new() };
        if items.is_empty() {
            self.pop_rects.remove(key);
            return None;
        }
        let mut pick = None;
        // 画面の右端からはみ出さないように置く
        let screen = ui.ctx().content_rect();
        let w = 340.0f32.min(screen.width() - 24.0);
        let x = edit.rect.left().min(screen.right() - w - 18.0).max(screen.left() + 4.0);
        let area = egui::Area::new(egui::Id::unique(("sym_pop", key))).order(egui::Order::Foreground).fixed_pos(pos2(x, edit.rect.bottom() + 2.0)).show(ui.ctx(), |ui| {
            egui::Frame::popup(ui.style()).show(ui, |ui| {
                ui.set_width(w);
                ui.spacing_mut().item_spacing.y = 0.0;
                for (name, desc, sym) in &items {
                    // 1行に「名前」と「説明」を並べる。長い説明は枠で切る
                    let (rect, r) = ui.allocate_exact_size(vec2(w, if self.narrow { 32.0 } else { 22.0 }), Sense::click());
                    let p = ui.painter_at(rect);
                    if r.hovered() {
                        p.rect_filled(rect, 2.0, th.raised);
                    }
                    p.text(pos2(rect.left() + 6.0, rect.center().y), Align2::LEFT_CENTER, name, egui::FontId::monospace(12.5), th.text);
                    p.text(pos2(rect.left() + 104.0, rect.center().y), Align2::LEFT_CENTER, desc, egui::FontId::proportional(11.0), th.dim);
                    if r.clicked() {
                        pick = Some(sym.clone());
                    }
                }
                if self.mt5_syms.is_empty() {
                    ui.label(egui::RichText::new(t("MT5 とつながると、MT5 の全銘柄から探せます", "Connect MT5 to search all of its symbols")).color(th.dim).size(10.5));
                }
            });
        });
        self.pop_rects.insert(key, area.response.rect);
        if pick.is_some() {
            self.pop_rects.remove(key);
        }
        pick
    }

    /// Yahoo / Binance から取っている銘柄のうち、MT5 に同じ名前があるもの。(いま, MT5)
    fn mt5_convertible(&self) -> Vec<(String, String)> {
        let mut seen: Vec<String> = Vec::new();
        let all = self.s.lists.iter().flat_map(|l| l.symbols.iter()).chain(self.panes.iter().map(|p| &p.cfg.symbol)).chain(self.panes.iter().flat_map(|p| p.cfg.compare.iter()));
        let mut out = Vec::new();
        for s in all {
            if seen.contains(s) || !matches!(data::source(s), "YAHOO" | "BINANCE") {
                continue;
            }
            seen.push(s.clone());
            let name = data::display(s);
            if let Some(m) = self.mt5_syms.iter().find(|m| m[0].eq_ignore_ascii_case(name)) {
                out.push((s.clone(), format!("MT5:{}", m[0])));
            }
        }
        out
    }

    /// 銘柄を MT5 のものに置き換える(リスト・画面・比較・描画・アラート)
    fn mt5_convert(&mut self, conv: &[(String, String)]) {
        for (from, to) in conv {
            for l in &mut self.s.lists {
                if l.symbols.contains(to) {
                    l.symbols.retain(|s| s != from);
                } else {
                    for s in l.symbols.iter_mut().filter(|s| *s == from) {
                        *s = to.clone();
                    }
                }
            }
            for p in &mut self.panes {
                if p.cfg.symbol == *from {
                    p.cfg.symbol = to.clone();
                    p.reset_view();
                }
                for c in p.cfg.compare.iter_mut().filter(|c| *c == from) {
                    *c = to.clone();
                }
            }
            if let Some(d) = self.s.drawings.remove(from) {
                self.s.drawings.entry(to.clone()).or_default().extend(d);
            }
            for a in self.s.alerts.iter_mut().filter(|a| a.symbol == *from) {
                a.symbol = to.clone();
            }
        }
    }

    /// リストに入っている MT5 の銘柄を、画面で使っている時間足で取り寄せておくよう頼む
    fn mt5_warm_tick(&mut self, now: f64) {
        if now < self.warm_next {
            return;
        }
        self.warm_next = now + 20.0;
        // 何千銘柄のリストもあるので、先読みはリストで見えている行と比較表示の銘柄だけ
        let mut seen = std::collections::HashSet::new();
        let syms: Vec<String> = self
            .watch_vis
            .iter()
            .chain(self.panes.iter().flat_map(|p| p.cfg.compare.iter()))
            .filter(|s| data::source(s) == "MT5" && seen.insert(s.as_str()))
            .take(100)
            .cloned()
            .collect();
        let mut tfs: Vec<Tf> = Vec::new();
        for p in &self.panes {
            if !tfs.contains(&p.cfg.tf) {
                tfs.push(p.cfg.tf);
            }
        }
        if !syms.is_empty() {
            self.hub.mt5_warm(&syms, &tfs);
        }
    }

    fn uid(&mut self) -> u64 {
        fresh_uid(&mut self.s.next_uid)
    }

    fn set_symbol(&mut self, input: &str) {
        let sym = self.pick_source(input);
        if sym.is_empty() {
            return;
        }
        let all = self.s.sync_symbol;
        let act = self.s.active;
        for (i, p) in self.panes.iter_mut().enumerate() {
            if all || i == act {
                p.cfg.symbol = sym.clone();
                p.reset_view();
            }
        }
        self.pending.clear();
        self.selected = None;
    }

    fn set_tf(&mut self, tf: Tf) {
        let all = self.s.sync_tf;
        let act = self.s.active;
        for (i, p) in self.panes.iter_mut().enumerate() {
            if all || i == act {
                p.cfg.tf = tf;
                p.reset_view();
            }
        }
    }

    fn watch(&self) -> &[String] {
        let k = self.s.list_sel.min(self.s.lists.len().saturating_sub(1));
        self.s.lists.get(k).map(|l| &l.symbols[..]).unwrap_or(&[])
    }

    fn set_layout(&mut self, k: usize) {
        self.s.layout = k;
        let want = LAYOUTS[k].0 * LAYOUTS[k].1;
        // 増やす画面は、同じ銘柄・同じ指標で、1段上の時間足にする(1h → 4h → 1D → 1W …)
        const LADDER: [Tf; 8] = [Tf::M1, Tf::M5, Tf::M15, Tf::H1, Tf::H4, Tf::D1, Tf::W1, Tf::Mo1];
        while self.panes.len() < want {
            let mut cfg = self.panes.last().map(|p| p.cfg.clone()).unwrap_or_else(|| self.active().cfg.clone());
            if !self.s.sync_tf {
                cfg.tf = LADDER.iter().copied().find(|t| t.ms() > cfg.tf.ms()).unwrap_or(cfg.tf);
            }
            for i in &mut cfg.inds {
                i.uid = fresh_uid(&mut self.s.next_uid);
            }
            self.panes.push(Pane::new(cfg));
        }
        self.panes.truncate(want);
        self.s.active = self.s.active.min(want - 1);
    }

    fn add_ind(&mut self, kind: IndKind) {
        let params = match &kind {
            IndKind::Builtin(id) => indicators::find(id).map(indicators::defaults).unwrap_or_default(),
            IndKind::Script(_) => Vec::new(),
        };
        // 売買の決まりを置いたら、成績の窓も開く
        if let IndKind::Script(name) = &kind {
            if self.s.scripts.iter().any(|d| d.name == *name && d.src.contains("strategy(")) {
                self.show_bt = true;
            }
        }
        let uid = self.uid();
        let ind = IndCfg::new(uid, kind, params);
        if self.s.add_global && self.panes.len() > 1 {
            self.s.global_inds.push(ind);
        } else {
            self.active().cfg.inds.push(ind);
        }
    }

    // ───────────── スクリプトの名前 ─────────────
    /// 別ウィンドウ・テンプレート・「元に戻す」の控えも含めて、スクリプトの名前を付け替える
    fn rename_refs(&mut self, old: &str, new: &str) {
        let (from, to) = (IndKind::Script(old.into()), IndKind::Script(new.into()));
        let inds = self.panes.iter_mut().chain(self.pops.iter_mut().map(|p| &mut p.1)).flat_map(|p| p.cfg.inds.iter_mut());
        for i in inds.chain(self.s.global_inds.iter_mut()).chain(self.s.templates.iter_mut().flat_map(|x| x.inds.iter_mut())) {
            if i.kind == from {
                i.kind = to.clone();
            }
        }
        for s in self.undo.iter_mut().chain(self.redo.iter_mut()).chain([&mut self.snap_cur]) {
            if let Ok(mut v) = serde_json::from_str::<Value>(s) {
                crate::merge::rename_script_refs(&mut v, old, new);
                *s = v.to_string();
            }
        }
    }

    /// 足したスクリプトの番号を返す。名前がほかと重なるときは、重ならない名前にする
    fn add_script(&mut self, name: &str, src: impl Into<String>) -> usize {
        let name = crate::merge::free_name(name, |n| self.s.scripts.iter().any(|d| d.name == n));
        self.s.scripts.push(ScriptDoc { name, src: src.into() });
        self.s.scripts.len() - 1
    }

    /// 書きかけの名前を確定する。空なら元のまま、ほかと重なるなら重ならない名前にする
    fn commit_script_name(&mut self) {
        let Some((old, new)) = self.script_edit.take() else { return };
        let new = new.trim();
        let Some(k) = self.s.scripts.iter().position(|d| d.name == old) else { return };
        if new.is_empty() || new == old {
            return;
        }
        let new = crate::merge::free_name(new, |n| self.s.scripts.iter().any(|d| d.name == n));
        self.s.scripts[k].name = new.clone();
        self.rename_refs(&old, &new);
    }

    // ───────────── 同期 ─────────────
    /// ほかの端末と共有する中身(端末ごとの項目は除く)
    fn shared_doc(&mut self) -> Value {
        self.s.panes = self.panes.iter().map(|p| p.cfg.clone()).collect();
        let mut v = serde_json::to_value(&self.s).unwrap_or(Value::Null);
        if let Some(o) = v.as_object_mut() {
            for k in LOCAL_KEYS {
                o.remove(k);
            }
            // 描画を全部消した銘柄の、空の入れ物は送らない
            if let Some(d) = o.get_mut("drawings").and_then(|d| d.as_object_mut()) {
                d.retain(|_, v| v.as_array().is_some_and(|a| !a.is_empty()));
            }
        }
        v
    }

    /// まっさらな端末の中身。初めての同期で「この端末で足したもの」を見分ける土台にする
    fn default_doc() -> Value {
        let mut v = serde_json::to_value(Saved::default()).unwrap_or(Value::Null);
        if let Some(o) = v.as_object_mut() {
            for k in LOCAL_KEYS {
                o.remove(k);
            }
        }
        v
    }

    fn apply_shared(&mut self, mut data: Value) -> bool {
        let local = serde_json::to_value(&self.s).unwrap_or(Value::Null);
        if let (Some(o), Some(l)) = (data.as_object_mut(), local.as_object()) {
            for k in LOCAL_KEYS {
                if let Some(x) = l.get(k) {
                    o.insert(k.to_string(), x.clone());
                }
            }
        }
        match serde_json::from_value::<Saved>(data) {
            Ok(mut ns) if !ns.panes.is_empty() && !ns.lists.is_empty() => {
                ns.layout = ns.layout.min(LAYOUTS.len() - 1);
                ns.next_uid = ns.next_uid.max(self.s.next_uid);
                fill_ids(&mut ns);
                split_twins(&mut ns);
                self.snap_commit();
                let before = std::mem::take(&mut self.snap_cur);
                // 選んでいる描画は、番号で探し直す
                let sel = self.selected.take().and_then(|(sym, k)| self.s.drawings.get(&sym).and_then(|l| l.get(k)).map(|d| (sym, d.id)));
                self.selected = sel.and_then(|(sym, id)| ns.drawings.get(&sym).and_then(|l| l.iter().position(|d| d.id == id)).map(|k| (sym, k)));
                // 同じ銘柄・同じ時間足の画面は、見ている場所と拡大をそのまま残す
                let mut old: Vec<Option<Pane>> = std::mem::take(&mut self.panes).into_iter().map(Some).collect();
                self.panes = ns.panes.iter().cloned().enumerate().map(|(i, cfg)| {
                    match old.get_mut(i).and_then(|o| if o.as_ref().is_some_and(|p| p.cfg.symbol == cfg.symbol && p.cfg.tf == cfg.tf) { o.take() } else { None }) {
                        Some(mut p) => {
                            p.cfg = cfg;
                            p
                        }
                        None => Pane::new(cfg),
                    }
                }).collect();
                self.s = ns;
                self.set_layout(self.s.layout);
                self.theme_applied = None;
                // ほかの端末の変更は「元に戻す」の対象にしない。控えの方へ同じ変更を足しておく
                self.snap_cur = self.snapshot();
                self.rebase_history(&before);
                true
            }
            _ => false,
        }
    }

    /// 今の同期先のログイン(sumi-serve にはない)
    fn session(&self) -> Option<&crate::cloud::Session> {
        match self.s.sync_backend {
            1 => self.s.fb_session.as_ref(),
            2 => self.s.sb_session.as_ref(),
            _ => None,
        }
    }

    fn session_slot(&mut self, backend: u8) -> &mut Option<crate::cloud::Session> {
        if backend == 2 { &mut self.s.sb_session } else { &mut self.s.fb_session }
    }

    /// 次の見回りで、ログインの印を取り直す
    fn expire_session(&mut self) {
        let b = self.s.sync_backend;
        if let Some(sess) = self.session_slot(b).as_mut() {
            sess.exp_ms = 0;
        }
    }

    /// 今の同期先。Firebase・Supabase でログインしていなければ None
    fn sync_target(&self) -> Option<net::Target> {
        match self.s.sync_backend {
            2 => match (&self.s.sb_session, self.s.sb.ready()) {
                (Some(sess), true) => Some(net::Target::Supa { cfg: self.s.sb.clone(), session: sess.clone() }),
                _ => None,
            },
            1 => match (&self.s.fb_session, self.s.fb.ready()) {
                (Some(sess), true) => Some(net::Target::Fire { cfg: self.s.fb.clone(), session: sess.clone() }),
                _ => None,
            },
            _ => Some(net::Target::Serve { url: self.s.sync_url.clone(), key: self.s.sync_key.clone() }),
        }
    }

    /// この端末の中身を控えてから、置きかえる(設定の「受け取る前に戻す」で戻せる)
    fn keep_backup(&mut self) {
        self.s.sync_backup = self.shared_doc().to_string();
    }

    /// 同期先やアカウントが変わった: 前の同期の記録を捨てて、相手の中身から始める
    fn sync_reset(&mut self) {
        self.s.sync_token.clear();
        self.s.sync_base.clear();
        self.s.sync_hash = 0;
        self.s.sync_uid = self.session().map(|x| x.uid.clone()).unwrap_or_default();
        // 新しい置き場には、まだ平文の中身があってもよい(受け取ってから、暗号化して置き直す)
        if let Some(seal) = self.s.sync_seal.as_mut() {
            seal.seen = false;
        }
        self.sync_lock = Lock::No;
        self.pass_try = None;
        self.unseal = false;
        self.sync_pulled = false;
        self.sync_busy = false;
        self.sync_pending = None;
        self.sync_next = 0.0;
        // 前の同期先に頼んだ分の返事は、届いても使わない
        self.net.sync_gen += 1;
    }

    fn sync_pull(&mut self, manual: bool) {
        let Some(target) = self.sync_target() else { return };
        self.sync_busy = true;
        self.sync_manual = manual;
        self.net.pull(&target);
    }

    /// force なら、相手の中身にかかわらずこの端末の中身で上書きする
    fn sync_push(&mut self, force: bool) {
        let Some(target) = self.sync_target() else { return };
        let doc = self.shared_doc();
        self.push_doc(&target, doc, force);
    }

    fn push_doc(&mut self, target: &net::Target, doc: Value, force: bool) {
        // 鍵があるなら、必ず暗号化して送る。できなければ送らない
        let wire = match &self.s.sync_seal {
            Some(seal) if !self.unseal => match seal.wrap(&doc) {
                Ok(v) => v,
                Err(e) => {
                    self.sync_status = format!("{}: {e}", t("暗号化できないので、送りませんでした", "Not sent: encryption failed"));
                    return;
                }
            },
            _ => doc.clone(),
        };
        self.sync_busy = true;
        self.sync_pending = Some(doc);
        let expect = Some(self.s.sync_token.as_str()).filter(|t| !t.is_empty());
        self.net.push(target, expect, force, wire);
    }

    /// 届いた中身を、開けるなら開く。開けなければ、わけを覚えて同期を止める。
    /// 入れてもらった合言葉があれば、ここで置き場の中身に合わせて鍵にする
    fn unwrap_pulled(&mut self, v: Value) -> Option<Value> {
        let pass = self.pass_try.take();
        let fail = |app: &mut Self, lock: Lock, msg: &str| {
            // 初めて止まったときだけ、画面にも知らせる
            if app.sync_lock != lock {
                app.toast(msg.to_string());
            }
            app.sync_lock = lock;
            app.sync_status = msg.to_string();
            None
        };
        if !crate::seal::sealed(&v) {
            if let Some(p) = pass {
                match Seal::create(&p) {
                    Ok(s) => self.s.sync_seal = Some(s),
                    Err(e) => {
                        self.sync_status = e;
                        return None;
                    }
                }
            } else if self.s.sync_seal.as_ref().is_some_and(|s| s.seen) && !self.unseal {
                return fail(self, Lock::Plain, t("同期を止めました: 暗号化していた同期先のデータが、暗号化されていないものに変わっています(設定 → 同期)", "Sync paused: the encrypted data at the sync target was replaced by unencrypted data (Settings → Sync)"));
            }
            // ほかの端末が先に暗号化をやめていた
            if std::mem::take(&mut self.unseal) {
                self.s.sync_seal = None;
            }
            self.sync_lock = Lock::No;
            return Some(v);
        }
        if let Some(p) = pass {
            match Seal::for_remote(&p, &v).map(|s| (s.open(&v), s)) {
                Ok((Ok(doc), mut s)) => {
                    s.seen = true;
                    self.s.sync_seal = Some(s);
                    self.sync_lock = Lock::No;
                    return Some(doc);
                }
                Ok((Err(OpenErr::Bad), _)) => {
                    self.sync_lock = Lock::NeedPass;
                    self.sync_status = t("暗号の合言葉が違います", "Wrong passphrase").into();
                    return None;
                }
                _ => {}
            }
        }
        match self.s.sync_seal.as_ref().map(|s| s.open(&v)) {
            Some(Ok(doc)) => {
                if let Some(s) = self.s.sync_seal.as_mut() {
                    s.seen = true;
                }
                self.sync_lock = Lock::No;
                Some(doc)
            }
            None | Some(Err(OpenErr::OtherKey)) => fail(self, Lock::NeedPass, t("同期を止めました: 同期先のデータは暗号化されています。設定 → 同期 に、暗号の合言葉を入れてください", "Sync paused: the synced data is encrypted. Enter the passphrase under Settings → Sync")),
            Some(Err(_)) => fail(self, Lock::Broken, t("同期を止めました: 同期先のデータを開けません(壊れているか、このアプリが古い)", "Sync paused: the synced data cannot be opened (damaged, or this app is too old)")),
        }
    }

    /// 設定の「暗号化」の欄。push は「この端末の中身で上書きする」
    fn seal_ui(&mut self, ui: &mut Ui, th: &Theme, fw: f32, cell: f32, push: &mut bool) {
        let ok = !self.sync_busy && self.sync_target().is_some();
        ui.vertical(|ui| {
            ui.set_max_width(cell);
            let dim = |s: &str| egui::RichText::new(s).color(th.dim).size(11.5);
            match (self.sync_lock, self.s.sync_seal.is_some()) {
                (Lock::Plain, _) => {
                    ui.label(t("同期先が、暗号化されていない中身に変わっています。", "The synced data is no longer encrypted."));
                    ui.horizontal_wrapped(|ui| {
                        if ui.add_enabled(ok, egui::Button::new(t("この端末の中身で暗号化し直す", "Re-encrypt from this device"))).clicked() {
                            *push = true;
                        }
                        if ui.add_enabled(ok, egui::Button::new(t("この端末でもやめる", "Turn off here too"))).on_hover_text(t("ほかの端末で暗号化をやめたときは、こちら", "If you turned encryption off on another device")).clicked() {
                            self.s.sync_seal = None;
                            self.sync_lock = Lock::No;
                            self.sync_status.clear();
                            self.sync_pull(false);
                        }
                    });
                }
                (Lock::No | Lock::Broken, true) => {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(egui::RichText::new(t("オン", "On")).strong());
                        if ui.add_enabled(ok && self.sync_lock == Lock::No, egui::Button::new(t("やめる", "Turn off"))).on_hover_text(t("同期先のデータを、暗号化しないものに置き直します", "Replaces the synced data with an unencrypted copy")).clicked() {
                            self.unseal = true;
                            self.sync_push(false);
                        }
                    });
                    ui.label(dim(t("合言葉を変えるときは、一度やめてから決め直します。", "To change the passphrase, turn it off and set a new one.")));
                }
                (lock, _) => {
                    let open = lock == Lock::NeedPass;
                    if open {
                        ui.label(t("同期先のデータは暗号化されています。", "The synced data is encrypted."));
                    }
                    ui.add(egui::TextEdit::singleline(&mut self.pass_input).password(!self.pass_show).desired_width(fw).hint_text(t("暗号の合言葉(8文字以上)", "Passphrase (8+ chars)")));
                    let long = self.pass_input.trim().chars().count() >= crate::seal::MIN_PASS;
                    ui.horizontal_wrapped(|ui| {
                        if ui.add_enabled(ok && long, egui::Button::new(if open { t("開く", "Unlock") } else { t("暗号化する", "Encrypt") })).clicked() {
                            self.try_pass();
                        }
                        ui.checkbox(&mut self.pass_show, t("文字を見る", "Show"));
                    });
                    if open {
                        if ui.add_enabled(ok && long, egui::Button::new(t("忘れたので作り直す", "Forgot it: start over"))).on_hover_text(t("同期先のデータを捨てて、この端末の中身を、いま入れた合言葉で置き直します", "Discards the synced data and uploads this device's data with the passphrase entered above")).clicked() {
                            match Seal::create(&std::mem::take(&mut self.pass_input)) {
                                Ok(s) => {
                                    self.s.sync_seal = Some(s);
                                    *push = true;
                                }
                                Err(e) => self.sync_status = e,
                            }
                        }
                    } else {
                        ui.label(dim(t("決めると、この端末の中で暗号化してから送ります。合言葉は送りません。忘れると、同期先のデータは開けません。", "Data is encrypted on this device before it is sent. The passphrase is never sent. If you forget it, the synced data cannot be opened.")));
                    }
                }
            }
        });
    }

    /// 暗号化を始める・置き場の暗号を開く
    fn try_pass(&mut self) {
        self.pass_try = Some(std::mem::take(&mut self.pass_input));
        self.unseal = false;
        self.sync_status = t("確かめています…", "Checking…").into();
        self.sync_pull(false);
    }

    /// 相手の中身(token の版)とそろった
    fn set_synced(&mut self, token: String, remote: &Value) {
        self.s.sync_token = token;
        self.s.sync_base = remote.to_string();
        let doc = self.shared_doc();
        self.s.sync_hash = hash_str(&doc.to_string());
    }

    /// 受け取った中身を、この端末の変更とマージする
    fn on_pulled(&mut self, token: String, remote: Value, manual: bool) {
        let when = t("受け取りました", "Pulled");
        let mut remote = remote;
        crate::merge::fill_ids(&mut remote);
        if manual {
            // 手動で受け取る: 相手の中身にそろえる
            self.keep_backup();
            if self.apply_shared(remote.clone()) {
                self.set_synced(token, &remote);
                self.sync_status = format!("{when} {}", now_label(self.s.tz_min));
            } else {
                self.sync_status = t("同期先のデータを読めませんでした", "Could not read the synced data").into();
            }
            return;
        }
        if token == self.s.sync_token {
            // 相手は前と同じ。この端末が変えていれば送る
            if hash_str(&self.shared_doc().to_string()) != self.s.sync_hash {
                self.sync_push(false);
            } else if manual {
                self.sync_status = t("すでに最新です", "Already up to date").into();
            }
            return;
        }
        let first = self.s.sync_base.is_empty();
        let before = self.shared_doc();
        let mut base = if first { Self::default_doc() } else { serde_json::from_str(&self.s.sync_base).unwrap_or(Value::Null) };
        crate::merge::fill_ids(&mut base);
        let mut local = before.clone();
        let renamed = crate::merge::split_names(&base, &mut local, &remote);
        let merged = if first {
            // この端末で初めて同期する: 設定は相手に合わせ、この端末で足した線・銘柄・スクリプトなどは残す
            if local != base && local != remote {
                self.keep_backup();
                self.toast(t("初めての同期: この端末で足したものも残してまとめました。前の状態には、設定の「同期」から戻せます", "First sync: kept what you added here and merged it. Settings → Sync can restore the previous state"));
            }
            crate::merge::merge3(&base, &remote, &local)
        } else {
            crate::merge::merge3(&base, &local, &remote)
        };
        for (old, new) in &renamed {
            self.rename_refs(old, new);
            self.toast(format!("{old} → {new}: {}", t("ほかの端末にも同じ名前のスクリプトがあったので、この端末の方の名前を変えました", "another device has a script with this name, so the one here was renamed")));
        }
        if merged != before && !self.apply_shared(merged.clone()) {
            self.sync_status = t("同期先のデータを読めませんでした", "Could not read the synced data").into();
            return;
        }
        if merged == remote {
            self.set_synced(token, &remote);
            self.sync_status = format!("{when} {}", now_label(self.s.tz_min));
        } else {
            // 両方に変更があった: まとめたものを、今読んだ版の上に書く
            self.s.sync_token = token;
            self.s.sync_base = remote.to_string();
            self.s.sync_hash = hash_str(&remote.to_string());
            if let Some(target) = self.sync_target() {
                self.push_doc(&target, merged, false);
            }
            self.sync_status = format!("{} {}", t("ほかの端末の変更とまとめました", "Merged with other devices"), now_label(self.s.tz_min));
        }
    }

    /// ログインが切れた。同期の続き(土台)は残しておき、同じ人がログインし直したら続きから始める
    fn auth_lost(&mut self, backend: u8, why: String) {
        self.auth_busy = false;
        *self.session_slot(backend) = None;
        if backend == 1 {
            crate::set_session_cookie("");
        }
        self.auth_status = why.clone();
        self.toast(why);
    }

    fn on_auth(&mut self, backend: u8, res: Result<crate::cloud::Session, String>, now: f64) {
        self.auth_busy = false;
        if backend != self.s.sync_backend {
            // 頼んだあとで同期先を変えた。取り直した印だけ覚えておく
            if let (Ok(sess), true) = (res, self.session_slot(backend).is_some()) {
                *self.session_slot(backend) = Some(sess);
            }
            return;
        }
        match res {
            Ok(sess) => {
                let changed = self.s.sync_uid != sess.uid;
                if backend == 1 {
                    crate::set_session_cookie(&sess.id_token);
                }
                self.s.sync_uid = sess.uid.clone();
                *self.session_slot(backend) = Some(sess);
                self.auth_status.clear();
                (self.auth_fails, self.auth_next) = (0, 0.0);
                if changed {
                    self.sync_reset();
                }
                self.sync_pulled = false;
                self.sync_next = 0.0;
                // ログインの印がないと取れなかった値段を、取り直す
                self.hub.retry_failed();
            }
            Err(e) => {
                // 通信の失敗など: 間を空けて試し直す
                self.auth_fails += 1;
                self.auth_next = now + data::backoff(self.auth_fails);
                self.auth_status = e;
            }
        }
    }

    fn net_tick(&mut self, now: f64) {
        while let Ok(msg) = self.net.rx.try_recv() {
            match msg {
                NetMsg::Pulled(g, _) | NetMsg::Pushed(g, _) if g != self.net.sync_gen => {}
                NetMsg::Pulled(_, res) => {
                    self.sync_busy = false;
                    let manual = std::mem::take(&mut self.sync_manual);
                    match res {
                        Ok(Some((token, data))) => match self.unwrap_pulled(data) {
                            Some(data) => {
                                self.sync_pulled = true;
                                self.on_pulled(token.clone(), data, manual);
                                // 置き場がまだ平文なら、暗号化したもので置き直す(読めない中身だったときは、触らない)
                                if self.s.sync_seal.as_ref().is_some_and(|s| !s.seen) && !self.sync_busy && self.s.sync_token == token {
                                    self.sync_push(false);
                                }
                            }
                            None => {
                                // 開けるまでは何も書かない。ほかの端末が直すかもしれないので、ときどき見る
                                self.sync_pulled = false;
                                self.sync_next = now + 20.0;
                            }
                        },
                        Ok(None) => {
                            // 同期先にまだ何もない: この端末の中身を最初の版として置く
                            self.sync_pulled = true;
                            self.sync_lock = Lock::No;
                            self.s.sync_token.clear();
                            self.s.sync_base.clear();
                            if let Some(p) = self.pass_try.take() {
                                match Seal::create(&p) {
                                    Ok(s) => self.s.sync_seal = Some(s),
                                    Err(e) => self.sync_status = e,
                                }
                            }
                            if manual {
                                self.sync_status = t("同期先にはまだ何も保存されていません", "Nothing saved yet").into();
                            } else {
                                self.sync_push(false);
                            }
                        }
                        Err(e) => {
                            if e == t("ログインが切れました", "Signed out") {
                                self.expire_session();
                            }
                            self.sync_status = format!("{}: {e}", t("受け取れません", "Pull failed"));
                            self.sync_next = now + 20.0;
                        }
                    }
                }
                NetMsg::Pushed(_, res) => {
                    self.sync_busy = false;
                    let sent = self.sync_pending.take();
                    match res {
                        Ok(token) => {
                            if std::mem::take(&mut self.unseal) {
                                self.s.sync_seal = None;
                                self.toast(t("暗号化をやめました。同期先のデータは、これから暗号化されません", "Encryption is off. Synced data is no longer encrypted"));
                            } else if let Some(s) = self.s.sync_seal.as_mut() {
                                if !std::mem::replace(&mut s.seen, true) {
                                    self.toast(t("同期先のデータを暗号化しました。ほかの端末にも、同じ暗号の合言葉を入れてください", "Synced data is now encrypted. Enter the same passphrase on your other devices"));
                                }
                            }
                            self.sync_lock = Lock::No;
                            self.s.sync_token = token;
                            if let Some(doc) = sent {
                                let text = doc.to_string();
                                self.s.sync_hash = hash_str(&text);
                                self.s.sync_base = text;
                            }
                            self.sync_pulled = true;
                            self.sync_status = format!("{} {}", t("送りました", "Pushed"), now_label(self.s.tz_min));
                        }
                        Err(net::PushErr::Conflict) => {
                            // ほかの端末が先に書いていた。読み直してマージする
                            self.sync_pull(false);
                        }
                        Err(net::PushErr::Other(e)) => {
                            if e == t("ログインが切れました", "Signed out") {
                                self.expire_session();
                            }
                            self.sync_status = format!("{}: {e}", t("送れません", "Push failed"));
                            self.sync_next = now + 20.0;
                        }
                    }
                }
                NetMsg::Auth(b, res) => self.on_auth(b, res, now),
                NetMsg::AuthLost(b, e) => self.auth_lost(b, e),
                NetMsg::Hook(res) => match res {
                    Ok(()) => self.hook_status = format!("{} {}", t("送りました", "Sent"), now_label(self.s.tz_min)),
                    Err(e) => {
                        self.hook_status = format!("{}: {e}", t("送れませんでした", "Failed"));
                        self.toast(format!("{}: {e}", t("アラートの通知先に送れませんでした", "Could not reach the alert webhook")));
                    }
                },
                NetMsg::FbConfig(cfg) => {
                    // Firebase で配っているブラウザ版: 設定がまだ無ければ、置かれていた設定で Firebase に同期する
                    if let Some(cfg) = cfg {
                        if !self.s.fb.ready() {
                            self.s.fb = cfg;
                            self.s.sync_backend = 1;
                            self.sync_reset();
                        }
                    }
                }
                NetMsg::Mt5(res) => match res {
                    Ok(v) => {
                        self.mt5_err = None;
                        self.mt5_ea = v["ea"] == true;
                        let list: Vec<[String; 3]> = v["symbols"].as_array().map(|a| a.iter().map(|r| [0, 1, 2].map(|k| r[k].as_str().unwrap_or("").to_string())).filter(|r| !r[0].is_empty()).collect()).unwrap_or_default();
                        // MT5 を閉じているあいだは、前に受け取った一覧を残す
                        if !list.is_empty() || self.mt5_syms.is_empty() {
                            self.mt5_syms = list;
                        }
                    }
                    Err(e) => {
                        self.mt5_ea = false;
                        self.mt5_err = Some(e);
                    }
                },
                NetMsg::Bulk(res, asked) => {
                    let note = if asked { self.bulk_note.take() } else { None };
                    match res {
                        Ok(v) => {
                            self.bulk = Some(v);
                            if let Some(n) = note {
                                self.toast(n);
                            }
                        }
                        Err(e) if asked => self.toast(format!("{}: {e}", t("MT5 の取り寄せを頼めませんでした(sumi-serve が動いているか確かめてください)", "Could not reach sumi-serve for the MT5 download"))),
                        Err(_) => {}
                    }
                }
                NetMsg::Ai(res) => {
                    self.ai_busy = false;
                    match res {
                        Ok(v) if v["content"].as_array().is_some_and(|a| !a.is_empty()) => {
                            self.ai_view.push((false, net::reply_text(&v)));
                            self.ai_msgs.push(json!({ "role": "assistant", "content": v["content"] }));
                        }
                        other => {
                            // 送った質問を取り下げて、入力欄に戻す
                            self.ai_msgs.pop();
                            if let Some((_, q)) = self.ai_view.pop() {
                                self.ai_input = q;
                            }
                            self.ai_err = Some(match other {
                                Ok(v) => net::reply_text(&v),
                                Err(e) => e,
                            });
                        }
                    }
                }
            }
        }
        // Firebase・Supabase: トークンが切れる5分前に取り直す
        if !self.auth_busy && now >= self.auth_next && self.session().is_some_and(|s| s.exp_ms - crate::now_ms() < 5 * 60_000) {
            match self.sync_target() {
                Some(net::Target::Fire { cfg, session }) => {
                    self.auth_busy = true;
                    self.net.refresh(&cfg, &session);
                }
                Some(net::Target::Supa { cfg, session }) => {
                    self.auth_busy = true;
                    self.net.supa_refresh(&cfg, &session);
                }
                _ => {}
            }
        }
        // 自動同期: 変えたら送り、ほかの端末の変更は20秒ごとに見に行く
        if self.s.sync_manual_only || self.sync_busy || self.auth_busy || now < self.sync_next || self.sync_target().is_none() {
            return;
        }
        self.sync_next = now + 4.0;
        if !self.sync_pulled {
            self.sync_pull(false);
            return;
        }
        let doc = self.shared_doc();
        if hash_str(&doc.to_string()) != self.s.sync_hash {
            self.sync_push(false);
        } else if now >= self.sync_poll {
            self.sync_poll = now + 20.0;
            self.sync_pull(false);
        }
    }

    // ───────────── AI ─────────────
    /// 今見ているチャートを、AIに渡す文章にする(直近120本と指標の最新値)
    fn ai_context(&mut self) -> String {
        let tz = self.s.tz_min;
        let globals = self.s.global_inds.clone();
        let p = self.active();
        let key = (p.cfg.symbol.clone(), p.cfg.tf);
        let mut out = format!("symbol: {}\ntimeframe: {}\ntimes: UTC{:+}\n", data::display(&key.0), key.1.label(), tz as f64 / 60.0);
        let mut ind_lines = String::new();
        let p = self.active();
        for ind in globals.iter().chain(p.cfg.inds.iter()).filter(|i| i.shown(key.1)) {
            let Some(c) = p.cache.get(&ind.uid).filter(|c| c.err.is_none()) else { continue };
            let vals: Vec<String> = c.out.plots.iter().filter(|pl| matches!(pl.kind, sumi_core::PlotKind::Line | sumi_core::PlotKind::Histogram | sumi_core::PlotKind::Dots)).take(6).map(|pl| {
                let last: Vec<String> = pl.values.iter().rev().take(3).rev().map(|v| fmt_compact(*v)).collect();
                format!("{}=[{}]", if pl.name.is_empty() { "value" } else { &pl.name }, last.join(", "))
            }).collect();
            ind_lines.push_str(&format!("- {}: {}\n", c.name, vals.join("  ")));
        }
        let all = self.hub.feeds.get(&key).map(|f| &f.bars[..]).unwrap_or(&[]);
        // リプレイ中は、見えている所までだけを渡す
        let cut = self.replay.as_ref().map(|r| crate::chart::replay_bars(all, key.1, r.end, &key.0, &self.hub.feeds));
        let bars = cut.as_deref().unwrap_or(all);
        out.push_str(&format!("bars: last {} of {} loaded (oldest first)\ntime,open,high,low,close,volume\n", bars.len().min(120), bars.len()));
        for b in &bars[bars.len().saturating_sub(120)..] {
            out.push_str(&format!("{},{},{},{},{},{}\n", sumi_core::timefmt::fmt_full(b.t, tz), b.o, b.h, b.l, b.c, b.v));
        }
        if !ind_lines.is_empty() {
            out.push_str("indicators on the chart (last 3 values, oldest first):\n");
            out.push_str(&ind_lines);
        }
        out
    }

    fn ai_system(&self) -> String {
        format!(
            "You are the assistant built into Sumi Chart, a charting app for crypto, FX and stocks. The user is looking at a price chart and may attach its recent bars and indicator readings inside <chart_data> tags. Help them read it: describe the trend, notable levels, and what the indicators show, and explain concepts when asked. Ground every statement about the chart in the attached data, and say so plainly when the data is not enough to tell. You are not a financial adviser, so do not tell the user to buy, sell or size a position; describe scenarios and what would confirm or invalidate each instead. Reply in {lang}. Keep answers compact and use plain text without markdown tables, because the app shows your reply as plain text.\n\nWhen the user asks for a custom indicator, write it in Sumi Script (a subset of Pine Script) in one fenced code block so the app can save it. Supported: indicator(name, overlay=true|false); input.int / input.float / input.bool(default, title); the series open, high, low, close, volume, hl2, hlc3, ohlc4; history access like close[1]; var and := for state; if / else and for loops with indentation; the ternary operator; tuple assignment; ta.sma ema rma wma vwma hma stdev variance highest lowest sum change mom roc rsi atr tr macd bb stoch cci mfi obv vwap linreg supertrend dmi crossover crossunder cross barssince valuewhen rising falling; math.abs max min pow sqrt log exp round floor ceil; nz, na; plot(series, title, color=, linewidth=), hline(level), fill(plot1, plot2, color=), bgcolor(color), plotshape(condition, title, location=location.abovebar|location.belowbar, color=); color.red and similar, color.new(color, transparency). For a trading rule to backtest, start with strategy(name, overlay=true, initial_capital=, default_qty_type=strategy.percent_of_equity|strategy.fixed|strategy.cash, default_qty_value=, commission_value=percent) instead of indicator(), and use strategy.entry(id, strategy.long|strategy.short, limit=, stop=), strategy.close(id), strategy.close_all(), strategy.exit(id, from_entry, limit=, stop=), strategy.position_size, strategy.position_avg_price; market orders fill at the next bar's open and there is no pyramiding. Not supported: trailing stops, slippage, qty on close/exit, request.security, arrays, labels, tables.\n\nExample:\n{example}",
            lang = t("Japanese", "English"),
            example = EXAMPLES[3].1,
        )
    }

    fn ai_send(&mut self) {
        let q = self.ai_input.trim().to_string();
        if q.is_empty() || self.ai_busy || self.s.ai_key.trim().is_empty() {
            return;
        }
        let text = if self.ai_attach { format!("{q}\n\n<chart_data>\n{}</chart_data>", self.ai_context()) } else { q.clone() };
        self.ai_msgs.push(json!({ "role": "user", "content": text }));
        self.ai_view.push((true, q));
        self.ai_input.clear();
        self.ai_err = None;
        self.ai_busy = true;
        let sys = self.ai_system();
        self.net.ask(&self.s.ai_key, &self.s.ai_model, &sys, &self.ai_msgs);
    }

    fn handle_drops(&mut self, ctx: &egui::Context) {
        let files = ctx.input(|i| i.raw.dropped_files.clone());
        for f in files {
            let name = f.path().file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "data".to_string());
            #[cfg(not(target_arch = "wasm32"))]
            match f.bytes() {
                Ok(bytes) => self.open_csv(&name, &bytes),
                Err(e) => self.toast(format!("{name}: {e}")),
            }
            // ブラウザでは中身を後から受け取る
            #[cfg(target_arch = "wasm32")]
            {
                let tx = self.csv_tx.clone();
                let ctx = ctx.clone();
                wasm_bindgen_futures::spawn_local(async move {
                    if let Ok(bytes) = f.bytes_async().await {
                        let _ = tx.send((name, bytes));
                        ctx.request_repaint();
                    }
                });
            }
        }
        while let Ok((name, bytes)) = self.csv_rx.try_recv() {
            self.open_csv(&name, &bytes);
        }
    }

    fn export_csv(&mut self) {
        let tz = self.s.tz_min;
        let p = self.active();
        let key = (p.cfg.symbol.clone(), p.cfg.tf);
        let Some(bars) = self.hub.feeds.get(&key).map(|f| &f.bars).filter(|b| !b.is_empty()) else { return self.toast(t("書き出す足がありません", "No bars to export")) };
        let mut out = String::from("time,open,high,low,close,volume\n");
        for b in bars.iter() {
            out.push_str(&format!("{},{},{},{},{},{}\n", sumi_core::timefmt::fmt_iso(b.t, tz), b.o, b.h, b.l, b.c, b.v));
        }
        let name = crate::files::clean_name(&format!("{}_{}.csv", data::display(&key.0), key.1.label()));
        self.saved_note(crate::files::save(&name, "text/csv", out.as_bytes()));
    }

    // ───────────── 元に戻す ─────────────
    fn snapshot(&self) -> String {
        let cfgs: Vec<&PaneCfg> = self.panes.iter().map(|p| &p.cfg).collect();
        let drawings: std::collections::BTreeMap<&String, &Vec<Drawing>> = self.s.drawings.iter().filter(|(_, v)| !v.is_empty()).collect();
        json!({ "drawings": drawings, "panes": cfgs, "global_inds": self.s.global_inds, "layout": self.s.layout }).to_string()
    }

    fn restore(&mut self, snap: &str) {
        #[derive(Deserialize)]
        struct Snap {
            drawings: HashMap<String, Vec<Drawing>>,
            panes: Vec<PaneCfg>,
            global_inds: Vec<IndCfg>,
            layout: usize,
        }
        let Ok(Snap { drawings: dr, panes: cfgs, global_inds: gl, layout }) = serde_json::from_str(snap) else { return };
        let picked = self.selected.take().and_then(|(s, k)| Some((self.s.drawings.get(&s)?.get(k)?.id, s)));
        self.s.drawings = dr;
        self.s.global_inds = gl;
        if cfgs.len() == self.panes.len() {
            for (p, c) in self.panes.iter_mut().zip(cfgs) {
                if p.cfg.symbol != c.symbol || p.cfg.tf != c.tf {
                    p.reset_view();
                }
                p.cfg = c;
            }
        } else if !cfgs.is_empty() {
            self.panes = cfgs.into_iter().map(Pane::new).collect();
        }
        self.set_layout(layout.min(LAYOUTS.len() - 1));
        // 同じ描画が残っていれば、選んだままにする(設定の窓を開いたまま、色を戻せるように)
        self.selected = picked.and_then(|(id, s)| self.s.drawings.get(&s)?.iter().position(|d| d.id == id).map(|k| (s, k)));
        self.pending.clear();
        self.ind_settings = None;
    }

    /// ほかの端末の変更を受け取ったとき、控えの方にも同じ変更を足す。
    /// 足さないと、あとで「元に戻す」を押したときに、ほかの端末の変更まで消える
    fn rebase_history(&mut self, before: &str) {
        let parse = |s: &str| serde_json::from_str::<Value>(s).unwrap_or(Value::Null);
        let (b, n) = (parse(before), parse(&self.snap_cur));
        if b == n || b.is_null() {
            return;
        }
        for s in self.undo.iter_mut().chain(self.redo.iter_mut()) {
            *s = crate::merge::merge3(&b, &parse(s), &n).to_string();
        }
    }

    /// 変わっていたら控えを1つ積む
    fn snap_commit(&mut self) {
        let s = self.snapshot();
        if self.snap_cur.is_empty() {
            self.snap_cur = s;
        } else if s != self.snap_cur {
            self.undo.push(std::mem::replace(&mut self.snap_cur, s));
            if self.undo.len() > 80 {
                self.undo.remove(0);
            }
            self.redo.clear();
        }
    }

    fn step_history(&mut self, redo: bool) {
        if !redo {
            self.snap_commit();
        }
        let Some(s) = (if redo { self.redo.pop() } else { self.undo.pop() }) else { return };
        let cur = std::mem::take(&mut self.snap_cur);
        if redo { self.undo.push(cur) } else { self.redo.push(cur) }
        self.restore(&s);
        // 戻した直後の状態を基準にする(並び順の違いで「変わった」と見なさないように)
        self.snap_cur = self.snapshot();
    }

    fn undo_tick(&mut self, ctx: &egui::Context, now: f64) {
        if now >= self.snap_next && !ctx.input(|i| i.pointer.any_down()) {
            self.snap_next = now + 0.3;
            self.snap_commit();
        }
        self.undo_keys(ctx);
    }

    /// ⌘/Ctrl+Z と、道具を選ぶキー。別ウィンドウの中でも効くよう、窓ごとに呼ぶ
    fn undo_keys(&mut self, ctx: &egui::Context) {
        if !ctx.egui_wants_keyboard_input() {
            let (z, y, shift) = ctx.input(|i| (i.modifiers.command && i.key_pressed(egui::Key::Z), i.modifiers.command && i.key_pressed(egui::Key::Y), i.modifiers.shift));
            if z || y {
                self.step_history(y || shift);
            }
        }
        self.tool_keys(ctx);
    }

    /// ドロップされたファイル。指標スクリプトらしければスクリプトとして、そうでなければ足データとして開く
    fn open_csv(&mut self, name: &str, bytes: &[u8]) {
        let text = String::from_utf8_lossy(bytes);
        if text.contains("indicator(") || text.contains("study(") || text.contains("strategy(") {
            self.script_sel = self.add_script(name, text);
            let nm = self.s.scripts[self.script_sel].name.clone();
            self.show_scripts = true;
            self.toast(format!("{nm}: {}", t("スクリプトとして取り込みました", "imported as a script")));
            return;
        }
        let bars = sumi_core::parse_csv(&text);
        if bars.len() < 2 {
            self.toast(format!("{name}: {}", t("足データとして読めませんでした(日時,始値,高値,安値,終値[,出来高])", "could not read as OHLC data")));
            return;
        }
        let n = bars.len();
        let sym = self.hub.add_csv(name, bars);
        self.set_symbol(&sym);
        self.toast(format!("{name}: {n} {}", t("本を読み込みました", "bars loaded")));
    }

    fn check_alerts(&mut self, now: f64, now_ms: i64, ctx: &egui::Context) {
        let mut fired = Vec::new();
        for a in self.s.alerts.iter_mut().filter(|a| a.active) {
            let tf = self.panes.iter().find(|p| p.cfg.symbol == a.symbol).map(|p| p.cfg.tf).unwrap_or(Tf::M1);
            let key = (a.symbol.clone(), tf);
            self.hub.ensure(&key, now);
            let Some(price) = self.hub.feeds.get(&key).and_then(|f| f.bars.last()).map(|b| b.c) else { continue };
            let hit = match a.cond {
                AlertCond::Above => price >= a.price,
                AlertCond::Below => price <= a.price,
                AlertCond::Cross => crossed(a.last, price, a.price),
            };
            a.last = Some(price);
            if hit {
                a.active = false;
                a.fired_at = Some(now_ms);
                if self.s.alert_webhook.trim().starts_with("http") {
                    let text = format!("{} {} {} ({} {})", data::display(&a.symbol), t("アラート", "alert"), fmt_price(a.price), t("現在", "now"), fmt_price(price));
                    self.net.hook(&self.s.alert_webhook, &text, json!({ "symbol": data::display(&a.symbol), "alert_price": a.price, "price": price, "time": now_ms }));
                }
                fired.push(format!("{}  {} {}  ({} {})", data::display(&a.symbol), t("アラート", "alert"), fmt_price(a.price), t("現在", "now"), fmt_price(price)));
            }
        }
        if !fired.is_empty() {
            ctx.send_viewport_cmd(egui::ViewportCommand::RequestUserAttention(egui::UserAttentionType::Informational));
        }
        for m in fired {
            self.toast(m);
        }
    }

    // ───────────── 上のバー ─────────────
    /// 幅に入る分だけを並べ、入らないものは右端の「メニュー」に入れる。どの幅でも、全部の機能に届く
    fn toolbar(&mut self, ui: &mut Ui, th: &Theme) {
        ui.horizontal_centered(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
                // 題字
                let (r, _) = ui.allocate_exact_size(vec2(22.0, 22.0), Sense::hover());
                ui.painter().rect_filled(r.shrink(1.0), 2.0, th.up);
                ui.painter().text(r.center(), Align2::CENTER_CENTER, t("墨", "S"), egui::FontId::proportional(13.0), Color32::WHITE);
                ui.add_space(4.0);
            let pad = 2.0 * ui.spacing().button_padding.x + 4.0;
            let cur = data::display(&self.active().cfg.symbol).to_string();
            let edit = ui.add(egui::TextEdit::singleline(&mut self.sym_input).desired_width(if self.narrow { 92.0 } else { 118.0 }).hint_text(t("銘柄  例: 7203 / USDJPY", "Symbol")));
            let over = self.pop_over("sym", ui.ctx());
            if edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                let v = self.sym_input.clone();
                self.set_symbol(&v);
            } else if !edit.has_focus() && !over {
                self.sym_input = cur.clone();
            }
            let q = if self.sym_input != cur { self.sym_input.clone() } else { String::new() };
            if let Some(sym) = self.sym_popup(ui, &edit, "sym", &q, th) {
                self.set_symbol(&sym);
                self.sym_input = data::display(&sym).to_string();
                ui.memory_mut(|m| m.surrender_focus(edit.id));
            }
            edit.on_hover_text(t("暗号資産: BTCUSDT / 日本株: 7203 / 米国株: AAPL / FX: USDJPY / 指数: 日経, SP500", "Crypto: BTCUSDT · JP stocks: 7203 · US: AAPL · FX: USDJPY"));
            // 使う順に、入るところまで選ぶ
            let font = egui::TextStyle::Button.resolve(ui.style());
            let w = |s: &str| ui.painter().layout_no_wrap(s.to_string(), font.clone(), Color32::WHITE).size().x + pad;
            let mut room = ui.available_width() - w(t("メニュー", "Menu")) - 18.0;
            let mut shown = Vec::new();
            let mut rest = false;
            for b in Bar::ORDER {
                let need = match b {
                    Bar::Undo => 52.0,
                    Bar::QuickTf => Tf::QUICK.iter().map(|t| w(t.label())).sum::<f32>() + 8.0,
                    _ => w(&self.bar_label(b)),
                };
                if need <= room && !rest {
                    room -= need;
                    shown.push(b);
                } else if b != Bar::QuickTf {
                    rest = true;
                }
            }
            let quick = shown.contains(&Bar::QuickTf);
            let mut seps = 0;
            for b in Bar::LEFT {
                if !shown.contains(&b) || (b == Bar::Tf && quick) {
                    continue;
                }
                if matches!(b, Bar::Kind | Bar::Layout) && room > 16.0 * (seps + 1) as f32 {
                    ui.separator();
                    seps += 1;
                }
                self.bar_item(ui, th, b);
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if rest {
                    sticky_menu(ui, t("メニュー", "Menu"), |ui| {
                        ui.set_min_width(170.0);
                        if self.narrow || self.coarse {
                            ui.spacing_mut().interact_size.y = 32.0;
                            ui.spacing_mut().button_padding.y = 7.0;
                        }
                        for b in Bar::LEFT.into_iter().chain(Bar::RIGHT) {
                            if !shown.contains(&b) && b != Bar::QuickTf && self.bar_item(ui, th, b) {
                                ui.close();
                            }
                        }
                    });
                }
                for b in Bar::RIGHT {
                    if shown.contains(&b) {
                        self.bar_item(ui, th, b);
                    }
                }
            });
        });
    }

    fn bar_label(&mut self, b: Bar) -> String {
        match b {
            Bar::QuickTf | Bar::Undo => String::new(),
            Bar::Tf => self.active().cfg.tf.label().into(),
            Bar::Kind => self.active().cfg.kind.name().into(),
            Bar::Inds => t("指標", "Indicators").into(),
            Bar::Scripts => t("スクリプト", "Scripts").into(),
            Bar::Compare => match self.active().cfg.compare.len() {
                0 => t("比較", "Compare").into(),
                n => format!("{} {n}", t("比較", "Compare")),
            },
            Bar::Replay => t("リプレイ", "Replay").into(),
            Bar::Range => t("期間", "Range").into(),
            Bar::Save => t("保存", "Save").into(),
            Bar::Layout => format!("{} {}×{}", t("分割", "Layout"), LAYOUTS[self.s.layout].0, LAYOUTS[self.s.layout].1),
            Bar::Theme => if self.s.theme == ThemeKind::Sumi { t("和紙", "Light") } else { t("墨", "Dark") }.into(),
            Bar::List => t("リスト", "Watchlist").into(),
            Bar::Ai => "AI".into(),
            Bar::Tester => t("検証", "Tester").into(),
            Bar::Mt5 => "MT5".into(),
            Bar::Lot => t("ロット計算", "Lot size").into(),
            Bar::Screener => t("スクリーナー", "Screener").into(),
            Bar::Settings => t("設定", "Settings").into(),
        }
    }

    /// バーの項目を1つ描く(「メニュー」の中でも同じものを使う)。押してすぐ済む項目が押されたら true
    fn bar_item(&mut self, ui: &mut Ui, th: &Theme, b: Bar) -> bool {
        let mut done = false;
        match b {
            Bar::QuickTf => {
                let cur_tf = self.active().cfg.tf;
                for tf in Tf::QUICK {
                    if ui.selectable_label(cur_tf == tf, tf.label()).clicked() {
                        self.set_tf(tf);
                    }
                }
                let other = if Tf::QUICK.contains(&cur_tf) { "…" } else { cur_tf.label() };
                self.tf_menu(ui, other);
            }
            Bar::Tf => {
                let label = self.active().cfg.tf.label();
                self.tf_menu(ui, label);
            }
            Bar::Kind => {
                let kind = self.active().cfg.kind;
                ui.menu_button(kind.name(), |ui| {
                    for k in ChartKind::ALL {
                        if ui.selectable_label(kind == k, k.name()).clicked() {
                            self.active().cfg.kind = k;
                            ui.close();
                        }
                    }
                });
            }
            Bar::Inds => {
                if ui.selectable_label(self.show_inds, t("指標", "Indicators")).clicked() {
                    self.show_inds = !self.show_inds;
                    done = true;
                }
            }
            Bar::Scripts => {
                if ui.selectable_label(self.show_scripts, t("スクリプト", "Scripts")).clicked() {
                    self.show_scripts = !self.show_scripts;
                    done = true;
                }
            }
            Bar::Compare => {
                let n_cmp = self.active().cfg.compare.len();
                sticky_menu(ui, if n_cmp > 0 { format!("{} {n_cmp}", t("比較", "Compare")) } else { t("比較", "Compare").to_string() }, |ui| {
                    ui.set_min_width(210.0);
                    ui.set_max_width(240.0);
                    ui.label(egui::RichText::new(t("同じチャートに重ねて比べる銘柄", "Symbols to overlay on this chart")).color(th.dim).size(11.5));
                    let r = ui.add(egui::TextEdit::singleline(&mut self.cmp_input).desired_width(f32::INFINITY).hint_text(t("銘柄を入れて Enter", "Symbol + Enter")));
                    if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                        let sym = data::resolve(&self.cmp_input);
                        let p = self.active();
                        if !sym.is_empty() && sym != p.cfg.symbol && !p.cfg.compare.contains(&sym) && p.cfg.compare.len() < 6 {
                            p.cfg.compare.push(sym);
                        }
                        self.cmp_input.clear();
                    }
                    let mut del = None;
                    for (k, c) in self.active().cfg.compare.iter().enumerate() {
                        ui.horizontal(|ui| {
                            if ui.small_button("×").clicked() {
                                del = Some(k);
                            }
                            ui.label(data::display(c));
                        });
                    }
                    if let Some(k) = del {
                        self.active().cfg.compare.remove(k);
                    }
                    let cur = self.active().cfg.symbol.clone();
                    let cands: Vec<String> = self.watch().iter().filter(|s| **s != cur && !self.panes[self.s.active.min(self.panes.len() - 1)].cfg.compare.contains(s)).take(8).cloned().collect();
                    if !cands.is_empty() {
                        ui.separator();
                        ui.label(egui::RichText::new(t("リストから選ぶ", "From the watchlist")).color(th.dim).size(11.5));
                        for c in cands {
                            if ui.button(data::display(&c)).clicked() && self.active().cfg.compare.len() < 6 {
                                self.active().cfg.compare.push(c);
                            }
                        }
                    }
                });
            }
            Bar::Replay => {
                let was = self.replay.is_some();
                if ui.selectable_label(self.replay.is_some(), t("リプレイ", "Replay")).on_hover_text(t("過去のある時点に戻して、1本ずつ進めて見る", "Go back in time and step forward bar by bar")).clicked() {
                    if self.replay.is_some() {
                        self.replay = None;
                    } else {
                        let p = self.active();
                        let key = (p.cfg.symbol.clone(), p.cfg.tf);
                        if let Some(bars) = self.hub.feeds.get(&key).map(|f| &f.bars).filter(|b| b.len() > 2) {
                            let end = key.1.end(bars[bars.len().saturating_sub(101).max(1)].t);
                            self.replay = Some(Replay { end, playing: false, speed: 2.0, next: 0.0 });
                        }
                    }
                }
                // 押したときだけ閉じる
                done = self.replay.is_some() != was;
            }
            Bar::Range => {
                ui.menu_button(t("期間", "Range"), |ui| {
                    const D: i64 = 86_400_000;
                    let now = crate::now_ms();
                    let dt = sumi_core::timefmt::to_datetime(now, self.s.tz_min);
                    let ytd = ((dt.month as i64 - 1) * 30 + dt.day as i64 + 2) * D;
                    for (label, span, tf) in [
                        (t("1日", "1D"), D, Tf::M5),
                        (t("5日", "5D"), 5 * D, Tf::M15),
                        (t("1ヶ月", "1M"), 31 * D, Tf::H1),
                        (t("3ヶ月", "3M"), 92 * D, Tf::H4),
                        (t("6ヶ月", "6M"), 183 * D, Tf::D1),
                        (t("年初来", "YTD"), ytd, Tf::D1),
                        (t("1年", "1Y"), 366 * D, Tf::D1),
                        (t("5年", "5Y"), 1827 * D, Tf::W1),
                        (t("すべて", "All"), i64::MAX / 4, Tf::Mo1),
                    ] {
                        if ui.button(format!("{label}   ({})", tf.label())).clicked() {
                            self.set_tf(tf);
                            self.active().want_range = Some(span);
                            ui.close();
                        }
                    }
                });
            }
            Bar::Save => {
                ui.menu_button(t("保存", "Save"), |ui| {
                    if ui.button(t("チャートの画像 (PNG)", "Chart image (PNG)")).clicked() {
                        self.shot = Some(Shot { wait: 2, got: None, sent: false, frames: 0 });
                        ui.close();
                    }
                    if ui.button(t("足のデータ (CSV)", "Bars (CSV)")).clicked() {
                        self.export_csv();
                        ui.close();
                    }
                });
            }
            Bar::Undo => {
                if egui::containers::menu::is_in_menu(ui) {
                    for redo in [false, true] {
                        let on = if redo { !self.redo.is_empty() } else { !self.undo.is_empty() };
                        if ui.add_enabled(on, egui::Button::new(if redo { t("やり直す", "Redo") } else { t("元に戻す", "Undo") })).clicked() {
                            self.step_history(redo);
                            done = true;
                        }
                    }
                    return done;
                }
                for redo in [false, true] {
                    let enabled = if redo { !self.redo.is_empty() } else { !self.undo.is_empty() };
                    let (r, resp) = ui.allocate_exact_size(vec2(22.0, 22.0), if enabled { Sense::click() } else { Sense::hover() });
                    let col = if !enabled { th.dim.gamma_multiply(0.45) } else if resp.hovered() { th.text } else { th.dim };
                    if enabled && resp.hovered() {
                        ui.painter().rect_filled(r, 2.0, th.raised);
                    }
                    // 曲がった矢印
                    let sx = if redo { -1.0 } else { 1.0 };
                    let c = r.center() + vec2(0.0, 1.0);
                    let arc: Vec<Pos2> = (0..=10).map(|k| {
                        let a = std::f32::consts::PI * (1.0 + 1.25 * k as f32 / 10.0);
                        c + vec2(sx * 5.5 * a.cos(), 5.5 * a.sin())
                    }).collect();
                    let tip = arc[0];
                    ui.painter().line(arc, Stroke::new(1.5, col));
                    ui.painter().line_segment([tip, tip + vec2(sx * 4.5, -1.0)], Stroke::new(1.5, col));
                    ui.painter().line_segment([tip, tip + vec2(-sx, -4.5)], Stroke::new(1.5, col));
                    if resp.clicked() {
                        self.step_history(redo);
                    }
                    resp.on_hover_text(if redo { t("やり直す (Ctrl/⌘+Shift+Z)", "Redo (Ctrl/⌘+Shift+Z)") } else { t("元に戻す (Ctrl/⌘+Z)", "Undo (Ctrl/⌘+Z)") });
                }
            }
            Bar::Layout => {
                let (c, r) = LAYOUTS[self.s.layout];
                sticky_menu(ui, format!("{} {}×{}", t("分割", "Layout"), c, r), |ui| {
                    for (k, (c, r)) in LAYOUTS.iter().enumerate() {
                        let (rect, resp) = ui.allocate_exact_size(vec2(120.0, 26.0), Sense::click());
                        if resp.hovered() || k == self.s.layout {
                            ui.painter().rect_filled(rect, 2.0, th.raised);
                        }
                        let g = Rect::from_min_size(rect.left_top() + vec2(6.0, 4.0), vec2(28.0, 18.0));
                        for i in 0..c * r {
                            let cell = Rect::from_min_size(g.left_top() + vec2((i % c) as f32 * g.width() / *c as f32, (i / c) as f32 * g.height() / *r as f32), vec2(g.width() / *c as f32, g.height() / *r as f32));
                            ui.painter().rect_stroke(cell.shrink(0.5), 0.0, Stroke::new(1.0, th.dim), StrokeKind::Inside);
                        }
                        ui.painter().text(pos2(g.right() + 10.0, rect.center().y), Align2::LEFT_CENTER, format!("{} {}", c * r, t("画面", "charts")), egui::FontId::proportional(12.5), th.text);
                        if resp.clicked() {
                            self.set_layout(k);
                            ui.close();
                        }
                    }
                    ui.separator();
                    ui.checkbox(&mut self.s.sync_cross, t("十字線を連動", "Sync crosshair"));
                    ui.checkbox(&mut self.s.hide_legend, t("指標の凡例を隠す", "Hide indicator legend"));
                    ui.checkbox(&mut self.s.sync_symbol, t("銘柄を連動", "Sync symbol"));
                    ui.checkbox(&mut self.s.sync_tf, t("時間足を連動", "Sync timeframe"));
                    if self.panes.len() > 1 {
                        ui.separator();
                        if ui.button(t("この画面の指標をすべての画面にそろえる", "Copy this chart's indicators to all")).clicked() {
                            let src = self.active().cfg.inds.clone();
                            let act = self.s.active;
                            for i in 0..self.panes.len() {
                                if i != act {
                                    let mut inds = src.clone();
                                    for ind in &mut inds {
                                        ind.uid = fresh_uid(&mut self.s.next_uid);
                                    }
                                    self.panes[i].cfg.inds = inds;
                                }
                            }
                            ui.close();
                        }
                        if ui.button(t("区切りを均等に戻す", "Reset divider positions")).clicked() {
                            self.s.col_w.clear();
                            self.s.row_h.clear();
                            ui.close();
                        }
                        ui.label(egui::RichText::new(t("画面右上の点々をつかんで動かすと入れ替え。\n画面の境目は引っぱって幅を変えられます。", "Drag the dots at a chart's top right to swap.\nDrag the borders between charts to resize.")).color(th.dim).size(11.0));
                    }
                });
            }
            Bar::Theme => {
                let label = self.bar_label(b);
                if ui.button(label).clicked() {
                    self.s.theme = if self.s.theme == ThemeKind::Sumi { ThemeKind::Washi } else { ThemeKind::Sumi };
                    done = true;
                }
            }
            Bar::List => {
                // 狭い画面ではチャートの代わりに全面で出すので、開いているかを別に覚える
                let on = if self.narrow { &mut self.side_sheet } else { &mut self.s.show_side };
                if ui.selectable_label(*on, t("リスト", "Watchlist")).clicked() {
                    *on = !*on;
                    done = true;
                }
            }
            Bar::Ai | Bar::Tester | Bar::Mt5 | Bar::Screener | Bar::Lot | Bar::Settings => {
                let (flag, label, tip) = match b {
                    Bar::Ai => (&mut self.show_ai, "AI", t("今のチャートについて Claude に聞く", "Ask Claude about this chart")),
                    Bar::Tester => (&mut self.show_bt, t("検証", "Tester"), t("売買の決まり(ストラテジー)を過去の値動きで試す", "Backtest a strategy on past bars")),
                    Bar::Mt5 => (&mut self.show_mt5, "MT5", t("MetaTrader 5 の銘柄(FX・株・指数など)とつなぐ", "Connect MetaTrader 5 symbols (FX, stocks, indices…)")),
                    Bar::Screener => (&mut self.show_screener, t("スクリーナー", "Screener"), t("リストの銘柄を、RSIや移動平均との位置で並べ替え・絞り込み", "Sort and filter list symbols by RSI and moving averages")),
                    Bar::Lot => (&mut self.show_lot, t("ロット計算", "Lot size"), t("許せる損失と損切りの位置から、ロット数・pips・損益を出す(注文はしません)", "Lot size, pips and P/L from your risk and stop (no orders are sent)")),
                    _ => (&mut self.show_settings, t("設定", "Settings"), t("配色・同期・アラートの通知先など", "Theme, sync, alert webhook…")),
                };
                if ui.selectable_label(*flag, label).on_hover_text(tip).clicked() {
                    *flag = !*flag;
                    done = true;
                }
            }
        }
        done
    }

    fn tf_menu(&mut self, ui: &mut Ui, label: &str) {
        let cur_tf = self.active().cfg.tf;
        ui.menu_button(label, |ui| {
            for tf in Tf::ALL {
                if ui.selectable_label(cur_tf == tf, tf.label()).clicked() {
                    self.set_tf(tf);
                    ui.close();
                }
            }
        });
    }

    /// 画像の保存。メニューや窓が写らないよう、隠してから撮る
    fn shot_tick(&mut self, ctx: &egui::Context) {
        let Some(s) = &mut self.shot else { return };
        ctx.request_repaint();
        s.frames += 1;
        if !s.sent {
            if s.wait > 0 {
                s.wait -= 1;
                return;
            }
            let (tx, rx) = std::sync::mpsc::channel();
            s.got = Some(rx);
            s.sent = true;
            ctx.request_screenshot(move |img| {
                let _ = tx.send(img);
            });
            return;
        }
        let img = s.got.as_ref().and_then(|r| r.try_recv().ok());
        if img.is_none() && s.frames < 240 {
            return;
        }
        self.shot = None;
        let Some(img) = img else { return self.toast(t("画像を撮れませんでした", "Could not capture the chart")) };
        let png = crate::files::png_of(&img, self.chart_rect, ctx.pixels_per_point());
        let key = (self.active().cfg.symbol.clone(), self.active().cfg.tf);
        let d = sumi_core::timefmt::to_datetime(crate::now_ms(), self.s.tz_min);
        let name = crate::files::clean_name(&format!("{}_{}_{:04}{:02}{:02}-{:02}{:02}.png", data::display(&key.0), key.1.label(), d.year, d.month, d.day, d.hour, d.min));
        self.saved_note(crate::files::save(&name, "image/png", &png));
    }

    fn saved_note(&mut self, res: Result<String, String>) {
        match res {
            Ok(at) => self.toast(format!("{} {at}", t("保存しました:", "Saved:"))),
            Err(e) => self.toast(format!("{}: {e}", t("保存できませんでした", "Could not save"))),
        }
    }

    /// Esc で、開いている窓を1つ閉じる。描いている途中のときは、描くのをやめる方に使う
    fn close_by_esc(&mut self, ctx: &egui::Context) {
        if self.tool != Tool::Cursor || !self.pending.is_empty() || ctx.egui_wants_keyboard_input() || egui::Popup::is_any_open(ctx) {
            return;
        }
        if !ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            return;
        }
        if self.ind_settings.take().is_some() || std::mem::take(&mut self.draw_cfg) {
            return;
        }
        for f in [&mut self.show_settings, &mut self.show_inds, &mut self.show_scripts, &mut self.show_ai, &mut self.show_mt5, &mut self.show_bt, &mut self.show_screener, &mut self.show_lot, &mut self.side_sheet] {
            if *f {
                *f = false;
                return;
            }
        }
    }

    // ───────────── 右の銘柄リストとアラート ─────────────
    fn side(&mut self, ui: &mut Ui, th: &Theme) {
        ui.add_space(4.0);
        self.s.list_sel = self.s.list_sel.min(self.s.lists.len() - 1);
        let sel = self.s.list_sel;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            let w = (ui.available_width() - 34.0).max(60.0);
            let mut dl = None;
            // リストが何十個あっても選べるように、背を高くして名前で絞り込めるようにする
            let r = egui::ComboBox::from_id_salt("lists").width(w).height(560.0).selected_text(self.s.lists[sel].name.clone()).show_ui(ui, |ui| {
                let f = ui.add(egui::TextEdit::singleline(&mut self.list_filter).desired_width(f32::INFINITY).hint_text(t("リストを名前で探す", "Filter lists")));
                if self.list_filter.is_empty() && !f.has_focus() {
                    f.request_focus();
                }
                let q = self.list_filter.to_lowercase();
                for (k, l) in self.s.lists.iter().enumerate() {
                    if !(q.is_empty() || l.name.to_lowercase().contains(&q)) {
                        continue;
                    }
                    // 右端のボタンで、そのリストの銘柄をまとめて取り寄せる
                    let n_mt5 = l.symbols.iter().filter(|s| data::source(s) == "MT5").count();
                    ui.allocate_ui_with_layout(vec2(ui.available_width(), 22.0), egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let (r, resp) = ui.allocate_exact_size(vec2(22.0, 22.0), Sense::click());
                        let hot = resp.hovered();
                        if hot {
                            ui.painter().rect_filled(r, 3.0, th.raised);
                        }
                        let col = if n_mt5 == 0 { th.dim.gamma_multiply(0.5) } else if hot { th.accent } else { th.dim };
                        let st = Stroke::new(1.5, col);
                        let c = r.center();
                        let p = ui.painter();
                        p.line_segment([c + vec2(0.0, -6.0), c + vec2(0.0, 2.0)], st);
                        p.line_segment([c + vec2(-3.5, -1.5), c + vec2(0.0, 2.0)], st);
                        p.line_segment([c + vec2(3.5, -1.5), c + vec2(0.0, 2.0)], st);
                        p.line_segment([c + vec2(-6.0, 1.0), c + vec2(-6.0, 5.5)], st);
                        p.line_segment([c + vec2(-6.0, 5.5), c + vec2(6.0, 5.5)], st);
                        p.line_segment([c + vec2(6.0, 5.5), c + vec2(6.0, 1.0)], st);
                        if resp.clicked() {
                            dl = Some(k);
                        }
                        resp.on_hover_text(if n_mt5 == 0 {
                            t("MT5 の銘柄がないので、まとめて取るものはありません", "No MT5 symbols to download").to_string()
                        } else {
                            format!("{} {n_mt5} {}", t("このリストの MT5", "Download the full history of"), t("銘柄の過去の足を、まとめて取り寄せる", "MT5 symbols in this list"))
                        });
                        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                            ui.selectable_value(&mut self.s.list_sel, k, format!("{}  ({})", l.name, l.symbols.len()));
                        });
                    });
                }
            });
            if r.inner.is_none() && !self.list_filter.is_empty() {
                self.list_filter.clear();
            }
            if let Some(k) = dl {
                self.download_list(k, ui.input(|i| i.time));
            }
            ui.menu_button("…", |ui| {
                if ui.button(t("新しいリスト", "New list")).clicked() {
                    let name = format!("{} {}", t("リスト", "List"), self.s.lists.len() + 1);
                    self.s.lists.push(WatchList { name: name.clone(), symbols: Vec::new() });
                    self.s.list_sel = self.s.lists.len() - 1;
                    self.list_rename = Some(name);
                    ui.close();
                }
                if ui.button(t("名前を変える", "Rename")).clicked() {
                    self.list_rename = Some(self.s.lists[sel].name.clone());
                    ui.close();
                }
                if ui.button(t("銘柄をまとめて指定…", "Add many symbols…")).clicked() {
                    self.list_paste = Some(String::new());
                    ui.close();
                }
                if ui.button(t("銘柄を指定してダウンロード…", "Download symbols…")).clicked() {
                    self.list_paste = Some(String::new());
                    ui.close();
                }
                if ui.button(t("このリストを全部ダウンロード", "Download this whole list")).clicked() {
                    let now = ui.input(|i| i.time);
                    self.download_list(sel, now);
                    ui.close();
                }
                if ui.button(t("今の画面の銘柄をまとめて追加", "Add all open charts")).clicked() {
                    let syms: Vec<String> = self.panes.iter().map(|p| p.cfg.symbol.clone()).collect();
                    self.add_to_list(sel, syms);
                    ui.close();
                }
                if self.s.lists.len() > 1 && ui.button(t("このリストを消す", "Delete this list")).clicked() {
                    self.s.lists.remove(sel);
                    self.s.list_sel = 0;
                    ui.close();
                }
            });
        });
        let sel = self.s.list_sel.min(self.s.lists.len() - 1);
        if let Some(buf) = &mut self.list_rename {
            let r = ui.add(egui::TextEdit::singleline(buf).desired_width(f32::INFINITY).hint_text(t("リストの名前を入れて Enter", "List name + Enter")));
            if r.lost_focus() {
                if !buf.trim().is_empty() {
                    self.s.lists[sel].name = buf.trim().to_string();
                }
                self.list_rename = None;
            } else if !r.has_focus() {
                r.request_focus();
            }
        }
        // まとめて指定: 改行・カンマ・空白区切りで貼り付けられる
        if let Some(mut buf) = self.list_paste.take() {
            ui.label(egui::RichText::new(t("銘柄を改行・カンマ・空白で区切って入れてください(例: LMT, RTX, NOC)。「追加」はリストに入れて過去の足も取り寄せ、「ダウンロードだけ」はリストに入れずに取り寄せます。", "Symbols separated by newlines, commas or spaces (e.g. LMT, RTX). Add puts them in the list and downloads history; Download only skips the list.")).color(th.dim).size(11.0));
            ui.add(egui::TextEdit::multiline(&mut buf).desired_rows(4).desired_width(f32::INFINITY));
            let n = self.pick_many(&buf).len();
            let mut keep = true;
            ui.horizontal(|ui| {
                if ui.add_enabled(n > 0, egui::Button::new(format!("{n} {}", t("銘柄を追加", "symbols: add")))).clicked() {
                    let syms = self.pick_many(&buf);
                    self.add_to_list(sel, syms);
                    keep = false;
                }
                if ui.add_enabled(n > 0, egui::Button::new(t("⤓ ダウンロードだけ", "⤓ Download only"))).clicked() {
                    let syms = self.pick_many(&buf);
                    let now = ui.input(|i| i.time);
                    self.download_syms(&format!("{} {}", syms.len(), t("銘柄", "symbols")), &syms, now);
                    keep = false;
                }
                if ui.button(t("やめる", "Cancel")).clicked() {
                    keep = false;
                }
            });
            if keep {
                self.list_paste = Some(buf);
            }
        }
        let add = ui.add(egui::TextEdit::singleline(&mut self.watch_input).desired_width(f32::INFINITY).hint_text(t("銘柄を入力して Enter(カンマ区切りで複数)", "Symbol(s) + Enter, comma separated")));
        let q = self.watch_input.clone();
        if let Some(sym) = self.sym_popup(ui, &add, "watch", &q, th) {
            self.add_to_list(sel, vec![sym]);
            self.watch_input.clear();
            ui.memory_mut(|m| m.surrender_focus(add.id));
        }
        if add.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
            let syms = self.pick_many(&self.watch_input.clone());
            self.add_to_list(sel, syms);
            self.watch_input.clear();
        }
        // 別のリストに切り替えたら、選んでいた銘柄は外す
        if self.watch_pick_list != sel {
            self.watch_pick.clear();
            self.watch_anchor = None;
            self.watch_pick_list = sel;
        }
        let now = ui.input(|i| i.time);
        if self.watch_pick.is_empty() && self.narrow {
            // 指では複数選択の操作ができないので、案内を出さない
        } else if self.watch_pick.is_empty() {
            ui.add(egui::Label::new(egui::RichText::new(t("⌘/Ctrl・Shift+クリックで複数選択", "⌘/Ctrl or Shift-click to select")).color(th.dim).size(10.5)).wrap());
        } else {
            let mut clear = false;
            ui.horizontal_wrapped(|ui| {
                ui.label(egui::RichText::new(format!("{} {}", self.watch_pick.len(), t("選択中", "selected"))).size(11.5));
                if ui.small_button(t("⤓ ダウンロード", "⤓ Download")).clicked() {
                    let order: Vec<String> = self.s.lists[sel].symbols.iter().filter(|s| self.watch_pick.contains(*s)).cloned().collect();
                    self.download_syms(&format!("{} {}", order.len(), t("銘柄", "symbols")), &order, now);
                    if self.dl_confirm.is_none() {
                        clear = true;
                    }
                }
                if ui.small_button(t("外す", "Clear")).clicked() {
                    clear = true;
                }
            });
            if clear || ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                self.watch_pick.clear();
                self.watch_anchor = None;
            }
        }
        let cur = self.active().cfg.symbol.clone();
        let mut pick = None;
        let mods = ui.input(|i| i.modifiers);
        // (行, 修飾キー) 複数選択のクリック
        let mut sel_click: Option<usize> = None;
        let mut dl_one: Option<Vec<String>> = None;
        let picked = &self.watch_pick;
        // (行, 操作) 操作: -1 上へ / -2 下へ / -3 外す / 0以上 そのリストへ移す
        let mut act: Option<(usize, i64)> = None;
        let others: Vec<(usize, String)> = self.s.lists.iter().enumerate().filter(|(k, _)| *k != sel).map(|(k, l)| (k, l.name.clone())).collect();
        let syms = &self.s.lists[sel].symbols;
        let h = (ui.available_height() * 0.62).max(120.0);
        if syms.is_empty() {
            ui.label(egui::RichText::new(t("このリストは空です。上の欄に銘柄を入れて追加します。", "This list is empty. Type a symbol above to add one.")).color(th.dim).size(11.5));
        }
        // 見えている行だけ描く(何千銘柄のリストでも重くならない)
        let mut vis = 0..0;
        let gap = std::mem::replace(&mut ui.spacing_mut().item_spacing.y, 0.0);
        egui::ScrollArea::vertical().id_salt("watch").max_height(h).auto_shrink([false, false]).show_rows(ui, 26.0, syms.len(), |ui, range| {
            vis = range.clone();
            for k in range {
                let sym = &syms[k];
                let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 26.0), Sense::click());
                let p = ui.painter();
                let on = picked.contains(sym);
                if on {
                    p.rect_filled(r, 0.0, th.accent.gamma_multiply(0.22));
                } else if *sym == cur {
                    p.rect_filled(r, 0.0, th.raised);
                } else if resp.hovered() {
                    p.rect_filled(r, 0.0, th.raised.gamma_multiply(0.5));
                }
                if *sym == cur {
                    p.line_segment([r.left_top(), r.left_bottom()], Stroke::new(2.0, th.accent));
                }
                p.text(pos2(r.left() + 8.0, r.center().y), Align2::LEFT_CENTER, data::display(sym), egui::FontId::proportional(12.5), th.text);
                if let Some(q) = self.hub.quotes.get(sym) {
                    let col = if q.pct >= 0.0 { th.up } else { th.down };
                    p.text(pos2(r.right() - 58.0, r.center().y), Align2::RIGHT_CENTER, fmt_price(q.last), egui::FontId::monospace(11.0), th.text);
                    p.text(pos2(r.right() - 6.0, r.center().y), Align2::RIGHT_CENTER, format!("{:+.2}%", q.pct), egui::FontId::monospace(11.0), col);
                }
                p.line_segment([r.left_bottom(), r.right_bottom()], Stroke::new(1.0, th.grid));
                if resp.clicked() {
                    if mods.command || mods.shift {
                        sel_click = Some(k);
                    } else {
                        pick = Some(sym.clone());
                    }
                }
                resp.context_menu(|ui| {
                    // 選んでいる行を右クリックしたら選んだ銘柄全部、そうでなければこの銘柄だけ
                    let label = if on && picked.len() > 1 {
                        format!("{} {} {}", t("選んだ", "Download"), picked.len(), t("銘柄の過去の足をダウンロード", "selected symbols"))
                    } else {
                        t("この銘柄の過去の足をダウンロード", "Download this symbol's history").to_string()
                    };
                    if ui.button(format!("⤓ {label}")).clicked() {
                        dl_one = Some(if on && picked.len() > 1 { syms.iter().filter(|s| picked.contains(*s)).cloned().collect() } else { vec![sym.clone()] });
                        ui.close();
                    }
                    ui.separator();
                    if k > 0 && ui.button(t("上へ", "Move up")).clicked() {
                        act = Some((k, -1));
                        ui.close();
                    }
                    if k + 1 < syms.len() && ui.button(t("下へ", "Move down")).clicked() {
                        act = Some((k, -2));
                        ui.close();
                    }
                    if !others.is_empty() {
                        ui.menu_button(t("別のリストへ移す", "Move to list"), |ui| {
                            for (j, name) in &others {
                                if ui.button(name).clicked() {
                                    act = Some((k, *j as i64));
                                    ui.close();
                                }
                            }
                        });
                    }
                    if ui.button(t("リストから外す", "Remove")).clicked() {
                        act = Some((k, -3));
                        ui.close();
                    }
                });
            }
        });
        ui.spacing_mut().item_spacing.y = gap;
        if let Some(k) = sel_click {
            let list = &self.s.lists[sel].symbols;
            match self.watch_anchor.filter(|_| mods.shift) {
                // Shift: 起点から、ここまでをまとめて選ぶ
                Some(a) => {
                    let (lo, hi) = (a.min(k), a.max(k).min(list.len() - 1));
                    self.watch_pick.extend(list[lo..=hi].iter().cloned());
                }
                None => {
                    let s = list[k].clone();
                    if !self.watch_pick.remove(&s) {
                        self.watch_pick.insert(s);
                    }
                    self.watch_anchor = Some(k);
                }
            }
        }
        if let Some(v) = dl_one {
            let name = if v.len() == 1 { data::display(&v[0]).to_string() } else { format!("{} {}", v.len(), t("銘柄", "symbols")) };
            self.download_syms(&name, &v, now);
        }
        let syms = &self.s.lists[sel].symbols;
        self.watch_vis = syms[vis.start.saturating_sub(5)..(vis.end + 5).min(syms.len())].to_vec();
        if let Some(s) = pick {
            self.set_symbol(&s);
            // スマホでは、選んだらチャートに戻る
            self.side_sheet = false;
        }
        if let Some((k, a)) = act {
            let list = &mut self.s.lists[sel].symbols;
            match a {
                -1 => list.swap(k, k - 1),
                -2 => list.swap(k, k + 1),
                -3 => {
                    list.remove(k);
                }
                j => {
                    let sym = list.remove(k);
                    let dst = &mut self.s.lists[j as usize].symbols;
                    if !dst.contains(&sym) {
                        dst.push(sym);
                    }
                }
            }
        }

        ui.separator();
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new(t("アラート", "Alerts")).color(th.dim).size(11.5));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.small_button(t("＋ 現在値で追加", "+ at last price")).clicked() {
                    let key = (cur.clone(), self.active().cfg.tf);
                    if let Some(b) = self.hub.feeds.get(&key).and_then(|f| f.bars.last()) {
                        self.s.alerts.push(Alert { symbol: cur.clone(), price: b.c, cond: AlertCond::Cross, active: true, fired_at: None, last: None, id: crate::rand_id() });
                    }
                }
            });
        });
        let tz = self.s.tz_min;
        let mut del = None;
        egui::ScrollArea::vertical().id_salt("alerts").auto_shrink([false, false]).show(ui, |ui| {
            if self.s.alerts.is_empty() {
                ui.label(egui::RichText::new(if self.narrow { t("チャートを長押しすると、その価格にアラートを置けます。", "Long-press a chart to add an alert at that price.") } else { t("チャートを右クリックすると、その価格にアラートを置けます。", "Right-click a chart to add an alert at that price.") }).color(th.dim).size(11.5));
            }
            for (k, a) in self.s.alerts.iter_mut().enumerate() {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 3.0;
                    if ui.checkbox(&mut a.active, "").changed() {
                        a.last = None;
                        a.fired_at = None;
                    }
                    ui.label(egui::RichText::new(data::display(&a.symbol)).size(12.0));
                    let label = match a.cond {
                        AlertCond::Above => "≥",
                        AlertCond::Below => "≤",
                        AlertCond::Cross => "×",
                    };
                    if ui.small_button(label).on_hover_text(t("条件を切り替え: 以上 / 以下 / 到達", "Toggle: above / below / cross")).clicked() {
                        a.cond = match a.cond {
                            AlertCond::Above => AlertCond::Below,
                            AlertCond::Below => AlertCond::Cross,
                            AlertCond::Cross => AlertCond::Above,
                        };
                        a.last = None;
                    }
                    let speed = a.price.abs() * 0.0005;
                    if ui.add(egui::DragValue::new(&mut a.price).speed(speed).max_decimals(8)).changed() {
                        // 線を動かしただけで「通りぬけた」と数えない
                        a.last = None;
                    }
                    if ui.small_button("×").clicked() {
                        del = Some(k);
                    }
                });
                if a.active {
                    // 値段が届いていないアラートは鳴らないので、そう書いておく
                    let bad = self.hub.feeds.iter().filter(|((s, _), _)| *s == a.symbol).map(|(_, f)| match (&f.status, &f.stale) {
                        (data::Status::Error(e), _) | (_, Some(e)) => Some(e.clone()),
                        _ => None,
                    }).collect::<Vec<_>>();
                    if let Some(Some(e)) = bad.iter().find(|_| bad.iter().all(|b| b.is_some())) {
                        ui.label(egui::RichText::new(format!("   {}: {e}", t("値段が届いていません", "no prices"))).color(th.up).size(11.0));
                    }
                }
                if let Some(ft) = a.fired_at {
                    ui.label(egui::RichText::new(format!("   {} {}", t("通知済み", "fired"), sumi_core::timefmt::fmt_full(ft, tz))).color(th.accent).size(11.0));
                }
            }
        });
        if let Some(k) = del {
            self.s.alerts.remove(k);
        }
    }

    // ───────────── 別ウィンドウ ─────────────
    /// 画面 i のチャートを別ウィンドウに出す。デスクトップ版は本物のウィンドウ、ブラウザ版は新しい窓
    fn pop_out(&mut self, i: usize) {
        let Some(p) = self.panes.get(i) else { return };
        #[cfg(target_arch = "wasm32")]
        {
            let _ = p;
            let opened = web_sys::window().and_then(|w| w.open_with_url_and_target_and_features(&format!("?solo={i}"), "_blank", "popup,width=1100,height=700").ok().flatten());
            if opened.is_none() {
                self.toast(t("新しい窓を開けませんでした(ブラウザのポップアップを許可してください)", "Could not open a window (allow pop-ups)"));
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let cfg = p.cfg.clone();
            self.pops.push((self.next_pop, Pane::new(cfg), String::new()));
            self.next_pop += 1;
        }
    }

    /// 別ウィンドウのチャートを描く。デスクトップ版はそれぞれ別の OS のウィンドウになり、ほかのモニターへ動かせる
    fn pop_windows(&mut self, ctx: &egui::Context, th: &Theme, now_ms: i64) {
        let mut close = Vec::new();
        for k in 0..self.pops.len() {
            let (id, ref p, _) = self.pops[k];
            let title = format!("Sumi Chart — {} {}", data::display(&p.cfg.symbol), p.cfg.tf.label());
            let builder = egui::ViewportBuilder::default().with_title(title).with_inner_size([1000.0, 640.0]).with_min_inner_size([360.0, 260.0]);
            let closed = ctx.show_viewport_immediate(egui::ViewportId::from_hash_of(("sumi_pop", id)), builder, |ui, _class| {
                let req = ui.ctx().input(|i| i.viewport().close_requested());
                let mut x = false;
                egui::CentralPanel::no_frame().show(ui, |ui| x = self.pop_ui(ui, th, now_ms, k));
                req || x
            });
            if closed {
                close.push(k);
            }
        }
        for k in close.into_iter().rev() {
            self.pops.remove(k);
        }
    }

    /// 別ウィンドウ1つ分: 上に銘柄と時間足、下にチャート。閉じるが押されたら true
    fn pop_ui(&mut self, ui: &mut Ui, th: &Theme, now_ms: i64, k: usize) -> bool {
        let mut close = false;
        let Some(entry) = self.pops.get_mut(k) else { return false };
        let (mut buf, cur_sym, cur_tf) = (std::mem::take(&mut entry.2), entry.1.cfg.symbol.clone(), entry.1.cfg.tf);
        let mut new_sym: Option<String> = None;
        let mut new_tf: Option<Tf> = None;
        let bar = Rect::from_min_size(ui.max_rect().min, vec2(ui.max_rect().width(), 32.0));
        ui.painter().rect_filled(bar, 0.0, th.panel);
        let mut bui = ui.new_child(egui::UiBuilder::new().max_rect(bar.shrink2(vec2(8.0, 4.0))).layout(egui::Layout::left_to_right(egui::Align::Center)));
        if buf.is_empty() {
            buf = data::display(&cur_sym).to_string();
        }
        let edit = bui.add(egui::TextEdit::singleline(&mut buf).desired_width(130.0).hint_text(t("銘柄", "Symbol")));
        let q = buf.clone();
        if edit.has_focus() || self.pop_rects.contains_key("pop") {
            if let Some(sym) = self.sym_popup(&bui, &edit, "pop", &q, th) {
                new_sym = Some(sym);
            }
        }
        if edit.lost_focus() && bui.input(|i| i.key_pressed(egui::Key::Enter)) {
            let sym = self.pick_source(&buf);
            if !sym.is_empty() {
                new_sym = Some(sym);
            }
        }
        if new_sym.is_some() || (!edit.has_focus() && !edit.lost_focus()) {
            buf.clear();
        }
        for tf in Tf::QUICK.into_iter().chain([Tf::Mo1]) {
            if bui.selectable_label(cur_tf == tf, tf.label()).clicked() {
                new_tf = Some(tf);
            }
        }
        bui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let label = if self.solo { t("この窓を閉じる", "Close window") } else { t("閉じる", "Close") };
            if ui.button(label).clicked() {
                close = true;
                #[cfg(target_arch = "wasm32")]
                if let Some(w) = web_sys::window() {
                    let _ = w.close();
                }
            }
            if self.solo {
                ui.label(egui::RichText::new(t("この窓での変更・描画は保存されません", "Changes here are not saved")).color(th.dim).size(11.0));
            }
        });
        let Some(entry) = self.pops.get_mut(k) else { return close };
        entry.2 = buf;
        if let Some(sym) = new_sym {
            entry.1.cfg.symbol = sym;
            entry.1.reset_view();
            entry.1.cache.clear();
        }
        if let Some(tf) = new_tf {
            entry.1.cfg.tf = tf;
            entry.1.reset_view();
            entry.1.cache.clear();
        }
        // チャート
        let rect = Rect::from_min_max(pos2(ui.max_rect().left(), bar.bottom()), ui.max_rect().max);
        let mut pane = std::mem::replace(&mut self.pops[k].1, Pane::new(self.panes[0].cfg.clone()));
        let key = (pane.cfg.symbol.clone(), pane.cfg.tf);
        let mut cross_out = None;
        let out = {
            let mut cx = Cx {
                th: *th,
                tz_min: self.s.tz_min,
                tool: &mut self.tool,
                pending: &mut self.pending,
                drawings: &mut self.s.drawings,
                selected: &mut self.selected,
                alerts: &mut self.s.alerts,
                scripts: &self.s.scripts,
                compiled: &mut self.compiled,
                cross_in: None,
                cross_out: &mut cross_out,
                magnet: self.s.magnet,
                now_ms,
                active: true,
                multi: false,
                draw_color: self.s.draw_color,
                presets: &self.s.presets,
                reveal: self.reveal,
                global: &mut self.s.global_inds,
                replay_end: self.replay.as_ref().map(|r| r.end),
                pop: true,
                can_replay: !self.solo,
                keep_tool: self.s.keep_tool,
                lock: self.s.lock_draw,
                hide_draw: self.s.hide_draw,
                hide_legend: self.s.hide_legend,
                feeds: &self.hub.feeds,
                sizer: self.sizers.get(&key.0),
            };
            let feed = cx.feeds.get(&key);
            pane.show(ui, rect, feed, &mut cx, 1000 + k)
        };
        self.pops[k].1 = pane;
        if out.want_more {
            self.hub.load_more(&key);
        }
        if out.retry {
            self.hub.retry(&key);
        }
        if let Some(uid) = out.settings {
            self.ind_settings = Some((POP + k, uid));
        }
        if let Some(cut) = out.replay_from {
            self.replay = Some(Replay { end: key.1.end(cut), playing: false, speed: 2.0, next: 0.0 });
        }
        if self.ind_settings.is_some_and(|(i, _)| i == POP + k) {
            self.ind_settings_window(ui.ctx(), th);
        }
        if out.activate {
            self.sel_pop = Some(k);
        }
        self.draw_cfg |= out.draw_settings;
        self.draw_props(ui.ctx(), th, Some(k));
        self.undo_keys(ui.ctx());
        close
    }

    // ───────────── チャートの並び ─────────────
    fn grid(&mut self, ui: &mut Ui, th: &Theme, now_ms: i64) {
        let area = ui.available_rect_before_wrap();
        self.chart_rect = area;
        ui.allocate_rect(area, Sense::hover());
        let (cols, rows) = LAYOUTS[self.s.layout];
        let multi = self.panes.len() > 1;
        if self.s.col_w.len() != cols {
            self.s.col_w = vec![1.0; cols];
        }
        if self.s.row_h.len() != rows {
            self.s.row_h = vec![1.0; rows];
        }
        // 比から、区切りの位置を出す
        let edges = |w: &[f32], start: f32, len: f32| -> Vec<f32> {
            let tot: f32 = w.iter().sum();
            let mut acc = 0.0;
            let mut v = vec![start];
            for x in w {
                acc += x;
                v.push((start + len * acc / tot).round());
            }
            v
        };
        let xs = edges(&self.s.col_w, area.left(), area.width());
        let ys = edges(&self.s.row_h, area.top(), area.height());
        let mut rects = Vec::with_capacity(self.panes.len());
        let mut new_cross = None;
        let mut pop = None;
        for i in 0..self.panes.len() {
            let (c, r) = (i % cols, i / cols);
            let rect = Rect::from_min_max(pos2(xs[c], ys[r]), pos2(xs[c + 1], ys[r + 1]));
            rects.push(rect);
            let key = (self.panes[i].cfg.symbol.clone(), self.panes[i].cfg.tf);
            let mut cross_out = None;
            let mut cx = Cx {
                th: *th,
                tz_min: self.s.tz_min,
                tool: &mut self.tool,
                pending: &mut self.pending,
                drawings: &mut self.s.drawings,
                selected: &mut self.selected,
                alerts: &mut self.s.alerts,
                scripts: &self.s.scripts,
                compiled: &mut self.compiled,
                cross_in: self.cross.filter(|c| self.s.sync_cross && c.1 != i).map(|c| c.0),
                cross_out: &mut cross_out,
                magnet: self.s.magnet,
                now_ms,
                active: i == self.s.active,
                multi,
                draw_color: self.s.draw_color,
                presets: &self.s.presets,
                reveal: self.reveal,
                global: &mut self.s.global_inds,
                replay_end: self.replay.as_ref().map(|r| r.end),
                pop: false,
                can_replay: true,
                keep_tool: self.s.keep_tool,
                lock: self.s.lock_draw,
                hide_draw: self.s.hide_draw,
                hide_legend: self.s.hide_legend,
                feeds: &self.hub.feeds,
                sizer: self.sizers.get(&key.0),
            };
            let out = self.panes[i].show(ui, rect, self.hub.feeds.get(&key), &mut cx, i);
            if let Some(tm) = cross_out {
                new_cross = Some((tm, i));
            }
            if out.activate {
                self.sel_pop = None;
            }
            self.draw_cfg |= out.draw_settings;
            if out.activate && self.s.active != i {
                self.s.active = i;
                self.pending.clear();
            }
            if out.want_more {
                self.hub.load_more(&key);
            }
            if out.retry {
                self.hub.retry(&key);
            }
            if let Some(uid) = out.settings {
                self.ind_settings = Some((i, uid));
            }
            if let Some(cut) = out.replay_from {
                self.replay = Some(Replay { end: key.1.end(cut), playing: false, speed: 2.0, next: 0.0 });
            }
            if out.pop_out {
                pop = Some(i);
            }
        }
        if let Some(i) = pop {
            self.pop_out(i);
        }
        self.cross = new_cross;

        // 画面の境目: 引っぱると幅・高さが変わる。ダブルクリックで均等に戻す
        let id = ui.scope_id();
        let p = ui.painter().clone();
        for (vertical, n) in [(true, cols), (false, rows)] {
            // 1画面のときは境目が無い(下の for は回らない)
            let n = if multi { n } else { 1 };
            for k in 1..n {
                let r = if vertical { Rect::from_min_max(pos2(xs[k] - 3.0, area.top()), pos2(xs[k] + 3.0, area.bottom())) } else { Rect::from_min_max(pos2(area.left(), ys[k] - 3.0), pos2(area.right(), ys[k] + 3.0)) };
                let resp = ui.interact(r, id.with(("split", vertical, k)), Sense::click_and_drag());
                if resp.hovered() || resp.dragged() {
                    ui.ctx().set_cursor_icon(if vertical { egui::CursorIcon::ResizeHorizontal } else { egui::CursorIcon::ResizeVertical });
                    p.rect_filled(r.shrink(2.0), 0.0, th.accent);
                }
                let w = if vertical { &mut self.s.col_w } else { &mut self.s.row_h };
                if resp.dragged() {
                    let tot: f32 = w.iter().sum();
                    let len = if vertical { area.width() } else { area.height() };
                    let d = (if vertical { resp.drag_delta().x } else { resp.drag_delta().y }) / len.max(1.0) * tot;
                    let min = tot * 0.1;
                    let d = d.clamp(-(w[k - 1] - min).max(0.0), (w[k] - min).max(0.0));
                    w[k - 1] += d;
                    w[k] -= d;
                }
                if resp.double_clicked() {
                    w.iter_mut().for_each(|x| *x = 1.0);
                }
            }
        }

        // 右上の点々: 別の画面の上で離すと入れ替え、チャートの外へ引っぱり出して離すと別ウィンドウ。ダブルクリックでも別ウィンドウ
        let mut pop_now = None;
        for (i, rect) in rects.iter().enumerate() {
            let g = Rect::from_min_size(pos2(rect.right() - 22.0, rect.top() + 4.0), vec2(18.0, 18.0));
            let resp = ui.interact(g, id.with(("grip", i)), Sense::click_and_drag());
            if resp.double_clicked() {
                pop_now = Some(i);
            }
            let hot = resp.hovered() || self.drag_pane == Some(i);
            if hot {
                p.rect_filled(g, 2.0, th.raised);
                ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
            }
            for dx in [-3.0, 3.0] {
                for dy in [-4.5, 0.0, 4.5] {
                    p.circle_filled(g.center() + vec2(dx, dy), 1.3, if hot { th.text } else { th.dim.gamma_multiply(0.7) });
                }
            }
            if resp.drag_started() {
                self.drag_pane = Some(i);
            }
            resp.on_hover_text(if multi {
                t("別の画面の上で離すと入れ替え。チャートの外へ引っぱり出すか、ダブルクリックで別ウィンドウ(別のモニターへ動かせます)", "Drop on another chart to swap. Drag outside the charts or double-click to open in a new window")
            } else {
                t("チャートの外へ引っぱり出すか、ダブルクリックで別ウィンドウ(別のモニターへ動かせます)", "Drag outside the charts or double-click to open in a new window")
            });
        }
        if let Some(i) = pop_now {
            self.drag_pane = None;
            self.pop_out(i);
            return;
        }
        if let Some(from) = self.drag_pane {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
            let ptr = ui.ctx().pointer_latest_pos();
            let target = ptr.and_then(|q| rects.iter().position(|r| r.contains(q))).filter(|k| *k != from);
            // チャートの並びの外(ウィンドウの外も)へ出たら、離したときに別ウィンドウにする
            let outside = ptr.is_none_or(|q| !area.shrink(2.0).contains(q));
            p.rect_filled(rects[from], 0.0, th.bg.gamma_multiply(0.45));
            if outside {
                p.rect_stroke(area.shrink(1.0), 0.0, Stroke::new(2.0, th.accent), StrokeKind::Inside);
                let tip = t("ここで離すと別ウィンドウで開きます", "Release to open in a new window");
                let at = ptr.map(|q| q.clamp(area.min + vec2(140.0, 20.0), area.max - vec2(140.0, 20.0))).unwrap_or(area.center());
                let g = p.layout_no_wrap(tip.to_string(), egui::FontId::proportional(14.0), th.text);
                let r = Rect::from_center_size(at, g.size() + vec2(16.0, 10.0));
                p.rect_filled(r, 3.0, th.panel);
                p.rect_stroke(r, 3.0, Stroke::new(1.0, th.accent), StrokeKind::Inside);
                p.galley(r.min + vec2(8.0, 5.0), g, th.text);
            }
            if let Some(k) = target {
                p.rect_filled(rects[k], 0.0, th.accent.gamma_multiply(0.14));
                p.rect_stroke(rects[k], 0.0, Stroke::new(2.0, th.accent), StrokeKind::Inside);
                p.text(rects[k].center(), Align2::CENTER_CENTER, t("ここと入れ替え", "Swap here"), egui::FontId::proportional(15.0), th.text);
            }
            if ui.input(|i| i.pointer.any_released()) || !ui.input(|i| i.pointer.any_down()) {
                if outside {
                    self.drag_pane = None;
                    self.pop_out(from);
                    return;
                }
                if let Some(k) = target {
                    self.panes.swap(from, k);
                    self.s.active = if self.s.active == from { k } else if self.s.active == k { from } else { self.s.active };
                    self.ind_settings = None;
                }
                self.drag_pane = None;
            }
        }
    }

    /// 指標の設定の窓。別ウィンドウのチャートの分は、その窓の中に出す
    fn ind_settings_window(&mut self, ctx: &egui::Context, th: &Theme) {
        // 指標の設定
        if let Some((pi, uid)) = self.ind_settings {
            let mut open = true;
            let mut remove = false;
            let mut flip_scope = false;
            let mut copy_all = false;
            let in_pop = pi >= POP;
            if in_pop && pi - POP >= self.pops.len() {
                self.ind_settings = None;
                return;
            }
            let pi = if in_pop { pi - POP } else { pi.min(self.panes.len() - 1) };
            // 別ウィンドウの画面は1つだけなので、ほかの画面へ写す項目は出さない
            let multi = self.panes.len() > 1 && !in_pop;
            let pane_tf = if in_pop { self.pops[pi].1.cfg.tf } else { self.panes[pi].cfg.tf };
            let is_global = self.s.global_inds.iter().any(|i| i.uid == uid);
            let (title, inputs, view) = (if in_pop { &self.pops[pi].1 } else { &self.panes[pi] }).cache.get(&uid).map(|c| (c.name.clone(), c.inputs.clone(), Some(looks::IndView::of(c)))).unwrap_or_default();
            let list = if is_global { &mut self.s.global_inds } else if in_pop { &mut self.pops[pi].1.cfg.inds } else { &mut self.panes[pi].cfg.inds };
            let idx = list.iter().position(|i| i.uid == uid);
            if let Some(idx) = idx {
                let ind = &mut list[idx];
                looks::half(ctx, egui::Window::new(t("指標の設定", "Indicator settings")).open(&mut open).collapsible(false).resizable(false), 350.0, |ui| {
                    ui.label(egui::RichText::new(title).strong());
                    ui.add_space(4.0);
                    egui::Grid::new("indgrid").num_columns(2).spacing([14.0, 6.0]).show(ui, |ui| match &ind.kind {
                        IndKind::Builtin(id) => {
                            let Some(def) = indicators::find(id) else { return };
                            ind.params.resize(def.params.len(), f64::NAN);
                            for (k, pd) in def.params.iter().enumerate() {
                                if !ind.params[k].is_finite() {
                                    ind.params[k] = pd.default;
                                }
                                ui.label(en_param(pd.name));
                                if pd.name == indicators::SRC.name {
                                    let names: [&str; 7] = if crate::is_ja() { indicators::SRC_NAMES } else { ["Close", "Open", "High", "Low", "HL2", "HLC3", "OHLC4"] };
                                    egui::ComboBox::from_id_salt(k).selected_text(names[(ind.params[k] as usize).min(6)]).show_ui(ui, |ui| {
                                        for (j, nm) in names.iter().enumerate() {
                                            ui.selectable_value(&mut ind.params[k], j as f64, *nm);
                                        }
                                    });
                                } else {
                                    ui.add(egui::DragValue::new(&mut ind.params[k]).range(pd.min..=pd.max).speed(pd.step));
                                }
                                ui.end_row();
                            }
                            if def.params.is_empty() {
                                ui.label(t("設定項目はありません", "No parameters"));
                                ui.end_row();
                            }
                        }
                        IndKind::Script(_) => {
                            if ind.params.len() != inputs.len() {
                                ind.params = inputs.iter().map(|i| i.default).collect();
                            }
                            for (k, inp) in inputs.iter().enumerate() {
                                ui.label(&inp.title);
                                if inp.is_bool {
                                    let mut b = ind.params[k] != 0.0;
                                    ui.checkbox(&mut b, "");
                                    ind.params[k] = b as i32 as f64;
                                } else {
                                    ui.add(egui::DragValue::new(&mut ind.params[k]).speed(if inp.is_int { 1.0 } else { 0.05 }));
                                    if inp.is_int {
                                        ind.params[k] = ind.params[k].round();
                                    }
                                }
                                ui.end_row();
                            }
                            if inputs.is_empty() {
                                ui.label(t("input() がないスクリプトです", "This script has no inputs"));
                                ui.end_row();
                            }
                        }
                    });
                    // 上位の足
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        ui.label(t("計算に使う足", "Timeframe"));
                        let same = t("画面と同じ", "Same as chart");
                        egui::ComboBox::from_id_salt("indtf").selected_text(ind.tf.map(|t| t.label()).unwrap_or(same)).show_ui(ui, |ui| {
                            ui.selectable_value(&mut ind.tf, None, same);
                            for tf in Tf::ALL.into_iter().filter(|t| t.ms() > pane_tf.ms()) {
                                ui.selectable_value(&mut ind.tf, Some(tf), tf.label());
                            }
                        });
                    });
                    if ind.tf.is_some() {
                        ui.label(egui::RichText::new(if ind.tf.is_some_and(|t| t.ms() <= pane_tf.ms()) { t("画面の足の方が長いので、今は画面の足で計算しています", "The chart's timeframe is longer, so the chart's is used") } else { t("上位の足が閉じたところで、新しい値に変わります", "The value changes when the higher bar closes") }).color(th.dim).size(11.0));
                    }
                    if let Some(v) = &view {
                        looks::ind_looks(ui, th, ind, v);
                    }
                    looks::tf_picker(ui, th, &mut ind.hide_tf, pane_tf);
                    if multi {
                        ui.add_space(6.0);
                        ui.label(egui::RichText::new(t("表示する画面", "Show on")).color(th.dim).size(11.5));
                        ui.horizontal(|ui| {
                            if ui.selectable_label(!is_global, t("この画面だけ", "This chart")).clicked() && is_global {
                                flip_scope = true;
                            }
                            if ui.selectable_label(is_global, t("すべての画面(共通)", "All charts")).clicked() && !is_global {
                                flip_scope = true;
                            }
                        });
                        if !is_global && ui.button(t("同じ設定をほかの画面にもコピー", "Copy to the other charts")).on_hover_text(t("コピーしたあとは、画面ごとに別々に変えられます", "Each copy can then be changed on its own")).clicked() {
                            copy_all = true;
                        }
                    }
                    ui.add_space(6.0);
                    ui.horizontal_wrapped(|ui| {
                        if ui.button(t("数値を戻す", "Reset inputs")).clicked() {
                            ind.params = match &ind.kind {
                                IndKind::Builtin(id) => indicators::find(id).map(indicators::defaults).unwrap_or_default(),
                                IndKind::Script(_) => inputs.iter().map(|i| i.default).collect(),
                            };
                        }
                        if ui.button(t("見た目を戻す", "Reset look")).clicked() {
                            ind.colors.clear();
                            ind.width = 0.0;
                            ind.look = IndLook::default();
                        }
                        if ui.button(t("チャートから外す", "Remove")).clicked() {
                            remove = true;
                        }
                    });
                });
                if remove {
                    list.remove(idx);
                    open = false;
                } else if flip_scope {
                    let ind = list.remove(idx);
                    if is_global { self.panes[pi].cfg.inds.push(ind) } else { self.s.global_inds.push(ind) }
                } else if copy_all {
                    let src = list[idx].clone();
                    for k in 0..self.panes.len() {
                        if k != pi {
                            let mut c = src.clone();
                            c.uid = fresh_uid(&mut self.s.next_uid);
                            self.panes[k].cfg.inds.push(c);
                        }
                    }
                    self.toast(t("ほかの画面にコピーしました", "Copied to the other charts"));
                }
            } else {
                open = false;
            }
            if !open {
                self.ind_settings = None;
            }
        }
    }

    // ───────────── 窓 ─────────────
    fn windows(&mut self, ctx: &egui::Context, th: &Theme) {
        // 指標を追加
        let mut open = self.show_inds;
        let mut add: Option<IndKind> = None;
        fit(ctx, egui::Window::new(t("指標を追加", "Add indicator")).open(&mut open), [64.0, 56.0], [330.0, 460.0]).show(ctx, |ui| {
            if self.panes.len() > 1 {
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new(t("追加先", "Add to")).color(th.dim).size(11.5));
                    ui.selectable_value(&mut self.s.add_global, false, t("この画面だけ", "This chart"));
                    ui.selectable_value(&mut self.s.add_global, true, t("すべての画面(共通)", "All charts"));
                });
            }
            egui::CollapsingHeader::new(format!("{} ({})", t("テンプレート", "Templates"), self.s.templates.len())).id_salt("tpl").show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.add(egui::TextEdit::singleline(&mut self.tpl_name).desired_width(150.0).hint_text(t("名前", "Name")));
                    if ui.button(t("今の指標を保存", "Save current set")).clicked() {
                        let name = if self.tpl_name.trim().is_empty() { format!("{} {}", t("テンプレート", "Template"), self.s.templates.len() + 1) } else { self.tpl_name.trim().to_string() };
                        let k = self.s.active.min(self.panes.len() - 1);
                        let inds = self.s.global_inds.iter().chain(self.panes[k].cfg.inds.iter()).cloned().collect();
                        self.s.templates.retain(|x| x.name != name);
                        self.s.templates.push(IndTemplate { name, inds });
                        self.tpl_name.clear();
                    }
                });
                let (mut apply, mut del) = (None, None);
                for (k, tp) in self.s.templates.iter().enumerate() {
                    ui.horizontal(|ui| {
                        if ui.small_button("×").clicked() {
                            del = Some(k);
                        }
                        if ui.button(format!("{}  ({})", tp.name, tp.inds.len())).on_hover_text(t("この画面の指標を、このテンプレートに置き換えます", "Replace this chart's indicators with this template")).clicked() {
                            apply = Some(k);
                        }
                    });
                }
                if let Some(k) = apply {
                    let mut inds = self.s.templates[k].inds.clone();
                    for i in &mut inds {
                        i.uid = fresh_uid(&mut self.s.next_uid);
                    }
                    let a = self.s.active.min(self.panes.len() - 1);
                    self.panes[a].cfg.inds = inds;
                }
                if let Some(k) = del {
                    self.s.templates.remove(k);
                }
            });
            ui.add(egui::TextEdit::singleline(&mut self.ind_filter).desired_width(f32::INFINITY).hint_text(t("名前で絞り込み(例: RSI、移動平均)", "Filter by name")));
            let f = self.ind_filter.to_lowercase();
            egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                let head = |ui: &mut Ui, s: &str| {
                    ui.add_space(6.0);
                    ui.label(egui::RichText::new(s).color(th.dim).size(11.5));
                };
                head(ui, t("自作スクリプト", "Your scripts"));
                for s in self.s.scripts.iter().filter(|s| f.is_empty() || s.name.to_lowercase().contains(&f)) {
                    if ui.selectable_label(false, &s.name).clicked() {
                        add = Some(IndKind::Script(s.name.clone()));
                    }
                }
                for overlay in [true, false] {
                    head(ui, if overlay { t("価格に重ねる", "Overlays") } else { t("別枠に表示", "Oscillators & volume") });
                    for d in indicators::ALL.iter().filter(|d| d.overlay == overlay && (f.is_empty() || d.name.to_lowercase().contains(&f) || d.jp.contains(&f) || d.id.contains(&f))) {
                        let label = if crate::is_ja() { format!("{}   {}", d.name, d.jp) } else { d.name.to_string() };
                        if ui.selectable_label(false, label).clicked() {
                            add = Some(IndKind::Builtin(d.id.into()));
                        }
                    }
                }
            });
        });
        self.show_inds = open;
        if let Some(k) = add {
            self.add_ind(k);
        }

        if self.ind_settings.is_some_and(|(i, _)| i < POP) {
            self.ind_settings_window(ctx, th);
        }

        // スクリプト
        // 名前は、書き終えて欄を離れたときに確定する
        let name_id = egui::Id::unique("script_name");
        if self.script_edit.is_some() && !ctx.memory(|m| m.has_focus(name_id)) {
            self.commit_script_name();
        }
        let mut open = self.show_scripts;
        let mut add: Option<String> = None;
        let mut delete: Option<usize> = None;
        let mut sample_bt = false;
        fit(ctx, egui::Window::new(t("自作指標スクリプト", "Indicator scripts")).open(&mut open), [120.0, 70.0], [720.0, 480.0]).show(ctx, |ui| {
            self.script_sel = self.script_sel.min(self.s.scripts.len().saturating_sub(1));
            let narrow = self.narrow;
            if narrow {
                ui.set_max_width(ctx.content_rect().width() - 36.0);
            }
            // 狭い画面では、一覧の下に編集欄を置く
            ui.with_layout(if narrow { egui::Layout::top_down(egui::Align::Min) } else { egui::Layout::left_to_right(egui::Align::Min) }, |ui| {
                ui.vertical(|ui| {
                    if !narrow {
                        ui.set_width(170.0);
                    }
                    if ui.button(t("＋ 売買検証の見本", "+ Strategy sample")).on_hover_text(t("strategy() で書いた売買の決まり。チャートに置くと成績が出ます", "A strategy() script. Add it to a chart to see results")).clicked() {
                        sample_bt = true;
                    }
                    if ui.button(t("＋ 新しく書く", "+ New script")).clicked() {
                        self.commit_script_name();
                        let name = crate::merge::free_name(t("スクリプト", "Script"), |n| self.s.scripts.iter().any(|d| d.name == n));
                        self.script_sel = self.add_script(&name, format!("indicator(\"{name}\", overlay=true)\nlen = input.int(20, \"{}\")\nplot(ta.sma(close, len))\n", t("期間", "Length")));
                    }
                    ui.add_space(4.0);
                    egui::ScrollArea::vertical().id_salt("slist").max_height(if narrow { 110.0 } else { f32::INFINITY }).show(ui, |ui| {
                        for (k, s) in self.s.scripts.iter().enumerate() {
                            if ui.selectable_label(self.script_sel == k, &s.name).clicked() {
                                self.script_sel = k;
                            }
                        }
                    });
                });
                ui.separator();
                ui.vertical(|ui| {
                    let sel = self.script_sel;
                    let Some(doc) = self.s.scripts.get_mut(sel) else {
                        ui.label(t("スクリプトがありません", "No scripts"));
                        return;
                    };
                    ui.horizontal(|ui| {
                        ui.label(t("名前", "Name"));
                        let mut name = self.script_edit.as_ref().filter(|(o, _)| *o == doc.name).map(|(_, n)| n.clone()).unwrap_or_else(|| doc.name.clone());
                        if ui.add(egui::TextEdit::singleline(&mut name).id(name_id).desired_width(240.0)).changed() {
                            self.script_edit = Some((doc.name.clone(), name));
                        }
                    });
                    let check = sumi_core::script::compile(&doc.src).and_then(|sc| sc.run(&[], &[]).map(|_| ()));
                    egui::ScrollArea::vertical().id_salt("code").max_height((ui.available_height() - if narrow { 110.0 } else { 64.0 }).max(80.0)).show(ui, |ui| {
                        ui.add(egui::TextEdit::multiline(&mut doc.src).code_editor().desired_width(f32::INFINITY).desired_rows(20));
                    });
                    match &check {
                        Ok(()) => ui.label(egui::RichText::new(t("問題なし。編集するとチャートにすぐ反映されます。", "OK. Edits apply to charts immediately.")).color(th.dim).size(11.5)),
                        Err(e) => ui.label(egui::RichText::new(e).color(th.up).size(12.0)),
                    };
                    ui.horizontal_wrapped(|ui| {
                        if ui.add_enabled(check.is_ok(), egui::Button::new(t("チャートに追加", "Add to chart"))).clicked() {
                            add = Some(doc.name.clone());
                        }
                        if ui.button(t("削除", "Delete")).clicked() {
                            delete = Some(sel);
                        }
                        ui.label(egui::RichText::new(t("Pine Script の指標はそのまま貼り付けられます(.pine ファイルは窓にドロップ)。ta.* / math.* / input.* / plot / hline / fill / bgcolor / plotshape", "Paste Pine Script indicators as they are, or drop a .pine file on the window. ta.* math.* input.* plot hline fill bgcolor plotshape")).color(th.dim).size(11.0));
                    });
                });
            });
        });
        self.show_scripts = open;
        if let Some(k) = delete.filter(|k| *k < self.s.scripts.len()) {
            self.script_edit = None;
            let name = self.s.scripts.remove(k).name;
            let gone = IndKind::Script(name);
            for p in self.panes.iter_mut().chain(self.pops.iter_mut().map(|p| &mut p.1)) {
                p.cfg.inds.retain(|i| i.kind != gone);
            }
            self.s.global_inds.retain(|i| i.kind != gone);
        }
        if let Some(name) = add {
            self.add_ind(IndKind::Script(name));
        }
        if sample_bt {
            let (name, src) = sumi_core::script::STRATEGY_EXAMPLE;
            if !self.s.scripts.iter().any(|d| d.name == name) {
                self.s.scripts.push(ScriptDoc { name: name.to_string(), src: src.to_string() });
            }
            self.script_sel = self.s.scripts.iter().position(|d| d.name == name).unwrap_or(0);
        }

        // 設定
        let mut open = self.show_settings;
        let mut do_pull = false;
        let mut do_push = false;
        let mut restore = false;
        fit(ctx, egui::Window::new(t("設定", "Settings")).open(&mut open).collapsible(false).resizable(false).vscroll(ctx.content_rect().height() < 640.0), [300.0, 70.0], [430.0, 120.0]).show(ctx, |ui| {
            ui.horizontal(|ui| {
                for (k, name) in [t("表示", "Display"), t("同期", "Sync"), "AI", t("データ", "Data")].into_iter().enumerate() {
                    ui.selectable_value(&mut self.settings_tab, k as u8, name);
                }
            });
            ui.separator();
            let note = |ui: &mut Ui, s: &str| {
                ui.set_max_width((ctx.content_rect().width() - 36.0).min(560.0));
                ui.label(egui::RichText::new(s).color(th.dim).size(11.5));
            };
            // 狭い画面では、見出しの列を引いた残りに欄を収める
            let fw = (ctx.content_rect().width() - 180.0).clamp(120.0, 260.0);
            // ボタンや文の行は、欄より少し広く使える
            let cell = (ctx.content_rect().width() - 140.0).clamp(150.0, 420.0);
            match self.settings_tab {
                0 => {
                    egui::Grid::new("setgrid").num_columns(2).spacing([16.0, 8.0]).show(ui, |ui| {
                        ui.label(t("配色", "Theme"));
                        ui.horizontal(|ui| {
                            ui.selectable_value(&mut self.s.theme, ThemeKind::Sumi, t("墨(暗)", "Sumi (dark)"));
                            ui.selectable_value(&mut self.s.theme, ThemeKind::Washi, t("和紙(明)", "Washi (light)"));
                        });
                        ui.end_row();
                        ui.label(t("足の色", "Candle colors"));
                        ui.vertical(|ui| {
                            if self.narrow {
                                ui.set_max_width(fw);
                            }
                            ui.horizontal_wrapped(|ui| {
                                if ui.selectable_label(!self.s.custom_candles && self.s.jp_candles, t("陽線 朱 / 陰線 藍", "Up red / down blue")).clicked() {
                                    (self.s.custom_candles, self.s.jp_candles) = (false, true);
                                }
                                if ui.selectable_label(!self.s.custom_candles && !self.s.jp_candles, t("陽線 緑 / 陰線 朱", "Up green / down red")).clicked() {
                                    (self.s.custom_candles, self.s.jp_candles) = (false, false);
                                }
                                if ui.selectable_label(self.s.custom_candles, t("自分で選ぶ", "Custom")).clicked() && !self.s.custom_candles {
                                    // 今の色から選び始められるようにする
                                    let (u, d) = (th.up, th.down);
                                    self.s.up_rgb = [u.r(), u.g(), u.b()];
                                    self.s.down_rgb = [d.r(), d.g(), d.b()];
                                    self.s.custom_candles = true;
                                }
                            });
                            if self.s.custom_candles {
                                ui.horizontal(|ui| {
                                    ui.label(t("陽線", "Up"));
                                    ui.color_edit_button_srgb(&mut self.s.up_rgb);
                                    ui.add_space(8.0);
                                    ui.label(t("陰線", "Down"));
                                    ui.color_edit_button_srgb(&mut self.s.down_rgb);
                                });
                            }
                        });
                        ui.end_row();
                        ui.label(t("チャートの背景", "Chart background"));
                        ui.horizontal(|ui| {
                            if ui.checkbox(&mut self.s.bg_custom, t("自分で選ぶ", "Custom")).changed() && self.s.bg_custom {
                                self.s.bg_rgb = [th.bg.r(), th.bg.g(), th.bg.b()];
                            }
                            if self.s.bg_custom {
                                ui.color_edit_button_srgb(&mut self.s.bg_rgb);
                            }
                        });
                        ui.end_row();
                        ui.label(t("表示言語", "Language"));
                        ui.horizontal(|ui| {
                            ui.selectable_value(&mut self.s.english, false, "日本語");
                            ui.selectable_value(&mut self.s.english, true, "English");
                        });
                        ui.end_row();
                        ui.label(t("時刻の表示", "Time zone"));
                        let mut hours = self.s.tz_min as f64 / 60.0;
                        ui.add(egui::DragValue::new(&mut hours).range(-12.0..=14.0).speed(0.5).prefix("UTC ").custom_formatter(|v, _| format!("{v:+.1}")));
                        self.s.tz_min = (hours * 60.0).round() as i32;
                        ui.end_row();
                        ui.label(t("アラートの通知先", "Alert webhook"));
                        ui.add(egui::TextEdit::singleline(&mut self.s.alert_webhook).desired_width(fw).hint_text(t("鳴ったら POST するURL(Discord や自作ボットなど)。空欄でなし", "URL to POST when an alert fires; empty = off"))).on_hover_text(t("アプリを開いている間だけ届きます。ブラウザ版は相手側の設定(CORS)によっては届きません。", "Only while the app is open. In the web build the target must allow cross-origin requests."));
                        ui.end_row();
                        if self.s.alert_webhook.trim().starts_with("http") {
                            ui.label("");
                            ui.horizontal(|ui| {
                                if ui.button(t("試しに送る", "Send a test")).clicked() {
                                    self.hook_status = t("送っています…", "sending…").into();
                                    self.net.hook(&self.s.alert_webhook, t("墨チャートからの試しの通知です", "Test message from Sumi Chart"), json!({ "test": true }));
                                }
                                ui.label(egui::RichText::new(&self.hook_status).color(th.dim).size(11.5));
                            });
                            ui.end_row();
                        }
                        ui.label(t("株・FXの中継URL", "Stock/FX proxy URL"));
                        ui.add(egui::TextEdit::singleline(&mut self.s.yahoo_proxy).desired_width(fw).hint_text(t("ブラウザ版のみ必要。空欄で直接接続", "Web build only; empty = direct")));
                        ui.end_row();
                        #[cfg(not(target_arch = "wasm32"))]
                        {
                            ui.label(t("別の窓", "Another window"));
                            ui.horizontal(|ui| {
                                ui.add(egui::TextEdit::singleline(&mut self.profile_input).desired_width(70.0));
                                if ui.button(t("この名前で開く", "Open with this name")).on_hover_text(t("設定を別に持つ窓がもう1つ開きます(--profile 名前 と同じ)", "Opens a second window with its own settings (same as --profile NAME)")).clicked() {
                                    let name = crate::clean_profile(&self.profile_input);
                                    if let (false, Ok(exe)) = (name.is_empty(), std::env::current_exe()) {
                                        let _ = std::process::Command::new(exe).args(["--profile", &name]).spawn();
                                    }
                                }
                            });
                            ui.end_row();
                        }
                    });
                    ui.add_space(6.0);
                    note(ui, t("指標の色や太さは、チャート左上の指標名にある歯車から。描画は、線をダブルクリックすると、色・線の種類・出す時間足を変えられます。", "Indicator colors: gear next to the indicator name on the chart. Drawing colors: swatches on the left."));
                    note(ui, t("CSV(日時,始値,高値,安値,終値[,出来高])は、窓にドロップすると開けます。", "Drop a CSV (time,open,high,low,close[,volume]) onto the window to open it."));
                    note(ui, t("暗号資産: Binance 公開データ(リアルタイム) / 株・FX・指数: Yahoo Finance(15秒ごと、取引所により遅延あり)", "Crypto: Binance public data (realtime) · Stocks/FX: Yahoo Finance (15s polling, may be delayed)"));
                }
                1 => {
                    let mut backend = self.s.sync_backend;
                    ui.horizontal_wrapped(|ui| {
                        ui.label(t("同期先", "Sync to"));
                        ui.selectable_value(&mut backend, 1, "Firebase");
                        ui.selectable_value(&mut backend, 2, "Supabase");
                        ui.selectable_value(&mut backend, 0, t("自分の sumi-serve", "My sumi-serve"));
                    });
                    if backend != self.s.sync_backend {
                        self.s.sync_backend = backend;
                        self.sync_reset();
                        self.sync_status.clear();
                        self.auth_status.clear();
                        (self.auth_fails, self.auth_next) = (0, 0.0);
                    }
                    if crate::open_page() {
                        ui.set_max_width((ctx.content_rect().width() - 36.0).min(560.0));
                        ui.label(egui::RichText::new(t("この画面は http:// で開いているので、通信が暗号化されません。パスワードや合言葉は、信頼できるネットワーク以外では入れないでください。", "This page is open over http://, so traffic is not encrypted. Do not enter passwords or passphrases here except on a network you trust.")).color(th.accent).size(11.5));
                    }
                    ui.add_space(4.0);
                    egui::Grid::new("syncgrid").num_columns(2).spacing([16.0, 8.0]).show(ui, |ui| {
                        if self.s.sync_backend != 0 {
                            let supa = self.s.sync_backend == 2;
                            if supa {
                                let before = self.s.sb.clone();
                                ui.label(t("プロジェクト URL", "Project URL"));
                                ui.add(egui::TextEdit::singleline(&mut self.s.sb.url).desired_width(fw).hint_text("https://xxxx.supabase.co"));
                                ui.end_row();
                                ui.label(t("公開キー", "Public key"));
                                ui.add(egui::TextEdit::singleline(&mut self.s.sb.key).password(true).desired_width(fw).hint_text("sb_publishable_…"));
                                ui.end_row();
                                let (url, key) = (self.s.sb.url.trim(), self.s.sb.key.trim());
                                let bad = if crate::supa::is_secret_key(key) {
                                    t("これは何でもできる秘密のキーです。publishable(または anon)の方を入れてください", "That is a secret key with full access. Use the publishable (or anon) key")
                                } else if !url.is_empty() && !key.is_empty() && !self.s.sb.ready() {
                                    t("URL は https:// から入れてください", "The URL must start with https://")
                                } else {
                                    ""
                                };
                                if !bad.is_empty() {
                                    ui.label("");
                                    ui.add(egui::Label::new(egui::RichText::new(bad).color(th.accent).size(11.5)).wrap());
                                    ui.end_row();
                                }
                                if before != self.s.sb {
                                    self.s.sb_session = None;
                                    self.sync_reset();
                                }
                            } else {
                                let before = self.s.fb.clone();
                                ui.label(t("プロジェクト ID", "Project ID"));
                                ui.add(egui::TextEdit::singleline(&mut self.s.fb.project).desired_width(fw).hint_text("my-sumi-chart"));
                                ui.end_row();
                                ui.label(t("ウェブ API キー", "Web API key"));
                                ui.add(egui::TextEdit::singleline(&mut self.s.fb.api_key).password(true).desired_width(fw).hint_text(t("Firebase のプロジェクトの設定にある値", "From Firebase project settings")));
                                ui.end_row();
                                if before != self.s.fb {
                                    self.s.fb_session = None;
                                    self.sync_reset();
                                }
                            }
                            ui.label(t("アカウント", "Account"));
                            match self.session().cloned() {
                                Some(sess) => {
                                    ui.vertical(|ui| {
                                        ui.set_max_width(cell);
                                        ui.horizontal_wrapped(|ui| {
                                        ui.label(egui::RichText::new(&sess.email).strong());
                                        if ui.button(t("ログアウト", "Sign out")).clicked() {
                                            let b = self.s.sync_backend;
                                            *self.session_slot(b) = None;
                                            if !supa {
                                                crate::set_session_cookie("");
                                            }
                                            self.sync_status.clear();
                                        }
                                        if !supa && ui.button(t("UID をコピー", "Copy UID")).on_hover_text(t("Yahoo の中継を使ってよい人として、functions/.env の ALLOWED_UIDS に書きます", "For ALLOWED_UIDS in functions/.env (who may use the Yahoo relay)")).clicked() {
                                            ui.ctx().copy_text(sess.uid.clone());
                                        }
                                        });
                                    });
                                    ui.end_row();
                                }
                                None => {
                                    ui.vertical(|ui| {
                                        ui.add(egui::TextEdit::singleline(&mut self.fb_email).desired_width(fw).hint_text(t("メールアドレス", "Email")));
                                        ui.add(egui::TextEdit::singleline(&mut self.fb_password).password(true).desired_width(fw).hint_text(t("パスワード(6文字以上)", "Password (6+ chars)")));
                                        ui.horizontal(|ui| {
                                            let ready = if supa { self.s.sb.ready() } else { self.s.fb.ready() };
                                            let ok = !self.auth_busy && ready && self.fb_email.contains('@') && self.fb_password.len() >= 6;
                                            let mut go = None;
                                            if ui.add_enabled(ok, egui::Button::new(t("ログイン", "Sign in"))).clicked() {
                                                go = Some(false);
                                            }
                                            if ui.add_enabled(ok, egui::Button::new(t("新しく登録", "Create account"))).clicked() {
                                                go = Some(true);
                                            }
                                            if let Some(signup) = go {
                                                self.auth_busy = true;
                                                self.auth_status.clear();
                                                // パスワードは覚えない(ログインの印だけを端末に残す)
                                                let pass = std::mem::take(&mut self.fb_password);
                                                if supa {
                                                    self.net.supa_sign_in(&self.s.sb, &self.fb_email, &pass, signup);
                                                } else {
                                                    self.net.sign_in(&self.s.fb, &self.fb_email, &pass, signup);
                                                }
                                            }
                                        });
                                    });
                                    ui.end_row();
                                }
                            }
                        } else {
                            ui.label(t("サーバー", "Server"));
                            let before = self.s.sync_url.clone();
                            ui.add(egui::TextEdit::singleline(&mut self.s.sync_url).desired_width(fw).hint_text(if cfg!(target_arch = "wasm32") { t("空欄 = いま開いているサーバー", "empty = this server") } else { "http://127.0.0.1:4174" }));
                            ui.end_row();
                            if before != self.s.sync_url {
                                // 別のサーバーの記録と比べると、こちらの線やリストを「消された」と取り違える
                                self.sync_reset();
                                self.sync_next = ui.input(|i| i.time) + 3.0;
                            }
                            ui.label(t("接続の合言葉", "Server key"));
                            ui.add(egui::TextEdit::singleline(&mut self.s.sync_key).password(true).desired_width(fw).hint_text(t("サーバーを --key 付きで動かした場合だけ", "only if the server runs with --key")));
                            ui.end_row();
                        }
                        ui.label(t("自動", "Automatic"));
                        let mut auto = !self.s.sync_manual_only;
                        let text = if cell < 300.0 { t("変更を送り合う", "Sync changes") } else { t("変えたら送り、ほかの端末の変更を受け取る", "Push my changes and pull others'") };
                        if ui.checkbox(&mut auto, text).changed() {
                            self.s.sync_manual_only = !auto;
                            self.sync_pulled = false;
                            self.sync_next = 0.0;
                        }
                        ui.end_row();
                        ui.label(t("暗号化", "Encryption"));
                        self.seal_ui(ui, &th, fw, cell, &mut do_push);
                        ui.end_row();
                        ui.label(t("手動", "Manual"));
                        ui.vertical(|ui| {
                            ui.set_max_width(cell);
                            ui.horizontal_wrapped(|ui| {
                            let ok = !self.sync_busy && self.sync_target().is_some();
                            // 開けない中身を、うっかり上書きしない(作り直すときは、上の「暗号化」から)
                            if ui.add_enabled(ok && self.sync_lock != Lock::NeedPass, egui::Button::new(t("この端末で上書き", "Overwrite with this device"))).clicked() {
                                do_push = true;
                            }
                            if ui.add_enabled(ok, egui::Button::new(t("同期先から取り直す", "Reload from sync"))).clicked() {
                                do_pull = true;
                            }
                        });
                        });
                        ui.end_row();
                        if !self.s.sync_backup.is_empty() {
                            ui.label("");
                            if ui.button(t("受け取る前の状態に戻す", "Restore the state before syncing")).on_hover_text(t("初めての同期や「取り直す」の前に、この端末にあった中身に戻します", "Go back to what this device had before the first sync or a reload")).clicked() {
                                restore = true;
                            }
                            ui.end_row();
                        }
                    });
                    for msg in [&self.auth_status, &self.sync_status] {
                        if !msg.is_empty() {
                            ui.label(egui::RichText::new(msg.as_str()).size(12.0));
                        }
                    }
                    ui.add_space(6.0);
                    note(ui, t("同期されるもの: 画面の並び・銘柄・時間足・指標と色・銘柄リスト・描画・アラート・自作スクリプト・配色。", "Synced: layout, symbols, timeframes, indicators and colors, watchlists, drawings, alerts, scripts, theme."));
                    note(ui, t("同期されないもの: この欄の内容・暗号の合言葉・AI の APIキー・ロット計算の残高や設定(端末ごとに持ちます)。", "Not synced: this tab, the passphrase, the AI API key and the lot calculator settings (kept per device)."));
                    note(ui, t("2台で同時に変えても、線・指標・リストの銘柄などは項目ごとにまとめるので、両方の変更が残ります。同じ所を違う値にした場合は、あとから送った端末の値になります。", "Changes from several devices are merged item by item (drawings, indicators, symbols), so both survive. If both change the same setting, the later push wins."));
                    if self.s.sync_backend == 0 && (crate::open_page() || (self.s.sync_url.trim().starts_with("http://") && !crate::local_url(&self.s.sync_url))) {
                        note(ui, t("http:// のサーバーとの通信は暗号化されません。上の「暗号化」を使うと、同期の中身は読まれなくなります。", "Traffic to an http:// server is not encrypted. Turn on Encryption above to keep the synced data unreadable."));
                    }
                    if self.s.sync_backend == 2 {
                        note(ui, t("Supabase は自分のプロジェクトです。先に supabase/sumi_sync.sql を SQL Editor で1回実行してください。データは自分のアカウントだけが読み書きできます。", "Supabase is your own project. Run supabase/sumi_sync.sql once in its SQL editor first. Only your account can read or write your data."));
                    }
                    if self.s.sync_backend == 1 {
                        note(ui, t("Firebase は自分のプロジェクトです。データは自分のアカウントだけが読み書きできます(Firestore のルール)。", "Firebase is your own project; only your account can read or write your data (Firestore rules)."));
                    }
                }
                3 => {
                    // MT5 の窓を開いていなくても、今の設定を sumi-serve に聞く
                    let now = ui.input(|i| i.time);
                    if !self.show_mt5 && now >= self.bulk_next {
                        self.bulk_next = now + 5.0;
                        self.net.mt5_bulk(self.hub.mt5_url("bulk"), &self.s.sync_key, None);
                    }
                    ui.label(egui::RichText::new(t("MT5 の細かい足(1分・3分・5分)", "MT5 fine timeframes (1m, 3m, 5m)")).strong());
                    match self.bulk.as_ref().and_then(|b| b["fine_full"].as_bool()) {
                        None => note(ui, t("sumi-serve とつながると設定できます", "Available once connected to sumi-serve")),
                        Some(cur) => {
                            let mut on = cur;
                            if ui.radio_value(&mut on, false, t("直近1か月だけ取る(おすすめ)", "Only the last month (recommended)")).changed()
                                | ui.radio_value(&mut on, true, t("過去まで全部取る", "Full history")).changed()
                            {
                                self.net.mt5_bulk(self.hub.mt5_url(&format!("config?fine_full={}", on as u8)), &self.s.sync_key, Some(String::new()));
                                if let Some(b) = self.bulk.as_mut() {
                                    b["fine_full"] = on.into();
                                }
                            }
                        }
                    }
                    note(ui, t("細かい足は1か月分あれば足りることが多く、全部取ると1銘柄で数百MB(1分足、長い通貨ペア)になります。「過去まで全部取る」にすると、MT5 の窓の「まとめて取る」にも 1・3・5分が出ます。この設定は sumi-serve に保存され、同じ sumi-serve を使う端末すべてに効きます。", "A month is usually enough; full 1-minute history can be hundreds of MB per long-history pair. With Full history, 1/3/5m also appear in the MT5 bulk download. Stored in sumi-serve, so it applies to every device using it."));
                }
                _ => {
                    egui::Grid::new("aigrid").num_columns(2).spacing([16.0, 8.0]).show(ui, |ui| {
                        ui.label(t("APIキー", "API key"));
                        ui.add(egui::TextEdit::singleline(&mut self.s.ai_key).password(true).desired_width(fw).hint_text("sk-ant-…"));
                        ui.end_row();
                        ui.label(t("モデル", "Model"));
                        let cur = net::AI_MODELS.iter().find(|m| m.0 == self.s.ai_model).map(|m| m.1).unwrap_or("?");
                        egui::ComboBox::from_id_salt("aimodel").selected_text(cur).show_ui(ui, |ui| {
                            for (id, name) in net::AI_MODELS {
                                ui.selectable_value(&mut self.s.ai_model, id.to_string(), name);
                            }
                        });
                        ui.end_row();
                    });
                    ui.add_space(6.0);
                    note(ui, t("Anthropic の Claude API を、あなた自身のAPIキーで使います(料金は Anthropic からあなたに請求されます)。キーは platform.claude.com で発行できます。", "Uses Anthropic's Claude API with your own key (billed to you by Anthropic). Create a key at platform.claude.com."));
                    if crate::open_page() {
                        ui.label(egui::RichText::new(t("この画面は http:// で開いているので、ここには API キーを入れないでください。", "This page is open over http://. Do not enter your API key here.")).color(th.accent).size(11.5));
                    }
                    note(ui, t("キーはこの端末の設定ファイルにそのまま保存され、同期では送りません。共用のパソコンでは入れないでください。", "The key is stored as plain text in this device's settings and is never synced. Do not enter it on a shared computer."));
                    note(ui, t("質問を送るときだけ、質問文と(選んだ場合は)今のチャートの直近120本・指標の値が api.anthropic.com に送られます。", "Only when you send a question, its text and (if ticked) the last 120 bars and indicator values go to api.anthropic.com."));
                }
            }
        });
        self.show_settings = open;
        if restore {
            let now_doc = self.shared_doc().to_string();
            if let Ok(doc) = serde_json::from_str::<Value>(&std::mem::take(&mut self.s.sync_backup)) {
                if self.apply_shared(doc) {
                    // もう一度押せば、戻す前に返れる
                    self.s.sync_backup = now_doc;
                    self.toast(t("受け取る前の状態に戻しました", "Restored"));
                }
            }
        }
        if do_push {
            self.sync_push(true);
        }
        if do_pull {
            self.sync_pull(true);
        }

        // AI に聞く
        let mut open = self.show_ai;
        let mut send = false;
        let mut save_script: Option<String> = None;
        fit(ctx, egui::Window::new(t("AI に聞く", "Ask AI")).open(&mut open), [420.0, 60.0], [400.0, 500.0]).show(ctx, |ui| {
            if self.s.ai_key.trim().is_empty() {
                ui.label(t("まず、設定の「AI」に Claude の APIキーを入れてください。", "First enter your Claude API key under Settings → AI."));
                if ui.button(t("設定を開く", "Open settings")).clicked() {
                    self.show_settings = true;
                    self.settings_tab = 2;
                }
                return;
            }
            let hist_h = (ui.available_height() - 150.0).max(80.0);
            egui::ScrollArea::vertical().id_salt("aihist").max_height(hist_h).auto_shrink([false, false]).stick_to_bottom(true).show(ui, |ui| {
                if self.ai_view.is_empty() && !self.ai_busy {
                    ui.label(egui::RichText::new(t("今見ているチャートについて聞けます。例:", "Ask about the chart you are looking at. For example:")).color(th.dim).size(12.0));
                    for q in [
                        t("今のチャートの流れと、目立つ価格帯を教えて", "Describe the trend and the notable price levels"),
                        t("出ている指標が今どういう状態か説明して", "Explain what the indicators on the chart show now"),
                        t("20EMAと200EMAの間を塗る指標スクリプトを書いて", "Write an indicator script that fills between EMA 20 and EMA 200"),
                    ] {
                        if ui.link(q).clicked() {
                            self.ai_input = q.to_string();
                        }
                    }
                }
                for (mine, text) in &self.ai_view {
                    ui.add_space(4.0);
                    if *mine {
                        egui::Frame::new().fill(th.raised).inner_margin(6.0).corner_radius(2.0).show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.label(egui::RichText::new(text).size(12.5));
                        });
                    } else {
                        ui.add(egui::Label::new(egui::RichText::new(text).size(12.5)).selectable(true).wrap());
                        if let Some(code) = net::first_code_block(text) {
                            if ui.button(t("このスクリプトを保存して開く", "Save this script and open it")).clicked() {
                                save_script = Some(code);
                            }
                        }
                    }
                }
                if self.ai_busy {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label(egui::RichText::new(t("考えています…", "Thinking…")).color(th.dim).size(12.0));
                    });
                }
                if let Some(e) = &self.ai_err {
                    ui.label(egui::RichText::new(e).color(th.up).size(12.0));
                }
            });
            ui.separator();
            let edit = ui.add(egui::TextEdit::multiline(&mut self.ai_input).desired_width(f32::INFINITY).desired_rows(3).hint_text(t("質問を書く(Ctrl/⌘ + Enter で送信)", "Type a question (Ctrl/⌘ + Enter to send)")));
            if edit.has_focus() && ui.input(|i| i.modifiers.command && i.key_pressed(egui::Key::Enter)) {
                send = true;
            }
            ui.checkbox(&mut self.ai_attach, t("今のチャートのデータを添える(直近120本と指標の値)", "Attach chart data (last 120 bars and indicator values)"));
            ui.horizontal(|ui| {
                if ui.add_enabled(!self.ai_busy && !self.ai_input.trim().is_empty(), egui::Button::new(t("送信", "Send"))).clicked() {
                    send = true;
                }
                if ui.add_enabled(!self.ai_busy && !self.ai_view.is_empty(), egui::Button::new(t("会話を消す", "Clear"))).clicked() {
                    self.ai_view.clear();
                    self.ai_msgs.clear();
                    self.ai_err = None;
                }
                ui.label(egui::RichText::new(t("投資の助言ではありません", "Not investment advice")).color(th.dim).size(11.0));
            });
        });
        self.show_ai = open;
        if send {
            self.ai_send();
        }
        if let Some(code) = save_script {
            self.script_sel = self.add_script(t("AIスクリプト", "AI script"), code);
            self.show_scripts = true;
        }

        self.draw_props(ctx, th, None);
    }

    // ───────────── スクリーナー ─────────────
    /// 分類ごと・時間足ごとに、MT5 にある足を最古までまとめて取り寄せる
    fn bulk_ui(&mut self, ui: &mut Ui, th: &Theme, now: f64) {
        const TFS: [(&str, &str, f64); 11] = [
            // MT5 の名前、表示、1銘柄あたりのおよその大きさ(MB、FX で 1970 年代からある場合)
            ("M1", "1分", 700.0), ("M3", "3分", 240.0), ("M5", "5分", 145.0), ("M15", "15分", 50.0), ("M30", "30分", 25.0),
            ("H1", "1時間", 12.0), ("H2", "2時間", 6.0), ("H4", "4時間", 3.0), ("D1", "日", 0.7), ("W1", "週", 0.15), ("MN1", "月", 0.04),
        ];
        let running = self.bulk.as_ref().is_some_and(|b| b["left"].as_u64().unwrap_or(0) > 0);
        if now >= self.bulk_next {
            self.bulk_next = now + if running { 2.0 } else { 6.0 };
            self.net.mt5_bulk(self.hub.mt5_url("bulk"), &self.s.sync_key, None);
        }
        egui::CollapsingHeader::new(t("全銘柄の過去データをまとめて取る", "Download all history in bulk")).default_open(true).show(ui, |ui| {
            if let Some(b) = self.bulk.clone().filter(|_| running) {
                let (total, done) = (b["total"].as_u64().unwrap_or(0), b["done"].as_u64().unwrap_or(0));
                ui.add(egui::ProgressBar::new(if total > 0 { done as f32 / total as f32 } else { 0.0 }).desired_width(360.0).text(format!("{done} / {total}")));
                for a in b["active"].as_array().into_iter().flatten() {
                    let name = TFS.iter().find(|x| a[1] == x.0).map(|x| x.1).unwrap_or("");
                    ui.label(egui::RichText::new(format!("{} {} {}  {} {}", t("取得中", "Fetching"), a[0].as_str().unwrap_or(""), name, a[2].as_u64().unwrap_or(0), t("本", "bars"))).size(12.0));
                }
                if b["ea"] != true {
                    ui.label(egui::RichText::new(t("MT5 が動いていないので止まっています。MT5 を開くと続きから進みます。", "Paused: MT5 is not running. It resumes when MT5 opens.")).color(th.down).size(11.5));
                }
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new(format!("{} {:.1} GB", t("保存済み", "Stored"), b["disk"].as_f64().unwrap_or(0.0) / 1e9)).color(th.dim).size(11.5));
                    let nf = b["nfailed"].as_u64().unwrap_or(0);
                    if nf > 0 {
                        let list: Vec<&str> = b["failed"].as_array().into_iter().flatten().filter_map(|x| x.as_str()).collect();
                        ui.label(egui::RichText::new(format!("{} {nf}", t("取れなかったもの", "Failed"))).color(th.down).size(11.5)).on_hover_text(list.join("\n"));
                        if ui.small_button(t("もう一度", "Retry")).clicked() {
                            self.net.mt5_bulk(self.hub.mt5_url("bulk?retry=1"), &self.s.sync_key, Some(String::new()));
                        }
                    }
                    if ui.button(t("止める", "Stop")).clicked() {
                        self.net.mt5_bulk(self.hub.mt5_url("bulk?stop=1"), &self.s.sync_key, Some(String::new()));
                    }
                });
                ui.label(egui::RichText::new(t("MT5 が業者から履歴を取り寄せながら進むので、数時間かかることがあります。閉じても sumi-serve と MT5 が動いていれば続きます(起動し直しても続きから)。", "MT5 downloads history from the broker as it goes, so this can take hours. It continues while sumi-serve and MT5 run, and resumes after a restart.")).color(th.dim).size(11.0));
                ui.separator();
                ui.label(egui::RichText::new(t("取得中のまま、ほかの分類や銘柄を足せます", "You can add more groups or symbols while it runs")).size(12.0));
            }
            let fine_full = self.bulk.as_ref().is_some_and(|b| b["fine_full"] == true);
            // 分類ごとの銘柄の数(Forex、Metals…)
            let mut groups: Vec<(String, usize)> = Vec::new();
            for s in &self.mt5_syms {
                let g = s[2].split('\\').next().unwrap_or("").to_string();
                match groups.iter_mut().find(|x| x.0 == g) {
                    Some(x) => x.1 += 1,
                    None => groups.push((g, 1)),
                }
            }
            if groups.is_empty() {
                ui.label(egui::RichText::new(t("MT5 とつながると選べます", "Available once MT5 is connected")).color(th.dim));
                return;
            }
            ui.horizontal_wrapped(|ui| {
                ui.label(t("分類", "Groups"));
                for (g, n) in &groups {
                    let mut on = self.bulk_groups.contains(g);
                    // 何千銘柄もある分類(米国株など)は、開いた時に取る
                    let many = *n > 1000;
                    let r = ui.add_enabled(!many, egui::Checkbox::new(&mut on, format!("{} ({n})", if g.is_empty() { "-" } else { g })));
                    if many {
                        r.on_disabled_hover_text(t("銘柄が多すぎるので一括では取りません。開いた銘柄・リストの銘柄は自動で取ります", "Too many symbols for bulk; symbols you open or list are fetched automatically"));
                    } else if r.changed() {
                        if on { self.bulk_groups.push(g.clone()) } else { self.bulk_groups.retain(|x| x != g) }
                    }
                }
            });
            ui.horizontal_wrapped(|ui| {
                ui.label(t("時間足", "Timeframes"));
                for (i, tf) in TFS.iter().enumerate() {
                    if fine_full || i >= 3 {
                        ui.checkbox(&mut self.bulk_tfs[i], tf.1);
                    }
                }
                if ui.small_button(t("全部", "All")).clicked() {
                    self.bulk_tfs = [true; 11];
                }
            });
            if !fine_full {
                self.bulk_tfs[..3].fill(false);
                ui.label(egui::RichText::new(t("1・3・5分足は直近1か月だけ取る設定です(設定 → データ で変えられます)", "1/3/5m keep only the last month (change in Settings → Data)")).color(th.dim).size(11.0));
            }
            ui.horizontal(|ui| {
                ui.label(t("銘柄を指定", "Symbols"));
                ui.add(egui::TextEdit::singleline(&mut self.bulk_extra).desired_width(300.0).hint_text(t("カンマ区切り(例: LMT, RTX, XOM, CVX)", "comma separated (e.g. LMT, RTX, XOM)")));
            });
            let mut syms: Vec<String> = self.mt5_syms.iter().filter(|s| self.bulk_groups.iter().any(|g| s[2].split('\\').next() == Some(g.as_str()))).map(|s| s[0].clone()).collect();
            let mut unknown: Vec<&str> = Vec::new();
            for w in self.bulk_extra.split([',', ' ', '、', '\n']).map(str::trim).filter(|w| !w.is_empty()) {
                match self.mt5_syms.iter().find(|s| s[0].eq_ignore_ascii_case(w)) {
                    Some(s) if !syms.contains(&s[0]) => syms.push(s[0].clone()),
                    Some(_) => {}
                    None => unknown.push(w),
                }
            }
            if !unknown.is_empty() {
                ui.label(egui::RichText::new(format!("{}: {}", t("MT5 に無い銘柄", "Not in MT5"), unknown.join(", "))).color(th.down).size(11.0));
            }
            let tfs: Vec<&str> = TFS.iter().zip(self.bulk_tfs).filter(|x| x.1).map(|x| x.0 .0).collect();
            let mb: f64 = TFS.iter().zip(self.bulk_tfs).filter(|x| x.1).map(|x| x.0 .2).sum::<f64>() * syms.len() as f64;
            ui.label(egui::RichText::new(format!(
                "{} {} × {} {} = {} {}  ·  {} {:.0} GB",
                syms.len(), t("銘柄", "symbols"), tfs.len(), t("時間足", "timeframes"), syms.len() * tfs.len(), t("本のチャート", "series"),
                t("保存の大きさは多くても約", "disk at most about"), (mb / 1000.0).max(0.1)
            )).size(12.0));
            ui.label(egui::RichText::new(t("このほか MT5 自身も、業者から取り寄せた1分足の履歴を持ちます(長い通貨ペアで1つ数百MB)。", "MT5 also keeps the minute history it downloads (a few hundred MB per long-history pair).")).color(th.dim).size(11.0));
            let ok = !syms.is_empty() && !tfs.is_empty() && self.mt5_ea;
            let r = ui.add_enabled(ok, egui::Button::new(if running { t("追加する", "Add") } else { t("取り始める", "Start") }));
            if r.clicked() {
                // 取得中なら今の分は止めずに足す(同じものは飛ばす)
                self.net.mt5_bulk(self.hub.mt5_url(&format!("bulk?tfs={}&add=1", tfs.join(","))), &self.s.sync_key, Some(syms.join("\n")));
                self.bulk_next = now + 1.0;
            }
            if !self.mt5_ea {
                ui.label(egui::RichText::new(t("MT5 で SumiBridge が動いていると始められます", "Start once SumiBridge runs in MT5")).color(th.dim).size(11.0));
            }
        });
    }

    /// MT5 とのつなぎ方と、MT5 にある銘柄の一覧
    fn mt5_window(&mut self, ctx: &egui::Context, th: &Theme, now: f64) {
        // 入力した銘柄を MT5 優先で探す設定のときは、窓を閉じていても一覧をときどき取り直す
        let every = if self.show_mt5 { 3.0 } else { 60.0 };
        if (self.show_mt5 || self.s.mt5_pref) && now >= self.mt5_next {
            self.mt5_next = now + every;
            self.net.mt5_symbols(self.hub.mt5_url("symbols"), &self.s.sync_key);
        }
        if !self.show_mt5 {
            return;
        }
        let (mut open, mut pick, mut add): (bool, Option<String>, Option<String>) = (true, None, None);
        fit(ctx, egui::Window::new("MetaTrader 5").open(&mut open), [180.0, 70.0], [560.0, 520.0]).show(ctx, |ui| {
            ui.horizontal(|ui| {
                let (col, txt) = match (&self.mt5_err, self.mt5_ea) {
                    (Some(_), _) => (th.down, t("sumi-serve につながりません", "Cannot reach sumi-serve")),
                    (None, true) => (th.accent, t("MT5 とつながっています", "Connected to MT5")),
                    (None, false) => (th.dim, t("MT5 からの連絡がありません(SumiBridge が動いていません)", "No contact from MT5 (SumiBridge is not running)")),
                };
                ui.label(egui::RichText::new("●").color(col));
                ui.label(txt);
                if !self.mt5_syms.is_empty() {
                    ui.label(egui::RichText::new(format!("{} {}", self.mt5_syms.len(), t("銘柄", "symbols"))).color(th.dim).size(11.5));
                }
            });
            if let Some(e) = &self.mt5_err {
                ui.label(egui::RichText::new(e).color(th.dim).size(11.0));
            }
            egui::CollapsingHeader::new(t("つなぎ方(最初の1回だけ)", "Setup (once)")).default_open(!self.mt5_ea).show(ui, |ui| {
                for (k, line) in [
                    t("sumi-serve を動かしておく(ブラウザ版を開いているなら動いています)。SumiBridge は sumi-serve が MT5 に自動で入れます", "Keep sumi-serve running (it is, if you opened the web version). It installs SumiBridge into MT5 by itself"),
                    t("MT5 のナビゲーター「エキスパートアドバイザ」にある SumiBridge を、どれか1つのチャートに置く(売買も通信もしません。次回からは自動で動きます)", "In MT5, drag SumiBridge from Navigator → Expert Advisors onto any one chart (it never trades or connects out; it then starts with MT5)"),
                    t("古い足まで全部ほしいときは「ツール → オプション → チャート」の「チャートの最大バー数」を Unlimited にする", "For full history set Tools → Options → Charts → Max bars in chart to Unlimited"),
                ]
                .into_iter()
                .enumerate()
                {
                    ui.label(egui::RichText::new(format!("{}. {line}", k + 1)).size(12.0));
                }
            });
            ui.checkbox(&mut self.s.mt5_pref, t("銘柄を入力したとき、MT5 にある銘柄は MT5 から取る", "When typing a symbol, use MT5 if MT5 has it"));
            // いま Yahoo / Binance から取っている銘柄のうち、MT5 に同じ名前があるもの
            let conv = self.mt5_convertible();
            if !conv.is_empty() {
                let names: Vec<String> = conv.iter().map(|(a, b)| format!("{} → {}", data::display(a), data::display(b))).collect();
                if ui.button(format!("{} {} {}", t("リストと画面の", "Switch"), conv.len(), t("銘柄を MT5 のデータに切り替える", "symbols in lists and charts to MT5"))).on_hover_text(names.join("\n")).clicked() {
                    self.mt5_convert(&conv);
                }
            }
            ui.label(egui::RichText::new(t("リストに入れた MT5 の銘柄は、開かなくても裏で過去の足まで取り寄せておきます。", "MT5 symbols in your lists are fetched in the background, history included, even before you open them.")).color(th.dim).size(11.0));
            self.bulk_ui(ui, th, now);
            ui.separator();
            ui.horizontal(|ui| {
                ui.label(t("絞り込み", "Filter"));
                ui.add(egui::TextEdit::singleline(&mut self.mt5_filter).desired_width(220.0).hint_text(t("名前・説明・分類(例: JPY、Stock、Nikkei)", "name, description, group")));
            });
            let f = self.mt5_filter.to_lowercase();
            let rows: Vec<&[String; 3]> = self.mt5_syms.iter().filter(|s| f.is_empty() || s.iter().any(|x| x.to_lowercase().contains(&f))).collect();
            if rows.is_empty() {
                ui.label(egui::RichText::new(if self.mt5_syms.is_empty() { t("MT5 とつながると、ここに MT5 の全銘柄(FX・株・指数・商品など)が並びます。", "Once connected, every MT5 symbol (FX, stocks, indices, commodities…) is listed here.") } else { t("当てはまる銘柄がありません", "No matching symbols") }).color(th.dim));
                return;
            }
            egui::ScrollArea::vertical().id_salt("mt5_syms").auto_shrink([false, false]).show_rows(ui, 20.0, rows.len(), |ui, range| {
                for s in &rows[range] {
                    ui.horizontal(|ui| {
                        if ui.small_button(t("開く", "Open")).clicked() {
                            pick = Some(s[0].clone());
                        }
                        if ui.small_button("＋").on_hover_text(t("リストに追加", "Add to watchlist")).clicked() {
                            add = Some(s[0].clone());
                        }
                        ui.label(egui::RichText::new(&s[0]).monospace());
                        ui.label(egui::RichText::new(&s[1]).size(11.5));
                        ui.label(egui::RichText::new(&s[2]).color(th.dim).size(11.0));
                    });
                }
            });
        });
        self.show_mt5 = open;
        if let Some(name) = pick {
            self.set_symbol(&format!("MT5:{name}"));
        }
        if let Some(name) = add {
            self.add_to_list(self.s.list_sel, vec![format!("MT5:{name}")]);
        }
    }

    /// ストラテジー(売買の決まり)を過去の足に当てはめた結果
    fn backtest(&mut self, ctx: &egui::Context, th: &Theme) {
        if !self.show_bt {
            return;
        }
        let pi = self.s.active.min(self.panes.len() - 1);
        let uids: Vec<u64> = self.s.global_inds.iter().chain(self.panes[pi].cfg.inds.iter()).map(|i| i.uid).collect();
        let found: Vec<(String, sumi_core::script::Backtest)> = uids.iter().filter_map(|u| self.panes[pi].cache.get(u)).filter_map(|c| c.backtest.clone().map(|b| (c.name.clone(), b))).collect();
        let key = (self.panes[pi].cfg.symbol.clone(), self.panes[pi].cfg.tf);
        let tz = self.s.tz_min;
        let (mut open, mut more, mut sample) = (true, false, false);
        fit(ctx, egui::Window::new(t("ストラテジー検証", "Strategy tester")).open(&mut open), [150.0, 80.0], [640.0, 540.0]).show(ctx, |ui| {
            if found.is_empty() {
                ui.label(t("このチャートには、売買の決まり(ストラテジー)がまだ置かれていません。", "No strategy is on this chart yet."));
                ui.label(egui::RichText::new(t("スクリプトの1行目を indicator(...) の代わりに strategy(...) と書き、strategy.entry / strategy.close / strategy.exit で売買を指示すると、過去の値動きでの成績がここに出ます。", "Start a script with strategy(...) instead of indicator(...), then place orders with strategy.entry / strategy.close / strategy.exit. Results on past bars appear here.")).color(th.dim).size(12.0));
                ui.add_space(6.0);
                if ui.button(t("＋ 見本(MAクロス売買)を置いてみる", "+ Try the sample (MA cross)")).clicked() {
                    sample = true;
                }
                return;
            }
            self.bt_sel = self.bt_sel.min(found.len() - 1);
            if found.len() > 1 {
                ui.horizontal_wrapped(|ui| {
                    for (k, (name, _)) in found.iter().enumerate() {
                        if ui.selectable_label(self.bt_sel == k, name).clicked() {
                            self.bt_sel = k;
                        }
                    }
                });
            }
            let (name, bt) = &found[self.bt_sel];
            let st = bt.stats();
            let tone = |v: f64| if v >= 0.0 { th.up } else { th.down };
            let money = |v: f64| format!("{}{}", if v < 0.0 { "-" } else { "+" }, fmt_price(v.abs()));
            let n = bt.equity.len();
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new(format!("{:+.2}%", st.net_pct)).size(28.0).strong().color(tone(st.net_pct)));
                ui.add_space(8.0);
                ui.vertical(|ui| {
                    ui.label(egui::RichText::new(format!("{name} — {} {}", key.0, key.1.label())).strong());
                    ui.label(egui::RichText::new(format!("{} 〜 {} ・ {} {}", sumi_core::timefmt::fmt_full(bt.t0, tz), sumi_core::timefmt::fmt_full(bt.t1, tz), n, t("本の足", "bars"))).color(th.dim).size(11.5));
                });
            });
            ui.add_space(4.0);
            egui::Grid::new("bt_stats").num_columns(6).spacing([14.0, 5.0]).show(ui, |ui| {
                let cell = |ui: &mut Ui, k: &str, v: String, c: Color32| {
                    ui.label(egui::RichText::new(k).color(th.dim).size(11.5));
                    ui.label(egui::RichText::new(v).color(c).monospace());
                };
                cell(ui, t("純損益", "Net profit"), money(st.net), tone(st.net));
                cell(ui, t("売買の回数", "Trades"), format!("{}", st.trades), th.text);
                cell(ui, t("勝率", "Win rate"), if st.trades > 0 { format!("{:.1}% ({}/{})", st.win_rate, st.wins, st.trades) } else { "—".into() }, th.text);
                ui.end_row();
                cell(ui, t("持ち続けた場合", "Buy & hold"), format!("{:+.2}%", bt.buy_hold_pct), tone(bt.buy_hold_pct));
                cell(ui, t("最大の下落", "Max drawdown"), format!("-{:.2}%", st.max_dd_pct), th.text);
                cell(ui, t("利益÷損失", "Profit factor"), if st.profit_factor.is_finite() { format!("{:.2}", st.profit_factor) } else { "∞".into() }, th.text);
                ui.end_row();
                let pc = |v: f64| if v.is_finite() { format!("{v:+.2}%") } else { "—".into() };
                cell(ui, t("1回あたり平均", "Avg trade"), if st.trades > 0 { pc(st.avg_pct) } else { "—".into() }, th.text);
                cell(ui, t("最良の1回", "Best trade"), pc(st.best_pct), th.text);
                cell(ui, t("最悪の1回", "Worst trade"), pc(st.worst_pct), th.text);
                ui.end_row();
            });
            ui.add_space(6.0);

            // 資産の推移(太線)と、買って持ち続けた場合(細線)
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new(t("━ この売買の資産", "━ Strategy equity")).color(th.accent).size(11.0));
                ui.label(egui::RichText::new(t("─ 買って持ち続けた場合", "─ Buy & hold")).color(th.dim).size(11.0));
                ui.label(egui::RichText::new(t("横線は元手", "flat line = starting capital")).color(th.dim).size(11.0));
            });
            let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 150.0), Sense::hover());
            let p = ui.painter_at(rect);
            p.rect_filled(rect, 2.0, th.bg);
            if n > 1 {
                let (mut lo, mut hi) = (bt.initial, bt.initial);
                for v in bt.equity.iter().chain(&bt.hold).filter(|v| v.is_finite()) {
                    lo = lo.min(*v);
                    hi = hi.max(*v);
                }
                let span = (hi - lo).max(bt.initial.abs() * 1e-9).max(1e-12);
                let inner = rect.shrink2(vec2(6.0, 10.0));
                let at = |i: usize, v: f64| pos2(inner.left() + inner.width() * i as f32 / (n - 1) as f32, inner.bottom() - ((v - lo) / span) as f32 * inner.height());
                let y0 = at(0, bt.initial).y;
                p.line_segment([pos2(rect.left(), y0), pos2(rect.right(), y0)], Stroke::new(1.0, th.line));
                let step = (n / (inner.width().max(1.0) as usize * 2).max(1)).max(1);
                let path = |vals: &[f64]| -> Vec<Pos2> { (0..n).step_by(step).chain(std::iter::once(n - 1)).filter(|i| vals[*i].is_finite()).map(|i| at(i, vals[i])).collect() };
                p.add(egui::Shape::line(path(&bt.hold), Stroke::new(1.0, th.dim)));
                p.add(egui::Shape::line(path(&bt.equity), Stroke::new(1.8, th.accent)));
                // 売買した場所を、資産の線の上に小さく打つ
                if bt.trades.len() <= 400 {
                    for tr in bt.trades.iter().filter(|x| !x.open) {
                        p.circle_filled(at(tr.exit_i, bt.equity[tr.exit_i]), 2.0, tone(tr.pnl));
                    }
                }
                if let Some(pos) = resp.hover_pos() {
                    let i = (((pos.x - inner.left()) / inner.width()).clamp(0.0, 1.0) * (n - 1) as f32).round() as usize;
                    let q = at(i, bt.equity[i]);
                    p.line_segment([pos2(q.x, rect.top()), pos2(q.x, rect.bottom())], Stroke::new(1.0, th.line));
                    p.circle_filled(q, 3.0, th.accent);
                    let g = p.layout_no_wrap(format!("{} {}   {} {}", t("資産", "Equity"), fmt_price(bt.equity[i]), t("持ち続け", "Hold"), fmt_price(bt.hold[i])), egui::FontId::monospace(11.0), th.text);
                    let at_left = q.x > rect.center().x;
                    let tp = pos2(if at_left { rect.left() + 8.0 } else { rect.right() - 8.0 - g.size().x }, rect.top() + 5.0);
                    p.rect_filled(Rect::from_min_size(tp - vec2(4.0, 2.0), g.size() + vec2(8.0, 4.0)), 2.0, th.panel);
                    p.galley(tp, g, th.text);
                }
            }
            ui.add_space(6.0);

            // 売買の一覧(新しい順)
            let note_h = 44.0;
            egui::ScrollArea::vertical().id_salt("bt_trades").max_height((ui.available_height() - note_h).max(90.0)).auto_shrink([false, false]).show(ui, |ui| {
                egui::Grid::new("bt_list").num_columns(7).striped(true).spacing([12.0, 3.0]).show(ui, |ui| {
                    for h in ["#", t("向き", "Side"), t("建てた日時", "Entry"), t("建値", "Price"), t("手じまい", "Exit"), t("値", "Price"), t("損益", "P/L")] {
                        ui.label(egui::RichText::new(h).color(th.dim).size(11.0));
                    }
                    ui.end_row();
                    for (k, tr) in bt.trades.iter().enumerate().rev().take(500) {
                        ui.label(egui::RichText::new(format!("{}", k + 1)).color(th.dim).size(11.5));
                        ui.label(egui::RichText::new(if tr.long { t("買い", "Long") } else { t("売り", "Short") }).size(11.5));
                        ui.label(egui::RichText::new(sumi_core::timefmt::fmt_full(tr.entry_t, tz)).monospace().size(11.0));
                        ui.label(egui::RichText::new(fmt_price(tr.entry)).monospace().size(11.0));
                        if tr.open {
                            ui.label(egui::RichText::new(t("保有中(いまの値で評価)", "open (marked to last)")).color(th.dim).size(11.0));
                        } else {
                            ui.label(egui::RichText::new(sumi_core::timefmt::fmt_full(tr.exit_t, tz)).monospace().size(11.0));
                        }
                        ui.label(egui::RichText::new(fmt_price(tr.exit)).monospace().size(11.0));
                        ui.label(egui::RichText::new(format!("{} ({:+.2}%)", money(tr.pnl), tr.pct)).monospace().size(11.0).color(tone(tr.pnl)));
                        ui.end_row();
                    }
                });
            });
            ui.horizontal(|ui| {
                if ui.button(t("過去をもっと読み込む", "Load more history")).on_hover_text(t("読み込んである足だけで計算しています。足を増やすと検証の期間が延びます", "Results use the loaded bars only. Loading more extends the test period")).clicked() {
                    more = true;
                }
                ui.label(egui::RichText::new(t("注文は次の足の始値で約定。過去の成績は、これからの成績を約束しません。", "Orders fill at the next bar's open. Past results do not predict future results.")).color(th.dim).size(11.0));
            });
        });
        self.show_bt = open;
        if more {
            self.hub.load_more(&key);
        }
        if sample {
            self.add_strategy_sample();
        }
    }

    fn add_strategy_sample(&mut self) {
        let (name, src) = sumi_core::script::STRATEGY_EXAMPLE;
        if !self.s.scripts.iter().any(|d| d.name == name) {
            self.s.scripts.push(ScriptDoc { name: name.to_string(), src: src.to_string() });
        }
        self.script_sel = self.s.scripts.iter().position(|d| d.name == name).unwrap_or(0);
        self.add_ind(IndKind::Script(name.to_string()));
    }

    fn screener(&mut self, ctx: &egui::Context, th: &Theme, now: f64) {
        if !self.show_screener {
            return;
        }
        let tf = self.active().cfg.tf;
        let mut syms: Vec<String> = Vec::new();
        for l in self.s.lists.iter().enumerate().filter(|(k, _)| self.scr_all || *k == self.s.list_sel).map(|(_, l)| l) {
            for s in &l.symbols {
                if !syms.contains(s) {
                    syms.push(s.clone());
                }
            }
        }
        // [現在値, 騰落%, RSI14, 20MAとの差%, 200MAとの差%, 出来高の倍率]
        let mut rows: Vec<(String, Option<[f64; 6]>)> = Vec::new();
        for s in syms.iter().take(60) {
            let key = (s.clone(), tf);
            self.hub.ensure(&key, now);
            let Some(f) = self.hub.feeds.get(&key).filter(|f| f.bars.len() > 2) else {
                rows.push((s.clone(), None));
                continue;
            };
            let ck = format!("{s}|{}", tf.label());
            if self.scr_cache.get(&ck).map(|c| c.0) != Some(f.version) {
                let c: Vec<f64> = f.bars.iter().map(|b| b.c).collect();
                let v: Vec<f64> = f.bars.iter().map(|b| b.v).collect();
                let n = c.len();
                let last = |x: Vec<f64>| x.last().copied().unwrap_or(f64::NAN);
                let (m20, m200, v20) = (last(sumi_core::ta::sma(&c, 20)), last(sumi_core::ta::sma(&c, 200)), last(sumi_core::ta::sma(&v, 20)));
                let row = [c[n - 1], 100.0 * (c[n - 1] / c[n - 2] - 1.0), last(sumi_core::ta::rsi(&c, 14)), 100.0 * (c[n - 1] / m20 - 1.0), 100.0 * (c[n - 1] / m200 - 1.0), if v20 > 0.0 { v[n - 1] / v20 } else { f64::NAN }];
                self.scr_cache.insert(ck.clone(), (f.version, row));
            }
            rows.push((s.clone(), self.scr_cache.get(&ck).map(|c| c.1)));
        }
        rows.retain(|(_, r)| match (self.scr_filter, r) {
            (0, _) => true,
            (_, None) => false,
            (1, Some(r)) => r[2] <= 30.0,
            (2, Some(r)) => r[2] >= 70.0,
            (3, Some(r)) => r[4] > 0.0,
            (_, Some(r)) => r[4] < 0.0,
        });
        let (col, desc) = self.scr_sort;
        rows.sort_by(|a, b| {
            let v = |r: &Option<[f64; 6]>| r.map(|r| r[col]).filter(|x| x.is_finite());
            match (v(&a.1), v(&b.1)) {
                (Some(x), Some(y)) => if desc { y.total_cmp(&x) } else { x.total_cmp(&y) },
                (Some(_), None) => std::cmp::Ordering::Less,
                (None, Some(_)) => std::cmp::Ordering::Greater,
                _ => std::cmp::Ordering::Equal,
            }
        });
        let mut open = true;
        let mut pick = None;
        fit(ctx, egui::Window::new(format!("{}  ·  {}", t("スクリーナー", "Screener"), tf.label())).id(egui::Id::unique("screener_win")).open(&mut open), [180.0, 90.0], [560.0, 360.0]).show(ctx, |ui| {
            ui.scope(|ui| {
                if self.narrow {
                    ui.set_max_width(ctx.content_rect().width() - 36.0);
                }
                ui.horizontal_wrapped(|ui| {
                for (k, name) in [t("すべて", "All"), t("RSI 30以下", "RSI ≤ 30"), t("RSI 70以上", "RSI ≥ 70"), t("200MAより上", "Above MA200"), t("200MAより下", "Below MA200")].into_iter().enumerate() {
                    ui.selectable_value(&mut self.scr_filter, k as u8, name);
                }
                ui.checkbox(&mut self.scr_all, t("全リスト", "All lists"));
                });
            ui.label(egui::RichText::new(t("いま選んでいる時間足で計算します。見出しを押すと並べ替え、行を押すとその銘柄を開きます。", "Computed on the current timeframe. Click a header to sort, a row to open the symbol.")).color(th.dim).size(11.0));
            });
            ui.separator();
            egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                egui::Grid::new("scr").num_columns(7).striped(true).spacing([18.0, 5.0]).show(ui, |ui| {
                    ui.label(egui::RichText::new(t("銘柄", "Symbol")).color(th.dim).size(11.5));
                    for (k, h) in [t("現在値", "Last"), t("騰落%", "Chg %"), "RSI 14", t("20MA差%", "vs MA20 %"), t("200MA差%", "vs MA200 %"), t("出来高倍率", "Vol ×")].into_iter().enumerate() {
                        let mark = if self.scr_sort.0 == k { if self.scr_sort.1 { " ▼" } else { " ▲" } } else { "" };
                        if ui.add(egui::Label::new(egui::RichText::new(format!("{h}{mark}")).color(if mark.is_empty() { th.dim } else { th.text }).size(11.5)).sense(Sense::click())).clicked() {
                            self.scr_sort = if self.scr_sort.0 == k { (k, !self.scr_sort.1) } else { (k, true) };
                        }
                    }
                    ui.end_row();
                    for (sym, r) in &rows {
                        if ui.link(data::display(sym)).clicked() {
                            pick = Some(sym.clone());
                        }
                        match r {
                            None => {
                                match self.hub.feeds.get(&(sym.clone(), tf)).map(|f| &f.status) {
                                    Some(data::Status::Error(e)) => ui.label(egui::RichText::new(t("取れません", "failed")).color(th.up).size(11.5)).on_hover_text(e),
                                    _ => ui.label(egui::RichText::new(t("読み込み中…", "loading…")).color(th.dim).size(11.5)),
                                };
                            }
                            Some(r) => {
                                let num = |ui: &mut Ui, s: String, c: Color32| {
                                    ui.label(egui::RichText::new(s).monospace().size(11.5).color(c));
                                };
                                let pm = |v: f64| if v >= 0.0 { th.up } else { th.down };
                                let f2 = |v: f64| if v.is_finite() { format!("{v:+.2}") } else { "—".into() };
                                num(ui, fmt_price(r[0]), th.text);
                                num(ui, f2(r[1]), pm(r[1]));
                                num(ui, if r[2].is_finite() { format!("{:.1}", r[2]) } else { "—".into() }, if r[2] >= 70.0 { th.up } else if r[2] <= 30.0 { th.down } else { th.text });
                                num(ui, f2(r[3]), pm(r[3]));
                                num(ui, f2(r[4]), pm(r[4]));
                                num(ui, if r[5].is_finite() { format!("{:.2}", r[5]) } else { "—".into() }, if r[5] >= 2.0 { th.accent } else { th.text });
                            }
                        }
                        ui.end_row();
                    }
                });
                if rows.is_empty() {
                    ui.label(egui::RichText::new(t("条件に合う銘柄はありません。", "No symbols match.")).color(th.dim).size(12.0));
                }
            });
        });
        self.show_screener = open;
        if let Some(s) = pick {
            self.set_symbol(&s);
        }
    }

    /// リプレイの操作バー(上の中央)と、再生中の送り
    fn replay_tick(&mut self, ctx: &egui::Context, th: &Theme, now: f64) {
        if self.replay.is_none() {
            return;
        }
        let tz = self.s.tz_min;
        let p = self.active();
        let key = (p.cfg.symbol.clone(), p.cfg.tf);
        // それぞれの足が閉じた時刻
        let times: Vec<i64> = self.hub.feeds.get(&key).map(|f| f.bars.iter().enumerate().map(|(i, b)| f.bars.get(i + 1).map(|n| n.t).unwrap_or(i64::MAX).min(key.1.end(b.t))).collect()).unwrap_or_default();
        let Some(rp) = &mut self.replay else { return };
        // いまの画面の足を1本ずつ進む・戻る
        let step = |end: i64, fwd: bool| -> i64 {
            if fwd {
                times.get(times.partition_point(|t| *t <= end)).copied().unwrap_or(end)
            } else {
                let k = times.partition_point(|t| *t < end);
                if k >= 1 { times[k - 1] } else { end }
            }
        };
        let at_end = times.last().is_none_or(|l| rp.end >= *l);
        if rp.playing {
            if at_end {
                rp.playing = false;
            } else if now >= rp.next {
                rp.end = step(rp.end, true);
                rp.next = now + 1.0 / rp.speed as f64;
            }
            ctx.request_repaint_after(std::time::Duration::from_millis(30));
        }
        let mut stop = false;
        egui::Area::new(egui::Id::unique("replaybar")).anchor(Align2::CENTER_TOP, [0.0, if self.narrow { 108.0 } else { 64.0 }]).order(egui::Order::Foreground).show(ctx, |ui| {
            egui::Frame::popup(ui.style()).stroke(Stroke::new(1.0, th.accent)).show(ui, |ui| {
                ui.set_max_width((ctx.content_rect().width() - 32.0).min(560.0));
                ui.horizontal_wrapped(|ui| {
                    ui.label(egui::RichText::new(t("リプレイ", "Replay")).color(th.accent).size(12.0));
                    if ui.button("−1").on_hover_text(t("1本戻る", "Back one bar")).clicked() {
                        rp.end = step(rp.end, false);
                        rp.playing = false;
                    }
                    if ui.button(if rp.playing { t("止める", "Pause") } else { t("再生", "Play") }).clicked() {
                        rp.playing = !rp.playing && !at_end;
                        rp.next = now;
                    }
                    if ui.button("+1").on_hover_text(t("1本進む", "Forward one bar")).clicked() {
                        rp.end = step(rp.end, true);
                        rp.playing = false;
                    }
                    for sp in [1.0, 2.0, 5.0, 10.0] {
                        ui.selectable_value(&mut rp.speed, sp, format!("{sp}x"));
                    }
                    ui.label(egui::RichText::new(sumi_core::timefmt::fmt_full(rp.end, tz)).monospace().size(11.5));
                    if ui.button(t("終了", "Exit")).clicked() {
                        stop = true;
                    }
                });
            });
        });
        if stop {
            self.replay = None;
        }
    }

    fn show_toasts(&mut self, ctx: &egui::Context, th: &Theme, now: f64) {
        for tt in &mut self.toasts {
            if tt.1 < 0.0 {
                tt.1 = now + 7.0;
            }
        }
        self.toasts.retain(|tt| tt.1 > now);
        if self.toasts.is_empty() {
            return;
        }
        egui::Area::new(egui::Id::unique("toasts")).anchor(Align2::RIGHT_BOTTOM, [-14.0, -14.0]).order(egui::Order::Foreground).interactable(false).show(ctx, |ui| {
            for (msg, _) in &self.toasts {
                egui::Frame::popup(ui.style()).stroke(Stroke::new(1.0, th.accent)).show(ui, |ui| {
                    ui.label(egui::RichText::new(msg).size(13.0));
                });
                ui.add_space(4.0);
            }
        });
    }
}

/// 値段がアラートの線に届いた・通りぬけたか。
/// 線と同じ値段から始まったとき(現在値で追加した直後)は、いちど離れて戻ってきたら鳴らす
fn crossed(last: Option<f64>, price: f64, line: f64) -> bool {
    last.is_some_and(|l| l != line && (l - line) * (price - line) <= 0.0)
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        crate::JA.store(!self.s.english, std::sync::atomic::Ordering::Relaxed);
        let th = Theme::new(self.s.theme, self.s.jp_candles).with_custom(self.s.custom_candles.then_some((self.s.up_rgb, self.s.down_rgb)), self.s.bg_custom.then_some(self.s.bg_rgb));
        let th_key = hash_str(&format!("{:?}{}{}{:?}{:?}{}{:?}", self.s.theme, self.s.jp_candles, self.s.custom_candles, self.s.up_rgb, self.s.down_rgb, self.s.bg_custom, self.s.bg_rgb));
        if self.theme_applied != Some(th_key) {
            th.apply(&ctx);
            self.theme_applied = Some(th_key);
        }
        let now = ui.input(|i| i.time);
        let now_ms = crate::now_ms();
        self.handle_drops(&ctx);
        // 値段の取り先は、取りに行く前に決めておく(あとだと、起動してすぐの取得が違う所へ行って失敗する)
        if self.hub.mt5_base != self.s.sync_url || self.hub.mt5_key != self.s.sync_key {
            self.hub.mt5_base = self.s.sync_url.clone();
            self.hub.mt5_key = self.s.sync_key.clone();
        }
        if self.hub.yahoo_proxy != self.s.yahoo_proxy {
            self.hub.yahoo_proxy = self.s.yahoo_proxy.clone();
        }
        // 画面の足・比べる銘柄の足・上位の足で計算する指標の足
        for p in self.pops.iter().map(|p| &p.1).chain(self.panes.iter().filter(|_| !self.solo)) {
            let sym = &p.cfg.symbol;
            self.hub.ensure(&(sym.clone(), p.cfg.tf), now);
            for c in &p.cfg.compare {
                self.hub.ensure(&(c.clone(), p.cfg.tf), now);
            }
            for tf in p.cfg.inds.iter().chain(&self.s.global_inds).filter(|i| i.shown(p.cfg.tf)).filter_map(|i| i.tf).filter(|t| t.ms() > p.cfg.tf.ms()) {
                self.hub.ensure(&(sym.clone(), tf), now);
            }
        }
        self.sizers_tick(now);
        if self.solo {
            self.hub.tick(now, &[]);
            egui::CentralPanel::no_frame().show(ui, |ui| self.pop_ui(ui, &th, now_ms, 0));
            self.show_toasts(&ctx, &th, now);
            return;
        }
        self.tiny = ctx.content_rect().size().min_elem() < 500.0;
        self.undo_tick(&ctx, now);
        // 画像を撮っているあいだは、チャートに重なるものを出さない
        if self.shot.is_none() {
            self.replay_tick(&ctx, &th, now);
            self.screener(&ctx, &th, now);
            self.lot_window(&ctx, &th, now);
            self.backtest(&ctx, &th);
            self.mt5_window(&ctx, &th, now);
        }
        self.mt5_warm_tick(now);
        let screen = ctx.content_rect();
        self.narrow = screen.width() < NARROW;
        self.side_sheet &= self.narrow;
        // 指で押すところは大きくする
        // (触れているあいだだけ大きくすると、押した瞬間に並びがずれて、離したときに別のボタンの上になる)
        let big = self.narrow || self.coarse;
        let sheet = self.side_sheet;
        let watch: Vec<String> = if sheet || (self.s.show_side && !self.narrow) { self.watch_vis.clone() } else { Vec::new() };
        self.hub.tick(now, &watch);
        self.net_tick(now);
        self.check_alerts(now, now_ms, &ctx);

        self.shot_tick(&ctx);
        egui::Panel::top("bar").exact_size(if self.narrow { 44.0 } else { 36.0 }).resizable(false).show(ui, |ui| {
            if big {
                ui.spacing_mut().interact_size.y = 32.0;
                ui.spacing_mut().button_padding = vec2(7.0, 6.0);
            }
            self.toolbar(ui, &th)
        });
        self.close_by_esc(&ctx);
        if sheet {
            egui::CentralPanel::default().show(ui, |ui| self.side(ui, &th));
            self.windows(&ctx, &th);
            self.show_toasts(&ctx, &th, now);
            return;
        }
        egui::Panel::left("tools").exact_size(36.0).resizable(false).show(ui, |ui| {
            egui::ScrollArea::vertical().scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden).show(ui, |ui| self.tool_rail(ui, &th));
        });
        if self.s.show_side && !self.narrow {
            egui::Panel::right("side").default_size(236.0).size_range(180.0..=420.0).show(ui, |ui| self.side(ui, &th));
        }
        egui::CentralPanel::no_frame().show(ui, |ui| self.grid(ui, &th, now_ms));
        self.pop_windows(&ctx, &th, now_ms);
        if self.shot.is_none() {
            self.fav_bar(&ctx, &th);
            self.windows(&ctx, &th);
            self.show_toasts(&ctx, &th, now);
        }
    }

    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        // チャート1つだけの窓(ブラウザ版)は、元の窓の設定を上書きしない
        if self.solo {
            return;
        }
        self.s.pops = self.pops.iter().map(|p| p.1.cfg.clone()).collect();
        self.s.panes = self.panes.iter().map(|p| p.cfg.clone()).collect();
        eframe::set_value(storage, eframe::APP_KEY, &self.s);
    }
}

/// ブラウザ版で ?solo=番号 が付いていれば、その番号
fn solo_param() -> Option<usize> {
    #[cfg(target_arch = "wasm32")]
    {
        let q = web_sys::window()?.location().search().ok()?;
        q.trim_start_matches('?').split('&').find_map(|kv| kv.strip_prefix("solo=")).and_then(|v| v.parse().ok())
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        None
    }
}

/// 指で操作する端末か。起動したときに決め、途中では変えない
fn coarse_pointer() -> bool {
    #[cfg(target_arch = "wasm32")]
    {
        web_sys::window().and_then(|w| w.match_media("(pointer: coarse)").ok().flatten()).is_some_and(|m| m.matches())
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        false
    }
}

/// 同じ名前のスクリプトが2つあれば、後の方の名前を変える(前の版では作れてしまい、片方を消すと両方消えた)
fn split_twins(s: &mut Saved) {
    for k in 1..s.scripts.len() {
        let name = s.scripts[k].name.clone();
        if s.scripts[..k].iter().any(|d| d.name == name) {
            s.scripts[k].name = crate::merge::free_name(&name, |n| s.scripts.iter().any(|d| d.name == n));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn alert_line_needs_a_real_crossing() {
        assert!(!crossed(None, 100.0, 100.0));
        // 現在値で追加した直後に、少し動いただけでは鳴らない
        assert!(!crossed(Some(100.0), 101.0, 100.0));
        assert!(crossed(Some(101.0), 100.0, 100.0));
        assert!(crossed(Some(101.0), 99.0, 100.0));
        assert!(!crossed(Some(101.0), 102.0, 100.0));
    }

    /// 暗号化を知らない前の版は、包みを「全部消された設定」と取り違えず、読めないと言って止まる
    #[test]
    fn older_apps_stop_at_encrypted_data() {
        let base = App::default_doc();
        let boxed = crate::seal::Seal::create("ひみつの合言葉です").unwrap().wrap(&base).unwrap();
        let stops = |v: Value| serde_json::from_value::<Saved>(v).is_err();
        assert!(stops(boxed.clone()));
        let mut local = base.clone();
        for step in 0..4 {
            match step {
                1 => local["panes"][0]["symbol"] = json!("BINANCE:ETHUSDT"),
                2 => local["lists"].as_array_mut().unwrap().truncate(1),
                3 => local["tz_min"] = json!(60),
                _ => {}
            }
            assert!(stops(crate::merge::merge3(&base, &local, &boxed)), "{step}");
            assert!(stops(crate::merge::merge3(&base, &boxed, &local)), "{step}");
        }
    }

    #[test]
    fn first_sync_keeps_what_was_added_here() {
        let base = App::default_doc();
        assert!(base.get("fb_session").is_none() && base.get("sync_uid").is_none());
        // 同期先: 配色と画面の銘柄を変え、FX のリストを消してある
        let mut remote = base.clone();
        remote["theme"] = json!("Washi");
        remote["panes"][0]["symbol"] = json!("YAHOO:7203.T");
        remote["lists"].as_array_mut().unwrap().remove(1);
        // この端末: 線を1本描き、スクリプトを足し、銘柄を変えてある
        let mut local = base.clone();
        local["drawings"] = json!({"BINANCE:BTCUSDT": [{"kind": "HLine", "pts": [[1, 5.0]], "color": [1, 2, 3, 4], "width": 1.0, "text": "", "id": 7}]});
        local["scripts"].as_array_mut().unwrap().push(json!({"name": "mine", "src": "x"}));
        local["panes"][0]["symbol"] = json!("BINANCE:ETHUSDT");
        let m = crate::merge::merge3(&base, &remote, &local);
        assert_eq!(m["theme"], json!("Washi"));
        assert_eq!(m["panes"][0]["symbol"], json!("YAHOO:7203.T"));
        assert_eq!(m["lists"].as_array().unwrap().len(), 2);
        assert_eq!(m["drawings"]["BINANCE:BTCUSDT"][0]["id"], json!(7));
        assert!(m["scripts"].as_array().unwrap().iter().any(|s| s["name"] == "mine"));
        assert!(serde_json::from_value::<Saved>(m).is_ok());
    }

    #[test]
    fn old_saved_data_gets_ids() {
        let mut v = serde_json::to_value(Saved::default()).unwrap();
        v["drawings"] = json!({"X": [{"kind": "HLine", "pts": [[1, 0.1]], "color": [1, 2, 3, 4], "width": 1.0, "text": ""}]});
        let mut s: Saved = serde_json::from_value(v).unwrap();
        fill_ids(&mut s);
        assert!(s.drawings["X"][0].id > 0);
        // 番号も値段も、JSON を通してずれない
        let back: Saved = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
        assert_eq!((back.drawings["X"][0].id, back.drawings["X"][0].pts[0].1), (s.drawings["X"][0].id, 0.1));
    }
}
