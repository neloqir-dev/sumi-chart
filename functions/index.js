// Sumi Chart のブラウザ版は、ブラウザの制限で Yahoo Finance に直接つなげないので、ここを通す。
// ログインした本人(Firebase Auth の ID トークンを持つ人)だけが使える。だれでも使える中継にはしない。
// 登録は Firebase の設定で止めないかぎり誰でもできるので、functions/.env に
//   ALLOWED_EMAILS=自分のメールアドレス,家族のメールアドレス
// と書いておくと、その人だけに絞れる(書かなければ、ログインした人なら使える)。
// 中継するのは値段のチャート(v8/finance/chart)だけ。

const { onRequest } = require("firebase-functions/v2/https");
const { initializeApp } = require("firebase-admin/app");
const { getAuth } = require("firebase-admin/auth");

initializeApp();

const UPSTREAM = "https://query1.finance.yahoo.com/";

const ALLOWED = (process.env.ALLOWED_EMAILS || "").split(",").map((s) => s.trim().toLowerCase()).filter(Boolean);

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
  if (ALLOWED.length && !ALLOWED.includes(String(user.email || "").toLowerCase())) {
    return res.status(403).send("このアカウントでは使えません");
  }
  const rest = req.originalUrl.replace(/^\/yahoo\//, "");
  if (!rest.startsWith("v8/finance/chart/") || rest.includes("..") || rest.includes("@") || rest.includes("//")) {
    return res.status(403).send("not allowed");
  }
  try {
    const up = await fetch(UPSTREAM + rest, { headers: { "User-Agent": "Mozilla/5.0 (sumi-chart)" }, signal: AbortSignal.timeout(15000) });
    res.status(up.status).type("application/json").send(Buffer.from(await up.arrayBuffer()));
  } catch (e) {
    res.status(502).send(String(e));
  }
});
