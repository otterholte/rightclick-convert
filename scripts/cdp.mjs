// Drives a running RightClick Convert window through WebView2's debugging port, for tests.
//   set WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS=--remote-debugging-port=9333 and start rightclick-convert.exe, then:
//   node scripts/cdp.mjs 9333 shot out.png
//   node scripts/cdp.mjs 9333 eval "document.title"
const [port, cmd, arg, match] = process.argv.slice(2);
import { writeFileSync } from "node:fs";

async function target() {
  for (let i = 0; i < 50; i++) {
    try {
      const list = await (await fetch(`http://127.0.0.1:${port}/json`)).json();
      const page = list.find((t) => t.type === "page" && (!match || (match === "main" ? !t.url.includes("toast") : t.url.includes(match))));
      if (page) return page;
    } catch {}
    await new Promise((r) => setTimeout(r, 200));
  }
  throw new Error("no debuggable RightClick Convert window found");
}

const page = await target();
const ws = new WebSocket(page.webSocketDebuggerUrl);
await new Promise((res, rej) => { ws.onopen = res; ws.onerror = rej; });
let id = 0;
const pending = new Map();
ws.onmessage = (m) => {
  const msg = JSON.parse(m.data);
  if (msg.id && pending.has(msg.id)) { pending.get(msg.id)(msg); pending.delete(msg.id); }
};
const send = (method, params = {}) => new Promise((res) => { const i = ++id; pending.set(i, res); ws.send(JSON.stringify({ id: i, method, params })); });

if (cmd === "shotdark" || cmd === "shotlight") { await send("Emulation.setEmulatedMedia", { features: [{ name: "prefers-color-scheme", value: cmd === "shotdark" ? "dark" : "light" }] }); await new Promise((r) => setTimeout(r, 300)); }
if (cmd.startsWith("shot")) {
  const r = await send("Page.captureScreenshot", { format: "png" });
  writeFileSync(arg, Buffer.from(r.result.data, "base64"));
  console.log("saved", arg);
} else if (cmd === "eval") {
  const r = await send("Runtime.evaluate", { expression: arg, awaitPromise: true, returnByValue: true });
  if (r.result.exceptionDetails) console.log("EXCEPTION", JSON.stringify(r.result.exceptionDetails.exception?.description || r.result.exceptionDetails));
  else console.log(typeof r.result.result.value === "string" ? r.result.result.value : JSON.stringify(r.result.result.value));
}
ws.close();
