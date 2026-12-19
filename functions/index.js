// Sumi Chart のブラウザ版は、ブラウザの制限で Yahoo Finance に直接つなげないので、ここを通す。
// ログインした本人(Firebase Auth の ID トークンを持つ人)だけが使える。だれでも使える中継にはしない。
// 登録は Firebase の設定で止めないかぎり誰でもできるので、functions/.env に
//   ALLOWED_EMAILS=自分のメールアドレス,家族のメールアドレス
// と書いておくと、その人だけに絞れる(書かなければ、ログインした人なら使える)。
// メールアドレスは登録のときに本人か確かめていないので、書く前に自分(家族)の登録を済ませておくこと。
// 先にほかの人がそのアドレスで登録していると、その人が通ってしまう。確実にしたいときは、
// Firebase コンソールの Authentication に出る「ユーザー UID」で
//   ALLOWED_UIDS=xxxxxxxx,yyyyyyyy
// と書く。両方書いたときは、どちらかに合えば使える。
// 中継するのは値段のチャート(v8/finance/chart)だけ。

const { onRequest } = require("firebase-functions/v2/https");
const { initializeApp } = require("firebase-admin/app");
const { getAuth } = require("firebase-admin/auth");

initializeApp();

const UPSTREAM = "https://query1.finance.yahoo.com/";

const list = (s) => (s || "").split(",").map((x) => x.trim()).filter(Boolean);
const ALLOWED = list(process.env.ALLOWED_EMAILS).map((s) => s.toLowerCase());
const UIDS = list(process.env.ALLOWED_UIDS);

function allowed(user) {
  if (!ALLOWED.length && !UIDS.length) return true;
  return UIDS.includes(user.uid) || ALLOWED.includes(String(user.email || "").toLowerCase());
}

// 中継先の URL。"%2e%2e" なども URL として解いたあとの場所で確かめる。値段のチャート以外なら null
function upstream(original) {
  const rest = original.replace(/^\/yahoo\//, "");
  if (!rest.startsWith("v8/finance/chart/") || /\\|@|\/\/|%2f|%5c/i.test(rest)) return null;
  const u = new URL(rest, UPSTREAM);
  return u.origin === new URL(UPSTREAM).origin && u.pathname.startsWith("/v8/finance/chart/") ? u.href : null;
}

function token(req) {
  const h = req.get("authorization") || "";
  if (h.startsWith("Bearer ")) return h.slice(7);
  // Firebase Hosting から来たときは、__session クッキーだけが渡される
  const m = (req.get("cookie") || "").match(/(?:^|;\s*)__session=([^;]+)/);
  return m ? decodeURIComponent(m[1]) : "";
}

exports.yahoo = onRequest({ region: "asia-northeast1", maxInstances: 2, memory: "256MiB", timeoutSeconds: 30 }, async (req, res) => {
  res.set("Cache-Control", "private, no-store");
  if (req.method !== "GET") return res.status(405).send("GET only");
  let user;
  try {
    user = await getAuth().verifyIdToken(token(req));
  } catch {
    return res.status(401).send("ログインしてください");
  }
  if (!allowed(user)) {
    return res.status(403).send("このアカウントでは使えません");
  }
  const url = upstream(req.originalUrl);
  if (!url) {
    return res.status(403).send("not allowed");
  }
  try {
    const up = await fetch(url, { headers: { "User-Agent": "Mozilla/5.0 (sumi-chart)" }, signal: AbortSignal.timeout(15000) });
    res.status(up.status).type("application/json").send(Buffer.from(await up.arrayBuffer()));
  } catch (e) {
    res.status(502).send(String(e));
  }
});
