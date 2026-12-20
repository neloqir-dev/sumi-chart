#!/bin/bash
# Sumi Chart のブラウザ版を、自分の Firebase プロジェクトに置く。
#
#   ./scripts/firebase-deploy.sh <プロジェクト ID>            ページ・Firestore のルール・Yahoo の中継(要 Blaze プラン)
#   ./scripts/firebase-deploy.sh <プロジェクト ID> --no-yahoo  ページと Firestore のルールだけ(無料の Spark プランで足りる)
#
# 先に `firebase login` をしておく。プロジェクトで Authentication(メール/パスワード)と Firestore を有効にしておく。
set -euo pipefail
cd "$(dirname "$0")/.."

PROJECT="${1:?プロジェクト ID を指定してください}"
ONLY="hosting,firestore:rules,functions"
if [[ "${2:-}" == "--no-yahoo" ]]; then ONLY="hosting,firestore:rules"; fi

# 中継を使ってよい人が決まっていなければ、先に知らせる(決まるまで、中継はだれにも応えない)
if [[ "$ONLY" == *functions* ]] && ! grep -qsE '^ALLOWED_(UIDS|EMAILS)=.+' functions/.env; then
  echo "注意: functions/.env に、Yahoo の中継を使ってよい人がまだ書かれていません。株・FX の値段は出ません。"
  echo "      置いたあとに登録して、「設定 → 同期」に出るユーザー UID を次のように書き、もう一度このスクリプトを動かしてください。"
  echo "      ALLOWED_UIDS=ここにユーザー UID"
fi

echo "== ブラウザ版を作る"
./build-web.sh

echo "== ウェブアプリの設定(公開してよい識別子)を web/firebase-config.json に書く"
APP_ID=$(firebase apps:list WEB --project "$PROJECT" --json | node -e 'let s="";process.stdin.on("data",d=>s+=d).on("end",()=>{const r=JSON.parse(s).result||[];console.log(r[0]?r[0].appId:"")})')
if [[ -z "$APP_ID" ]]; then
  firebase apps:create WEB "Sumi Chart" --project "$PROJECT" >/dev/null
  APP_ID=$(firebase apps:list WEB --project "$PROJECT" --json | node -e 'let s="";process.stdin.on("data",d=>s+=d).on("end",()=>console.log(JSON.parse(s).result[0].appId))')
fi
firebase apps:sdkconfig WEB "$APP_ID" --project "$PROJECT" --json \
  | node -e 'let s="";process.stdin.on("data",d=>s+=d).on("end",()=>{const c=JSON.parse(s).result.sdkConfig;process.stdout.write(JSON.stringify({apiKey:c.apiKey,projectId:c.projectId},null,1))})' \
  > web/firebase-config.json

if [[ "$ONLY" == *functions* ]]; then
  echo "== Yahoo の中継の部品を入れる"
  (cd functions && npm install --omit=dev --no-audit --no-fund)
fi

echo "== 置く ($ONLY)"
CONFIG=firebase.json
if [[ "$ONLY" != *functions* ]]; then
  # 中継の関数が無いときは、/yahoo/ への振り分けを外した設定で置く
  CONFIG=.firebase-noyahoo.json
  node -e 'const c=require("./firebase.json");c.hosting.rewrites=[];delete c.functions;require("fs").writeFileSync(process.argv[1],JSON.stringify(c,null,1))' "$CONFIG"
fi
firebase deploy --config "$CONFIG" --project "$PROJECT" --only "$ONLY"
echo "できました: https://$PROJECT.web.app"
