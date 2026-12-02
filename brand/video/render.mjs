// Renders video.html frame by frame in headless Edge and encodes it with the voiceover.
//   node render.mjs stills 1.5 6.8 14.3     -> stills/t-1.50.png ... (to check the look)
//   node render.mjs video                   -> out/rightclick-convert.mp4
import { spawn } from 'node:child_process';
import { mkdirSync, writeFileSync, existsSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';

const HERE = dirname(fileURLToPath(import.meta.url));
const ROOT = join(HERE, '..', '..');
const FFMPEG = join(ROOT, 'vendor', 'ffmpeg.exe');
const VOICE = join(HERE, '..', 'voice', 'v2-take2.mp3');
const EDGE = ['C:\\Program Files (x86)\\Microsoft\\Edge\\Application\\msedge.exe', 'C:\\Program Files\\Microsoft\\Edge\\Application\\msedge.exe'].find(existsSync);
const PORT = 9555, FPS = 30, W = 1920, H = 1080;
const [mode, ...args] = process.argv.slice(2);

const RUN = String(Date.now());
const profile = join(process.env.TEMP || HERE, 'rcc-video-edge-' + RUN);
const edge = spawn(EDGE, [
  '--headless=new', `--remote-debugging-port=${PORT}`, `--user-data-dir=${profile}`, '--hide-scrollbars', '--mute-audio',
  '--force-device-scale-factor=1', `--window-size=${W},${H}`, '--no-first-run', '--disable-extensions',
  '--autoplay-policy=no-user-gesture-required', '--disable-application-cache', '--disk-cache-size=1', pathToFileURL(join(HERE, 'video.html')).href + '?v=' + RUN,
], { stdio: 'ignore' });

async function page() {
  for (let i = 0; i < 100; i++) {
    try {
      const list = await (await fetch(`http://127.0.0.1:${PORT}/json`)).json();
      const p = list.find((t) => t.type === 'page' && t.url.includes('v=' + RUN));
      if (p) return p;
    } catch {}
    await new Promise((r) => setTimeout(r, 150));
  }
  throw new Error('Edge did not open the page');
}
const target = await page();
const ws = new WebSocket(target.webSocketDebuggerUrl);
await new Promise((res, rej) => { ws.onopen = res; ws.onerror = rej; });
let id = 0; const pending = new Map();
ws.onmessage = (m) => { const msg = JSON.parse(m.data); if (msg.id && pending.has(msg.id)) { pending.get(msg.id)(msg); pending.delete(msg.id); } };
const send = (method, params = {}) => new Promise((res) => { const i = ++id; pending.set(i, res); ws.send(JSON.stringify({ id: i, method, params })); });
const evaluate = async (expression) => {
  const r = await send('Runtime.evaluate', { expression, awaitPromise: true, returnByValue: true });
  if (r.result?.exceptionDetails) throw new Error(JSON.stringify(r.result.exceptionDetails.exception?.description || r.result.exceptionDetails));
  return r.result?.result?.value;
};

await send('Emulation.setDeviceMetricsOverride', { width: W, height: H, deviceScaleFactor: 1, mobile: false });
await evaluate('document.fonts.ready.then(() => new Promise((r) => setTimeout(r, 300)))');
const frameAt = async (t, format = 'jpeg') => {
  await evaluate(`render(${t}); new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)))`);
  const shot = await send('Page.captureScreenshot', format === 'png' ? { format: 'png' } : { format: 'jpeg', quality: 93 });
  return Buffer.from(shot.result.data, 'base64');
};

try {
  if (mode === 'stills') {
    const dir = join(HERE, 'stills'); mkdirSync(dir, { recursive: true });
    for (const a of args) {
      const t = Number(a);
      writeFileSync(join(dir, `t-${t.toFixed(2)}.png`), await frameAt(t, 'png'));
      console.log('still', t);
    }
  } else if (mode === 'video') {
    const duration = await evaluate('DURATION');
    const frames = Math.round(duration * FPS);
    const outDir = join(HERE, 'out'); mkdirSync(outDir, { recursive: true });
    const out = join(outDir, 'rightclick-convert.mp4');
    const ff = spawn(FFMPEG, [
      '-y', '-hide_banner', '-loglevel', 'error',
      '-f', 'image2pipe', '-framerate', String(FPS), '-c:v', 'mjpeg', '-i', '-',
      '-i', VOICE,
      '-filter_complex', '[1:a]adelay=0|0,loudnorm=I=-16:TP=-1.5:LRA=11,apad[a]',
      '-map', '0:v', '-map', '[a]', '-shortest',
      '-vf', 'scale=in_range=pc:out_range=tv:out_color_matrix=bt709,format=yuv420p', '-colorspace', 'bt709', '-color_primaries', 'bt709', '-color_trc', 'bt709', '-color_range', 'tv',
      '-c:v', 'libx264', '-preset', 'slow', '-crf', '20', '-pix_fmt', 'yuv420p', '-tune', 'animation',
      '-c:a', 'aac', '-b:a', '160k', '-ar', '48000', '-movflags', '+faststart', out,
    ], { stdio: ['pipe', 'inherit', 'inherit'] });
    const started = Date.now();
    for (let f = 0; f < frames; f++) {
      const buf = await frameAt(f / FPS);
      if (!ff.stdin.write(buf)) await new Promise((r) => ff.stdin.once('drain', r));
      if (f % 150 === 0) console.log(`frame ${f}/${frames}  ${((Date.now() - started) / 1000).toFixed(0)} s`);
    }
    ff.stdin.end();
    await new Promise((r) => ff.on('close', r));
    console.log('wrote', out);
  }
} finally {
  // Close the whole browser (the launcher process is not the browser itself).
  try { await Promise.race([send('Browser.close'), new Promise((r) => setTimeout(r, 2000))]); } catch {}
  ws.close();
  edge.kill();
}
