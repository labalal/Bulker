// ==UserScript==
// @name         Bulker Download (unofficial)
// @namespace    https://github.com/labalal/Bulker
// @version      1.0.0
// @description  Adds a "Download with Bulker" button on Apple Music / YouTube Music pages. Copies a ready-to-paste `bulker-rs music "<url>"` command to the clipboard — no server, nothing leaves your browser.
// @author       labalal (unofficial community extension, not affiliated with Apple or Google)
// @match        https://music.apple.com/*
// @match        https://music.youtube.com/*
// @match        https://www.youtube.com/watch*
// @run-at       document-idle
// @grant        none
// @license      MIT
// ==/UserScript==

(function () {
  "use strict";

  const isApple = location.hostname.includes("apple.com");
  const commandFor = (url) =>
    isApple
      ? `bulker-rs music "${url}" --apple-codec aac --no-push`
      : `bulker-rs music "${url}" --format opus --no-push`;

  function toast(msg) {
    const el = document.createElement("div");
    el.textContent = msg;
    el.style.cssText =
      "position:fixed;right:16px;bottom:72px;z-index:2147483647;background:#111;color:#fff;" +
      "font:13px/1.4 system-ui,sans-serif;padding:10px 14px;border-radius:10px;max-width:320px;" +
      "box-shadow:0 4px 20px rgba(0,0,0,.4)";
    document.body.appendChild(el);
    setTimeout(() => el.remove(), 4000);
  }

  async function copyCommand() {
    const cmd = commandFor(location.href);
    try {
      await navigator.clipboard.writeText(cmd);
      toast("Copied — paste in your terminal: " + cmd);
    } catch {
      // clipboard permission denied: show the command so it can be copied by hand
      toast("Run in terminal: " + cmd);
    }
  }

  const btn = document.createElement("button");
  btn.textContent = "⬇ Bulker";
  btn.title = "Copy a bulker-rs download command for this page";
  btn.style.cssText =
    "position:fixed;right:16px;bottom:16px;z-index:2147483647;background:#fa2d48;color:#fff;" +
    "font:600 13px system-ui,sans-serif;padding:10px 14px;border-radius:999px;border:0;cursor:pointer;" +
    "box-shadow:0 4px 20px rgba(0,0,0,.4)";
  if (!isApple) btn.style.background = "#ff0033";
  btn.addEventListener("click", copyCommand);
  document.body.appendChild(btn);

  document.addEventListener("keydown", (e) => {
    if (e.altKey && e.key.toLowerCase() === "b") copyCommand();
  });
})();
