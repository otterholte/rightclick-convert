// The small card shown for right-click conversions.
const $ = (id) => document.getElementById(id);
const B = window.backend;
const CHECK = '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="3" stroke-linecap="round" stroke-linejoin="round"><path d="M5 12.5l4.5 4.5L19 7.5"/></svg>';
const BANG = '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="3" stroke-linecap="round"><path d="M12 6v8M12 18h.01"/></svg>';
const CIRC = 103.67;

let info = { verb: "convert", target: null, total: 0, names: [] };
let lastNote = "";          // what a tool said about the last picture
let downloading = null;     // the model download this job is waiting on
let hint = null;            // "This may take about 6 minutes", for a long job
let battery = false;        // a laptop on battery, during a job on the graphics card
const settled = new Set();
const fractions = new Map();
let finished = false;
let closeTimer = null;

function bytes(n) {
  if (n < 1024 * 1024) return Math.max(1, Math.round(n / 1024)) + " KB";
  if (n < 1024 * 1024 * 1024) return (n / 1048576).toFixed(n < 10485760 ? 1 : 0) + " MB";
  return (n / 1073741824).toFixed(2) + " GB";
}
const files = (n) => `${n} ${n === 1 ? "file" : "files"}`;

function runningText() {
  const n = info.total, one = n === 1;
  let title;
  if (info.verb === "tool") title = one ? info.doing : `${info.doing}: ${n} pictures`;
  else if (info.verb === "compress") title = one ? "Compressing" : `Compressing ${files(n)}`;
  else if (info.verb === "combine") title = `Combining ${files(n)}`;
  else title = one ? `Converting to ${info.target}` : `Converting ${files(n)} to ${info.target}`;
  $("title").textContent = title + "…";
  const sub = $("sub");
  $("plug").hidden = !battery;
  sub.classList.toggle("one", !hint);
  if (hint) sub.textContent = one ? `${info.names[0] || ""}. ${hint}.` : `${settled.size} of ${n} done. ${hint}.`;
  else sub.textContent = one ? info.names[0] || "" : `${settled.size} of ${n} done`;
}
function progress() {
  if (finished || downloading) return;
  let sum = settled.size;
  for (const [i, f] of fractions) if (!settled.has(i)) sum += f;
  const frac = info.total ? sum / info.total : 0;
  $("ring").classList.toggle("spin", frac <= 0.001);
  $("arc").style.strokeDashoffset = String(CIRC * (1 - Math.min(frac, 1)));
  runningText();
}
function finish(s) {
  if (finished) return;
  finished = true;
  $("plug").hidden = true;
  if (s.cancelled && !s.done && !s.failed) return B.quickClose();
  const ring = $("ring");
  ring.classList.remove("spin");
  const one = info.total === 1;
  let title, sub = "", ok = true;
  if (info.verb === "tool") {
    ok = !s.failed;
    if (s.failed) {
      title = one ? `Couldn't process ${info.names[0]}` : s.done ? `${s.done} done, ${s.failed} failed` : `${s.failed} pictures could not be processed`;
      sub = s.firstError || "";
    } else if (!s.done) {
      title = "Nothing to do";
      sub = lastNote || "These pictures did not need it.";
    } else {
      title = one ? info.finished : `${info.finished}: ${s.done} pictures`;
      sub = lastNote || (one ? "Saved next to the original." : "Saved next to the originals.");
      if (s.skipped) sub += ` · ${s.skipped} skipped`;
    }
  } else if (s.failed) {
    ok = false;
    title = one ? `Couldn't convert ${info.names[0]}` : s.done ? `${s.done} converted, ${s.failed} failed` : `${files(s.failed)} could not be converted`;
    sub = s.firstError || "";
    if (info.verb === "compress" && one) title = `Couldn't compress ${info.names[0]}`;
  } else if (!s.done) {
    title = "Nothing to do";
    sub = info.verb === "compress" ? (one ? "This file is already as small as it gets." : "These files are already as small as they get.") : one ? `It is already ${info.target || "in that format"}.` : `They are already ${info.target || "in that format"}.`;
  } else {
    if (info.verb === "compress") title = one ? "Compressed" : `${files(s.done)} compressed`;
    else if (info.verb === "combine") title = `${files(s.done)} combined into one`;
    else title = one ? `Converted to ${info.target}` : `${files(s.done)} converted to ${info.target}`;
    if (s.inBytes) {
      sub = `${bytes(s.inBytes)} → ${bytes(s.outBytes)}`;
      if (s.outBytes < s.inBytes * 0.97) sub += ` · ${Math.round(100 - (100 * s.outBytes) / s.inBytes)}% smaller`;
    }
    if (s.skipped) sub += `${sub ? " · " : ""}${s.skipped} skipped`;
  }
  $("mark").innerHTML = ok ? CHECK : BANG;
  ring.classList.add(ok ? "done" : "fail");
  $("title").textContent = title;
  $("title").title = title;
  $("sub").textContent = sub;
  $("sub").title = sub;
  $("sub").classList.toggle("one", ok);
  $("close").title = "Close";
  $("close").setAttribute("aria-label", "Close");
  const out = s.outputs && s.outputs[0];
  if (out) {
    $("act").hidden = false;
    $("act").onclick = () => { B.reveal(out); setTimeout(() => B.quickClose(), 150); };
  }
  if (ok) armClose(s.done ? 5000 : 4000);
}
function armClose(ms) {
  clearTimeout(closeTimer);
  closeTimer = setTimeout(() => {
    $("card").classList.remove("in");
    setTimeout(() => B.quickClose(), 200);
  }, ms);
}
function handle(e) {
  switch (e.type) {
    case "itemStart": if (!fractions.has(e.index)) fractions.set(e.index, 0); break;
    case "itemProgress": fractions.set(e.index, e.fraction); break;
    case "itemDone": if (e.note) lastNote = e.note; settled.add(e.index); break;
    case "itemFailed": settled.add(e.index); break;
    case "finished": return finish(e);
  }
  progress();
}

