# Sumi Chart(墨チャート)

株・FX・暗号資産のチャートを見るためのアプリです。Rust で書いていて、Mac・Windows・Linux のアプリとしても、ブラウザ(スマホ・タブレット含む)でも動きます。
MetaTrader 5(MT5)とつなぐと、MT5 で見られる銘柄の足を、過去までさかのぼってチャートに出せます。
動くのを確かめたのは Mac(アプリ版・ブラウザ版、Mac 版の MT5)だけです。Windows・Linux はビルドできる作りですが、試していません。

![4つに分けた画面(BTCUSDT 1時間足・ETHUSDT 4時間足・USDJPY 日足・金先物 日足)](docs/images/screenshot-grid.png)

![1つのチャート(BTCUSDT 1時間足に移動平均・出来高・RSI)](docs/images/screenshot-single.png)

![線を引いたチャート(BTCUSDT 1時間足にトレンドライン・水平線・四角・フィボナッチ)](docs/images/screenshot-drawing.png)

![スクリーナー(リストの銘柄を RSI・移動平均との差・出来高で並べる)](docs/images/screenshot-screener.png)

<img src="docs/images/screenshot-phone.png" width="320" alt="スマートフォンの幅で開いた画面(BTCUSDT 1時間足に移動平均・出来高・RSI)">

画面は 2026-12-08 にブラウザ版で撮ったものです。値段は撮ったときの実際の相場で、リストや設定は見本用の初期のままです。

> **個人で使うための道具です。** 売買はしません。表示する値段や指標は、投資の判断をすすめるものではありません。
> TradingView・MetaQuotes(MT5)・Yahoo・Binance とは関係がありません。

## できること

- **チャート**:ローソク足・平均足・バー・ライン・エリア。1つの画面を最大 3×3 に分けて並べる(8通り)。チャートを別のウィンドウへ出して、別のモニターに置ける
- **指標**:44種類(移動平均の仲間、ボリンジャーバンド、一目均衡表、MACD、RSI、ストキャスティクス、ADX、ATR、VWAP、スーパートレンドなど)
- **描画**:トレンドライン・水平線・フィボナッチ・チャネル・四角・楕円・矢印・文字・手書き・XABCD・ポジションなど16種類
- **自作指標**:かんたんなスクリプトで指標を書ける(エラーは行番号つきで出る)
- **ストラテジー検証・スクリーナー・アラート**:アラートは画面の通知のほか、指定した URL(Discord などの Webhook)にも送れる
- **ウォッチリスト**:何千銘柄のリストでも、見えている行だけ描くので重くならない。名前で探してリストを切り替えられる
- **AI に聞く**:今見ているチャートの足と指標を渡して、Claude に質問できる(自分の Anthropic API キーが必要)
- **端末どうしの同期**:画面の並び・指標・リスト・描画・アラートを、PC・スマホ・タブレットでそろえる。置き場は自分の Firebase か、自分で動かす sumi-serve。2台で同時に変えても、線やリストの銘柄などは項目ごとにまとめるので、両方の変更が残る

### 取れるデータ

| 取り先 | 銘柄 | しくみ |
| --- | --- | --- |
| Binance | 暗号資産 | 公開されている相場データ(キーは要らない)。リアルタイムで更新 |
| Yahoo Finance | 世界の株・指数・FX | 公開されていない取り出し口を使う(下の「注意」を読んでください) |
| MetaTrader 5 | 使っている業者が出している銘柄すべて | 自分の MT5 から、同じ PC の中でファイルを受け渡す |

## 動かし方

Rust(stable)が要ります。

### アプリとして動かす

```bash
cargo run --release -p sumi-chart
```

### ブラウザで動かす

初回だけ、WASM を作る道具を入れます(`wasm-bindgen-cli` は `Cargo.lock` の `wasm-bindgen` と同じ版にします)。

```bash
rustup target add wasm32-unknown-unknown
```

```bash
cargo install wasm-bindgen-cli --version 0.2.130
```

ブラウザ版を作って、sumi-serve で配ります。

```bash
./build-web.sh
```

```bash
cargo run --release -p sumi-serve
```

`http://127.0.0.1:4174` を開きます。sumi-serve は、ブラウザから直接は取れない株・FX の値段を中継し、同期データを `sumi-state.json` に保存します。

同じ Wi-Fi のスマホからも開くときは `--lan` を付けます。**このときは必ず `--key` で合言葉を付けてください**(付けないと、同じネットワークの誰でも同期データを読み書きできます)。

```bash
cargo run --release -p sumi-serve -- --lan --key あいことば
```

アプリやブラウザの「設定 → 同期」に、同じ合言葉を入れます。

## どこからでも使う(Firebase)

自分の Firebase プロジェクトにブラウザ版を置くと、外出先のスマホからも `https://<プロジェクト ID>.web.app` で開けて、設定や描画が同期されます(Mac を閉じていても使えます)。

