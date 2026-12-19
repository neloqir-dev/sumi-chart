// Sumi Chart のブラウザ版は、ブラウザの制限で Yahoo Finance に直接つなげないので、ここを通す。
// ログインした本人(Firebase Auth の ID トークンを持つ人)だけが使える。だれでも使える中継にはしない。
// 中継するのは値段のチャート(v8/finance/chart)だけ。

const { onRequest } = require("firebase-functions/v2/https");
const { initializeApp } = require("firebase-admin/app");
const { getAuth } = require("firebase-admin/auth");

initializeApp();

const UPSTREAM = "https://query1.finance.yahoo.com/";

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
  try {
    await getAuth().verifyIdToken(token(req));
  } catch {
    return res.status(401).send("ログインしてください");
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