// A tool that needs its model first: say what and how big, and ask.
const mb = (n) => (n < 1048576 ? Math.max(1, Math.round(n / 1024)) + " KB" : n < 1073741824 ? (n / 1048576).toFixed(n < 10485760 ? 1 : 0) + " MB" : (n / 1073741824).toFixed(2) + " GB");
function download(d) {
  if (finished || !d) return;
  const ring = $("ring"), act = $("act");
  if (d.state === "ask") {
    downloading = d;
    ring.classList.remove("spin");
    $("arc").style.strokeDashoffset = String(CIRC);
    $("title").textContent = `One-time download: ${mb(d.total)}`;
    const names = d.models.map((m) => m.name).join(", ");
    $("sub").textContent = `${names}. Kept on this computer; your pictures are never uploaded.`;
    $("sub").title = $("sub").textContent;
    $("sub").classList.remove("one");
    act.hidden = false;
    act.textContent = "Download";
    act.onclick = () => { act.hidden = true; ring.classList.add("spin"); $("title").textContent = "Starting the download…"; B.quickDownload(true); };
  } else if (d.state === "progress") {
    downloading = d;
    act.hidden = true;
    const frac = d.total ? d.done / d.total : 0;
    ring.classList.toggle("spin", frac <= 0.001);
    $("arc").style.strokeDashoffset = String(CIRC * (1 - Math.min(frac, 1)));
    $("title").textContent = `Downloading… ${Math.round(frac * 100)}%`;
    $("sub").textContent = `${d.name} · ${mb(d.done)} of ${mb(d.total)}`;
    $("sub").classList.add("one");
  } else {
    downloading = null;
    act.hidden = true;
    act.textContent = "Show in folder";
    $("sub").classList.add("one");
    ring.classList.add("spin");
    progress();
  }
}
B.onQuickDownload?.(download);
B.onQuickHint?.((h) => { hint = h; if (!finished && !downloading) runningText(); });
B.onQuickPower?.((b) => { battery = b; if (!finished && !downloading) runningText(); });

$("close").onclick = () => B.quickClose();
$("card").addEventListener("mouseenter", () => clearTimeout(closeTimer));
$("card").addEventListener("mouseleave", () => { if (finished && $("ring").classList.contains("done")) armClose(2500); });
document.addEventListener("contextmenu", (e) => e.preventDefault());

(async function init() {
  const queued = [];
  let live = false;
  B.onQuickEvent((e) => (live ? handle(e) : queued.push(e)));
  const snap = await B.quickState();
  if (snap) {
    info = snap.info;
    hint = snap.hint || null;
    battery = !!snap.battery;
    runningText();
    download(snap.download);
    for (const e of snap.events) handle(e);
    if (snap.summary) finish(snap.summary);
  }
  live = true;
  queued.forEach(handle);
  if (window.__TAURI__) await window.__TAURI__.window.getCurrentWindow().show();
  requestAnimationFrame(() => $("card").classList.add("in"));
})();
