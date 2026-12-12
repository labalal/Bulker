"use strict";
// Works in Chromium-based browsers and Firefox (Gecko): chrome.* promise
// APIs are available in MV3 popups on both engines.
const api = globalThis.browser || globalThis.chrome;
const BRIDGE = "http://127.0.0.1:37645";

const status = (msg, ok = true) => {
  const el = document.getElementById("status");
  el.textContent = msg;
  el.style.color = ok ? "#0a7d33" : "#b00020";
};

async function post(path, payload) {
  let resp;
  try {
    resp = await fetch(BRIDGE + path, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(payload),
    });
  } catch {
    throw new Error(`bridge unreachable at ${BRIDGE} — start it with: bulker-rs bridge`);
  }
  const j = await resp.json().catch(() => ({}));
  if (!j.ok) throw new Error(`[${j.part || path}] ${j.error || resp.statusText}`);
  return j;
}

const toWire = (c) => ({
  name: c.name,
  value: c.value,
  domain: c.domain,
  path: c.path || "/",
  secure: !!c.secure,
  httpOnly: !!c.httpOnly,
  expirationDate: c.expirationDate ? Math.floor(c.expirationDate) : 0,
});

async function sendYouTube() {
  const cookies = [];
  for (const domain of ["youtube.com", "google.com"]) {
    cookies.push(...(await api.cookies.getAll({ domain })));
  }
  if (!cookies.length) throw new Error("no YouTube cookies found — sign in to YouTube Music in this browser first");
  const j = await post("/cookies", { cookies: cookies.map(toWire) });
  status(`✅ YouTube cookies sent (${j.count} cookies → ${j.wrote})`);
}

async function sendApple() {
  const cookies = await api.cookies.getAll({ domain: "apple.com" });
  const tok = cookies.find((c) => c.name === "media-user-token");
  if (!tok) throw new Error("no media-user-token cookie — sign in to music.apple.com in this browser first");
  const j = await post("/apple-token", { token: tok.value });
  status(`✅ Apple token sent (→ ${j.wrote})`);
}

async function copyCommand() {
  const [tab] = await api.tabs.query({ active: true, currentWindow: true });
  const url = tab?.url || "";
  if (!/^https:\/\//.test(url)) throw new Error("open an Apple Music / YouTube Music page first");
  const cmd = /(^|\.)apple\.com/.test(new URL(url).hostname)
    ? `bulker-rs music "${url}" --apple-codec aac --no-push`
    : `bulker-rs music "${url}" --format opus --no-push`;
  await navigator.clipboard.writeText(cmd);
  status(`✅ Copied — paste in terminal:\n${cmd}`);
}

const wrap = (fn) => async () => {
  try {
    await fn();
  } catch (e) {
    status(`❌ ${e.message || e}`, false);
  }
};
document.getElementById("yt").addEventListener("click", wrap(sendYouTube));
document.getElementById("apple").addEventListener("click", wrap(sendApple));
document.getElementById("cmd").addEventListener("click", wrap(copyCommand));
