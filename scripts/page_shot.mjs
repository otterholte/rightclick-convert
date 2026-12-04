// Full-page screenshot of a URL in headless Edge, at a given width.
//   node scripts/page_shot.mjs <url> <width> <out.png> [mobile]
import { spawn } from 'node:child_process';
import { existsSync, writeFileSync, rmSync } from 'node:fs';
import { join } from 'node:path';

const [url, width, out, mobile] = process.argv.slice(2);
const EDGE = ['C:\\Program Files (x86)\\Microsoft\\Edge\\Application\\msedge.exe', 'C:\\Program Files\\Microsoft\\Edge\\Application\\msedge.exe'].find(existsSync);
const RUN = String(Date.now()), PORT = 9556;
const PROFILE = join(process.env.TEMP, 'rcc-shot-' + RUN);
const edge = spawn(EDGE, ['--headless=new', `--remote-debugging-port=${PORT}`, `--user-data-dir=${PROFILE}`, '--hide-scrollbars', '--mute-audio', '--no-first-run', `${url}${url.includes('?') ? '&' : '?'}shot=${RUN}`], { stdio: 'ignore' });
let target;
for (let i = 0; i < 100 && !target; i++) {
  try { target = (await (await fetch(`http://127.0.0.1:${PORT}/json`)).json()).find((t) => t.type === 'page' && t.url.includes(RUN)); } catch {}
  if (!target) await new Promise((r) => setTimeout(r, 150));
}
const ws = new WebSocket(target.webSocketDebuggerUrl);
await new Promise((r) => (ws.onopen = r));
let id = 0; const pending = new Map();
ws.onmessage = (m) => { const msg = JSON.parse(m.data); pending.get(msg.id)?.(msg); pending.delete(msg.id); };
const send = (method, params = {}) => new Promise((res) => { const i = ++id; pending.set(i, res); ws.send(JSON.stringify({ id: i, method, params })); });
const w = Number(width), isMobile = mobile === 'mobile';
await send('Emulation.setDeviceMetricsOverride', { width: w, height: isMobile ? 844 : 900, deviceScaleFactor: 1, mobile: isMobile });
if (isMobile) await send('Emulation.setUserAgentOverride', { userAgent: 'Mozilla/5.0 (iPhone; CPU iPhone OS 18_0 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.0 Mobile/15E148 Safari/604.1' });
await send('Page.reload');
await new Promise((r) => setTimeout(r, 2500));
const { result } = await send('Runtime.evaluate', { expression: 'JSON.stringify({h: document.documentElement.scrollHeight, over: document.documentElement.scrollWidth > innerWidth})', returnByValue: true });
const info = JSON.parse(result.result.value);
const shot = await send('Page.captureScreenshot', { format: 'png', captureBeyondViewport: true, clip: { x: 0, y: 0, width: w, height: info.h, scale: 1 } });
writeFileSync(out, Buffer.from(shot.result.data, 'base64'));
console.log(out, info);
try { await Promise.race([send('Browser.close'), new Promise((r) => setTimeout(r, 2000))]); } catch {}
ws.close(); edge.kill();
// Each run gets a fresh browser profile (hundreds of MB); delete it once Edge has let go.
for (let i = 0; i < 20; i++) { try { rmSync(PROFILE, { recursive: true, force: true }); break; } catch { await new Promise((r) => setTimeout(r, 300)); } }
process.exit(0);