1. [Firebase コンソール](https://console.firebase.google.com/)でプロジェクトを作る
2. 「Authentication」で「メール/パスワード」を有効にする
3. 「Firestore Database」を作る(場所は `asia-northeast1` など近いところ)
4. 株・FX(Yahoo)の値段もブラウザ版で見たいときは、プロジェクトを Blaze プランにする(中継の関数に必要。個人で使う量なら無料枠に収まります)
5. Firebase CLI でログインして、置く

```bash
firebase login
```

```bash
./scripts/firebase-deploy.sh <プロジェクト ID>
```

Yahoo の中継を置かない(Spark プランのまま)ときは `--no-yahoo` を付けます。暗号資産(Binance)の値段は中継なしで見られます。

6. 各端末で `https://<プロジェクト ID>.web.app` を開き、「設定 → 同期」で登録・ログインする。スマホはブラウザの「ホーム画面に追加」で、アプリのように開けます
7. アプリ版(Mac・Windows・Linux)は「設定 → 同期」で「Firebase」を選び、プロジェクト ID とウェブ API キー(Firebase の「プロジェクトの設定」にある値)を入れてログインします

- データは `users/<自分の uid>/sumi/` に置かれ、Firestore のルール(`firestore.rules`)で本人しか読み書きできません
- Yahoo の中継(`functions/`)は、ログインした本人しか使えません。だれでも使える中継にはしていません
- MT5 の銘柄は、MT5 を動かしている PC の sumi-serve からしか見られません

## MetaTrader 5 とつなぐ

1. MT5 を入れて、業者の口座(デモ口座でも可)でログインしておきます
2. sumi-serve を起動すると、MT5 を見つけて、`mt5/SumiBridge.mq5` を MT5 の `MQL5/Experts` に入れてコンパイルします(Mac 版の MT5 と Windows 版。場所が違うときは `--mt5 <MT5 のデータフォルダ>`)
3. MT5 を起動し直し、どれか1つのチャートに SumiBridge を置きます(1つで全銘柄を扱います)
4. 古い足まで全部ほしいときは、MT5 の「ツール → オプション → チャート」の「チャートの最大バー数」を Unlimited にして、MT5 を起動し直します

SumiBridge は**売買もネットへの接続もしません**。MT5 のフォルダにファイルを書き、同じ PC の sumi-serve がそれを読みます。受け取った足は `sumi-mt5/` に保存します。

- ツールバーの「MT5」から、グループやリストの銘柄を、過去の足までまとめて取り寄せられます。ウォッチリストの銘柄を選んで、その銘柄だけ取ることもできます
- MT5 は銘柄ごとに1分足の全履歴を業者から取ります。**1銘柄あたり百数十 MB**(長い FX は 500 MB 前後)、MT5 のフォルダが大きくなります
- MT5 の気配値表示に入れられる銘柄の数には上限があります。いっぱいになると、SumiBridge は2分以上使っていない銘柄を外してから入れます(チャートを開いている銘柄は外しません)
- 1分・3分・5分足は、ふだんは直近1か月だけ取ります(設定 → データ で過去まで取れます)

### 測ったもの

2026-12-08、Apple M5・MT5 build 6380・MetaQuotes のデモサーバー。

- まだ持っていない銘柄の週足・月足・日足を開いたとき:**約20秒で直近10か月ぶんが出て**、75〜115秒で全期間がそろった(NZDJPY 週足・EURGBP 月足・GBPUSD 日足)。MT5 は新しい年から取ってくるので、1時間足から仮の足を作って先に出している
- まとめて取り寄せ:同時に5〜8銘柄を取り、業者からの受信は 8〜15 MB/秒だった(1銘柄ずつだったときは 4.3 MB/秒)
- 6,334銘柄のウォッチリストを開いても、ブラウザ版で 120 コマ/秒のままだった

## 注意

- **Yahoo Finance**:公開されている API ではありません。Yahoo の利用規約の範囲で、個人で使ってください。予告なく取れなくなることがあります。商用での利用はできません
- **MT5 のデータ**:業者が出しているデータです。業者の規約に従ってください
- **AI**:API キーは、その端末の中にだけ保存します(同期しません)。質問するとき、チャートの足と指標の値を Anthropic の API に送ります
- **アラートの Webhook**:設定した URL に、銘柄・値段・条件を送ります

- **Firebase**:同期を Firebase にした場合、同期する中身を自分の Firebase プロジェクトに送ります。パスワードは端末に残さず、ログインの印(トークン)だけを残します

外へ通信する先は、上の Binance・Yahoo・Anthropic、自分の Firebase プロジェクト、自分で設定した Webhook の URL だけです。

## フォルダ

| 場所 | 中身 |
| --- | --- |
| `app/` | チャートのアプリ(egui / eframe)。アプリ版とブラウザ版の両方 |
| `core/` | 指標の計算・自作指標のスクリプト・時刻 |
| `server/` | sumi-serve(ブラウザ版の配信・値段の中継・同期・MT5 との橋渡し) |
| `mt5/SumiBridge.mq5` | MT5 で動かす橋渡しの EA |
| `web/` | ブラウザ版のページ(`./build-web.sh` で `web/pkg/` ができる) |
| `firebase.json`・`firestore.rules`・`functions/` | Firebase に置くときの設定・データの権限・Yahoo の中継 |
| `scripts/firebase-deploy.sh` | 自分の Firebase プロジェクトに置く |

テストは `cargo test --release` です。

## ライセンス

MIT License(`LICENSE`)。

### 商標

- MetaTrader・MetaTrader 5・MT5・MQL5 は MetaQuotes Ltd の登録商標です
- TradingView は TradingView, Inc. の登録商標です
- Yahoo は Yahoo Inc.、Binance は Binance Holdings Ltd.、Claude は Anthropic PBC、Firebase は Google LLC の商標です
- 「日経平均」「日経225」は株式会社日本経済新聞社の商標です。指数の値は Yahoo Finance から、使う人がそれぞれの端末で取得します(このリポジトリには入っていません)

Sumi Chart はこれらの会社と関係がなく、承認や推奨を受けたものではありません。
