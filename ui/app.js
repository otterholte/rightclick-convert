const $ = (id) => document.getElementById(id);
const B = window.backend;

const KIND_ORDER = ["image", "video", "audio", "pdf", "document", "spreadsheet", "presentation"];
const KIND_NAMES = {
  image: ["image", "images"], video: ["video", "videos"], audio: ["audio file", "audio files"], pdf: ["PDF", "PDFs"],
  document: ["document", "documents"], spreadsheet: ["spreadsheet", "spreadsheets"], presentation: ["presentation", "presentations"],
};
const CANON = { jpeg: "jpg", jfif: "jpg", jpe: "jpg", tif: "tiff", heif: "heic", aif: "aiff", mpeg: "mpg", m4v: "mp4" };
const canon = (e) => CANON[e] || e;
const COMPRESS_HINTS = {
  off: "Best quality. Nothing is squeezed.",
  light: "A little smaller, with no visible change.",
  balanced: "Much smaller. Hard to tell apart.",
  max: "Smallest files. Some quality is lost.",
};
const SHRINKABLE = ["image", "video", "audio", "pdf"];
const canShrink = (f) => SHRINKABLE.includes(f.kind) && !["gif", "svg", "ico"].includes(f.ext);
const ICONS = {
  check: '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="3" stroke-linecap="round" stroke-linejoin="round"><path d="M5 12.5l4.5 4.5L19 7.5"/></svg>',
  warn: '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="3" stroke-linecap="round"><path d="M12 6v8M12 18h.01"/></svg>',
  x: '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.4" stroke-linecap="round"><path d="M6 6l12 12M18 6L6 18"/></svg>',
  folder: '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M3 7a2 2 0 0 1 2-2h4l2 2.5h8a2 2 0 0 1 2 2V17a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z"/></svg>',
};

const state = {
  catalog: {},
  files: [],
  targets: {},        // kind -> target id; "same" keeps the format, "merge" joins PDFs
  compress: "off",    // off | light | balanced | max | size
  sizeMb: 10,         // for "size": everything together must fit in this
  resize: 0,
  mergeImages: true,
  joinAudio: false,
  normalize: false,
  dest: null,
  gpu: true,
  mode: "convert",    // convert | tools (the image tools panel)
  phase: "idle",      // idle | running | done
  jobs: [],           // queue of {id, fileIds, paths, options}
  job: null,
  totals: null,
};
let nextId = 1;

// ------------------------------------------------------------------ helpers
function bytes(n) {
  if (!isFinite(n) || n <= 0) return "0 KB";
  if (n < 1024 * 1024) return Math.max(1, Math.round(n / 1024)) + " KB";
  if (n < 1024 * 1024 * 1024) return (n / 1048576).toFixed(n < 10485760 ? 1 : 0) + " MB";
  return (n / 1073741824).toFixed(2) + " GB";
}
function plural(kind, n) { return `${n} ${KIND_NAMES[kind][n === 1 ? 0 : 1]}`; }
function groups() {
  const g = {};
  for (const f of state.files) (g[f.kind] ||= []).push(f);
  return KIND_ORDER.filter((k) => g[k]).map((k) => ({ kind: k, files: g[k] }));
}
/** "12 seconds", "a minute", "3 minutes", "1.5 hours". */
function duration(s) {
  if (s < 55) return `${Math.max(5, Math.round(s / 5) * 5)} seconds`;
  if (s < 90) return "a minute";
  if (s < 3570) return `${Math.round(s / 60)} minutes`;
  const h = Math.round(s / 1800) / 2;
  return h === 1 ? "an hour" : `${h} hours`;
}

function el(tag, props = {}, ...kids) {
  const n = document.createElement(tag);
  for (const [k, v] of Object.entries(props)) {
    if (k === "class") n.className = v;
    else if (k === "html") n.innerHTML = v;
    else if (k.startsWith("on")) n.addEventListener(k.slice(2), v);
    else if (v !== false && v != null) n.setAttribute(k, v === true ? "" : v);
  }
  for (const kid of kids) if (kid != null) n.append(kid);
  return n;
}

/** Chips offered for one kind of file in the current selection. */
function chipsFor(group) {
  const exts = new Set(group.files.map((f) => canon(f.ext)));
  const chips = [];
  if (group.files.some((f) => f.compressTarget)) chips.push({ id: "same", label: "Keep format", hint: "Only compress or resize. The format stays as it is.", wide: true });
  for (const t of state.catalog[group.kind] || []) {
    if (exts.size === 1 && exts.has(t.id) && !group.files.some((f) => f.ext !== t.id)) continue;
    chips.push(t);
  }
  if (group.kind === "pdf" && group.files.length > 1) chips.push({ id: "merge", label: "Merge into one", hint: "Joins the PDFs in the order shown.", wide: true });
  return chips;
}
function targetOf(group) {
  const chips = chipsFor(group);
  let t = state.targets[group.kind];
  if (!chips.some((c) => c.id === t)) {
    const saved = localStorage.getItem("rcc.target." + group.kind);
    t = chips.some((c) => c.id === saved) ? saved : (chips.find((c) => c.id !== "same" && c.id !== "merge") || chips[0])?.id;
    state.targets[group.kind] = t;
  }
  return t;
}
function maxDimFor(kind) {
  if (!state.resize) return null;
  if (kind === "video") return { 3840: 2160, 1920: 1080, 1280: 720 }[state.resize] || null;
  return state.resize;
}
/** What will happen to one file with the current choices. */
function planFor(f, target) {
  if (state.compress === "size") return canShrink(f) ? { label: "Compress", active: true } : { label: "Stays as it is", active: false };
  const resize = !!state.resize && (f.kind === "image" || f.kind === "video");
  if (target === "merge") return { label: "Merge", active: true };
  if (target === "same") {
    if (!f.compressTarget) return { label: "No change", active: false };
    if (state.compress === "off" && !resize) return { label: "No change", active: false };
    return { label: state.compress === "off" ? "Resize" : "Compress", active: true };
  }
  if (canon(f.ext) === target && f.ext === target && state.compress === "off" && !resize) return { label: "Already " + target.toUpperCase(), active: false };
  const name = (state.catalog[f.kind] || []).find((t) => t.id === target)?.label || target.toUpperCase();
  return { label: "→ " + name, active: true };
}

// ------------------------------------------------------------------- files
async function addPaths(paths) {
  if (!paths || !paths.length || state.phase === "running") return;
  const found = await B.inspect(paths);
  if (state.phase === "done") { state.files = []; state.phase = "idle"; state.totals = null; }
  const have = new Set(state.files.map((f) => f.path.toLowerCase()));
  for (const f of found) {
    if (!f.kind || have.has(f.path.toLowerCase())) continue;
    have.add(f.path.toLowerCase());
    state.files.push({ ...f, id: nextId++, status: "idle", progress: 0 });
  }
  render();
  if (!found.length) flashTip("RightClick Convert can't convert those files.");
}
function resetResults() {
  if (state.phase !== "done") return;
  state.phase = "idle";
  state.totals = null;
  for (const f of state.files) Object.assign(f, { status: "idle", progress: 0, output: null, error: null, note: null, outBytes: 0 });
}
function flashTip(text) {
  const t = $("tip-text");
  const old = t.innerHTML;
  t.textContent = text;
  setTimeout(() => (t.innerHTML = old), 3500);
}

// ------------------------------------------------------------------ render
function render() {
  const has = state.files.length > 0;
  $("view-empty").hidden = has;
  $("view-work").hidden = !has;
  if (!has) return;
  const gs = groups();
  const total = state.files.reduce((a, f) => a + f.size, 0);
  $("count").textContent = `${state.files.length} ${state.files.length === 1 ? "file" : "files"}`;
  $("total").textContent = bytes(total);
  $("btn-add").hidden = $("btn-clear").hidden = state.phase === "running";

  // Image tools are offered as soon as there is a picture to use them on.
  const canTool = Tools.pictures().length > 0;
  if (!canTool && state.phase !== "running") state.mode = "convert";
  const tools = state.mode === "tools";
  $("mode").hidden = !canTool;
  for (const b of $("mode").children) b.setAttribute("aria-pressed", String(b.dataset.v === state.mode));
  $("pane-convert").hidden = tools;
  $("pane-tools").hidden = !tools;
  $("btn-preview").hidden = true;
  if (tools) Tools.renderPanel();
  else {
    renderTargets(gs);
    renderOptions(gs);
  }
  document.querySelector(".panel-scroll").inert = state.phase === "running";
  renderList(gs);
  renderFoot(gs);
  renderSummary();
}

function renderTargets(gs) {
  const box = $("targets");
  box.replaceChildren();
  for (const g of gs) {
    const current = targetOf(g);
    const chips = chipsFor(g);
    const title = gs.length > 1 ? `Convert ${plural(g.kind, g.files.length)} to` : "Convert to";
    const grid = el("div", { class: "chips", role: "group", "aria-label": title });
    for (const c of chips) {
      grid.append(el("button", {
        class: "chip" + (c.wide ? " wide" : ""), type: "button", "aria-pressed": String(c.id === current),
        onclick: () => {
          resetResults();
          state.targets[g.kind] = c.id;
          if (c.id !== "same" && c.id !== "merge") localStorage.setItem("rcc.target." + g.kind, c.id);
          render();
        },
      }, c.label));
    }
    const hint = chips.find((c) => c.id === current)?.hint || "";
    box.append(el("div", { class: "group" }, el("h3", {}, title), grid, el("p", { class: "hint" }, hint)));
  }
}

function sizeBytes() { return Math.max(0.05, Number(state.sizeMb) || 0) * 1048576; }
function renderOptions(gs) {
  for (const b of $("compress").children) b.setAttribute("aria-pressed", String(b.dataset.v === state.compress));
  const onlyOffice = gs.every((g) => ["document", "spreadsheet", "presentation"].includes(g.kind));
  const sizing = state.compress === "size";
  $("size-row").hidden = !sizing;
  $("targets").hidden = sizing;
  $("targets").inert = sizing;
  if (sizing) {
    if (document.activeElement !== $("size-mb")) $("size-mb").value = String(state.sizeMb);
    const n = state.files.length, total = state.files.reduce((a, f) => a + f.size, 0);
    $("compress-hint").textContent = total <= sizeBytes()
      ? `${n === 1 ? "This file is" : "These files are"} already under ${state.sizeMb} MB.`
      : `RightClick Convert picks the best quality that fits ${n === 1 ? "this file" : `all ${n} files`} in ${state.sizeMb} MB. Formats stay the same.`;
  } else
  $("compress-hint").textContent = onlyOffice && state.compress !== "off" && state.compress !== "light"
    ? "PDFs made from these are saved in a smaller, screen-quality form."
    : COMPRESS_HINTS[state.compress];

  const by = Object.fromEntries(gs.map((g) => [g.kind, g]));
  const tgt = (k) => (by[k] ? targetOf(by[k]) : null);
  $("opt-resize").hidden = sizing || !(by.image || by.video);
  $("resize").value = String(state.resize);
  $("opt-merge").hidden = sizing || !(by.image && by.image.files.length > 1 && tgt("image") === "pdf");
  $("merge").checked = state.mergeImages;
  $("opt-join").hidden = sizing || !(by.audio && by.audio.files.length > 1);
  $("join").checked = state.joinAudio;
  const audioOut = by.audio || (by.video && ["mp3", "m4a", "wav"].includes(tgt("video")));
  $("opt-normalize").hidden = sizing || !audioOut;
  $("normalize").checked = state.normalize;
  $("dest-label").textContent = state.dest || "Next to the originals";
  $("dest-label").title = state.dest || "";
  $("btn-dest").textContent = state.dest ? "Reset" : "Change";
  document.querySelector(".panel-scroll").inert = state.phase === "running";
}

const rows = new Map();
function renderList(gs) {
  const list = $("list");
  const order = gs.flatMap((g) => g.files);
  const keep = new Set(order.map((f) => f.id));
  for (const [id, row] of rows) if (!keep.has(id)) { row.remove(); rows.delete(id); }
  const targetByKind = Object.fromEntries(gs.map((g) => [g.kind, targetOf(g)]));
  order.forEach((f, i) => {
    let row = rows.get(f.id);
    if (!row) {
      row = buildRow(f);
      rows.set(f.id, row);
    }
    if (list.children[i] !== row) list.insertBefore(row, list.children[i] || null);
    updateRow(f, row, targetByKind[f.kind]);
  });
}
function buildRow(f) {
  const thumb = el("div", { class: "thumb " + f.kind }, f.ext.toUpperCase().slice(0, 4));
  if (f.kind === "image") queueThumb(f, thumb);
  const row = el("li", { class: "file" },
    thumb,
    el("div", { class: "info" }, el("div", { class: "name", title: f.path }, f.name), el("div", { class: "meta" })),
    el("div", { class: "state" }),
    el("button", { class: "icon-btn remove", type: "button", "aria-label": "Remove " + f.name, title: "Remove", html: ICONS.x,
      onclick: () => { state.files = state.files.filter((x) => x.id !== f.id); resetResults(); render(); } }),
  );
  return row;
}
function updateRow(f, row, target) {
  const meta = row.querySelector(".meta");
  const st = row.querySelector(".state");
  const base = `${f.ext.toUpperCase()} · ${bytes(f.size)}`;
  meta.className = "meta";
  row.querySelector(".remove").hidden = state.phase === "running";
  let key, build;
  if (f.status === "done" && f.note) {
    // What a tool did or could not do ("Applied noise removal, 2 faces").
    meta.textContent = f.note; meta.title = f.note;
  }
  if (f.status === "failed") {
    meta.textContent = f.error; meta.className = "meta err"; meta.title = f.error;
    key = "failed"; build = () => [el("span", { class: "pill bad" }, "Failed")];
  } else if (f.status === "running") {
    meta.textContent = base;
    const pct = Math.round((f.progress || 0) * 100);
    key = "running";
    build = () => [el("span", { class: "pct" }), el("div", { class: "bar" }, el("i"))];
    queueMicrotask(() => {
      const bar = st.querySelector(".bar"); if (!bar) return;
      bar.classList.toggle("busy", !f.progress);
      bar.firstChild.style.width = f.progress ? pct + "%" : "";
      st.querySelector(".pct").textContent = f.progress ? pct + "%" : "";
    });
  } else if (f.status === "queued") {
    meta.textContent = base; key = "queued"; build = () => [el("span", { class: "pill" }, "Waiting")];
  } else if (f.status === "done") {
    if (!f.note) meta.textContent = base;
    const saved = f.outBytes && f.outBytes < f.size ? ` · −${Math.round(100 - (100 * f.outBytes) / f.size)}%` : "";
    const text = f.merged ? "Added" : f.outBytes ? bytes(f.outBytes) + saved : "Done";
    key = "done:" + text;
    build = () => [
      el("span", { class: "pill good" }, "✓ " + text),
      el("button", { class: "icon-btn", type: "button", title: "Show in folder", "aria-label": "Show " + f.name + " in folder", html: ICONS.folder, onclick: () => B.reveal(f.output) }),
    ];
  } else if (f.status === "skipped") {
    meta.textContent = base; key = "skipped:" + f.note; build = () => [el("span", { class: "pill" }, f.note || "Skipped")];
  } else {
    meta.textContent = base;
    const plan = state.mode === "tools" ? Tools.planFor(f) : planFor(f, target);
    key = "idle:" + plan.label + plan.active;
    build = () => [el("span", { class: "pill" + (plan.active ? " accent" : "") }, plan.label)];
  }
  if (st.dataset.key !== key) { st.dataset.key = key; st.replaceChildren(...build()); }
}

function activeCount(gs) {
  let n = 0;
  for (const g of gs) { const t = targetOf(g); for (const f of g.files) if (planFor(f, t).active) n++; }
  return n;
}
function renderFoot(gs) {
  const go = $("btn-go"), why = $("why"), again = $("btn-again");
  again.hidden = state.phase !== "done";
  why.hidden = true;
  if (state.phase === "running") {
    const done = state.files.filter((f) => ["done", "skipped", "failed"].includes(f.status)).length;
    go.className = "btn big";
    go.textContent = "Cancel";
    go.disabled = false;
    why.hidden = false;
    $("overall").hidden = false;
    const frac = state.files.reduce((a, f) => a + (["done", "skipped", "failed"].includes(f.status) ? 1 : f.progress || 0), 0) / state.files.length;
    // Time left, once there is enough to go on and only for a long job.
    const took = (Date.now() - state.startedAt) / 1000, rest = frac > 0.02 ? took * (1 - frac) / frac : 0;
    const left = took > 8 && rest > 20 ? ` · about ${duration(rest)} left` : "";
    why.textContent = `${state.mode === "tools" ? "Working" : "Converting"}… ${done} of ${state.files.length} done${left}`;
    $("overall").firstElementChild.style.width = Math.round(frac * 100) + "%";
    return;
  }
  $("overall").hidden = true;
  go.className = "btn primary big";
  if (state.phase === "done") {
    const out = state.totals?.outputs?.[0];
    go.textContent = out ? "Show in folder" : "Try again";
    go.disabled = false;
    return;
  }
  if (state.mode === "tools") return Tools.refreshFoot();
  const n = activeCount(gs);
  const squeezeOnly = state.compress === "size" || gs.every((g) => targetOf(g) === "same");
  const verb = squeezeOnly ? "Compress" : "Convert";
  const fits = state.compress === "size" && state.files.reduce((a, f) => a + f.size, 0) <= sizeBytes();
  go.disabled = n === 0 || fits;
  go.textContent = n === 0 ? verb : `${verb} ${n} ${n === 1 ? "file" : "files"}`;
  if (fits) { why.hidden = false; why.textContent = `Already under ${state.sizeMb} MB. Nothing to do.`; }
  else if (n === 0) { why.hidden = false; why.textContent = state.compress === "size" ? "None of these files can be made smaller." : "Pick a format, or turn on compression."; }
}
function renderSummary() {
  const s = $("summary"), t = state.totals;
  s.hidden = state.phase !== "done" || !t;
  if (s.hidden) return;
  const ok = t.failed === 0 && !t.cancelled;
  const nothing = ok && !t.done;
  s.classList.toggle("partial", t.failed > 0);
  s.classList.toggle("neutral", t.failed === 0 && (t.cancelled || nothing));
  $("summary-mark").innerHTML = ok && !nothing ? ICONS.check : ICONS.warn;
  const files = (n) => `${n} ${n === 1 ? "file" : "files"}`;
  let title;
  if (t.cancelled) title = t.done ? `Cancelled after ${files(t.done)}` : "Cancelled";
  else if (t.failed && t.done) title = `${files(t.done)} ${t.tool ? "done" : "converted"}, ${t.failed} failed`;
  else if (t.failed) title = t.tool ? (t.failed === 1 ? "That picture could not be processed" : `${t.failed} pictures could not be processed`) : t.failed === 1 ? "That file could not be converted" : `${t.failed} files could not be converted`;
  else if (t.done) title = t.tool ? `${t.done} ${t.done === 1 ? "picture" : "pictures"} done` : `${files(t.done)} ${t.squeezed ? "compressed" : "converted"}`;
  else title = t.tool ? "Nothing needed doing" : "Nothing needed converting";
  // "Fit in N MB" has one question that matters: did it fit?
  if (t.target && !t.cancelled) {
    const fit = t.final <= t.target;
    s.classList.toggle("partial", !fit);
    s.classList.toggle("neutral", false);
    $("summary-mark").innerHTML = fit ? ICONS.check : ICONS.warn;
    title = fit ? `Fits: ${bytes(t.final)} in total, under ${bytes(t.target)}` : `Could not get under ${bytes(t.target)}`;
    $("summary-title").textContent = title;
    $("summary-sub").textContent = fit
      ? `${bytes(t.before)} → ${bytes(t.final)} · ${t.ms < 60000 ? (t.ms / 1000).toFixed(1) + " s" : Math.round(t.ms / 60000) + " min"}`
      : `The smallest RightClick Convert could make them is ${bytes(t.final)}.`;
    return;
  }
  $("summary-title").textContent = title;
  let sub = "";
  if (t.done && t.inBytes && !t.tool) {
    sub = `${bytes(t.inBytes)} → ${bytes(t.outBytes)}`;
    if (t.outBytes < t.inBytes * 0.97) sub += `, ${Math.round(100 - (100 * t.outBytes) / t.inBytes)}% smaller`;
  }
  if (t.ms) sub += (sub ? " · " : "") + (t.ms < 950 ? "under a second" : t.ms < 60000 ? (t.ms / 1000).toFixed(1) + " s" : Math.round(t.ms / 60000) + " min");
  $("summary-sub").textContent = sub;
}

// ------------------------------------------------------------------ thumbs
const thumbQueue = [];
let thumbsRunning = 0;
function queueThumb(f, node) { thumbQueue.push([f, node]); pumpThumbs(); }
async function pumpThumbs() {
  while (thumbsRunning < 3 && thumbQueue.length) {
    const [f, node] = thumbQueue.shift();
    if (!node.isConnected && !state.files.includes(f)) continue;
    thumbsRunning++;
    B.thumb(f.path).then((url) => {
      if (url) node.replaceChildren(el("img", { src: url, alt: "" }));
    }).catch(() => {}).finally(() => { thumbsRunning--; pumpThumbs(); });
  }
}

// ----------------------------------------------------------------- running
function buildJobs() {
  if (state.mode === "tools") return Tools.jobs();
  const jobs = [];
  if (state.compress === "size") {
    // One job for everything: the size limit is shared across all the files.
    const files = groups().flatMap((g) => g.files);
    return [{
      id: "job" + Date.now() + "size",
      merge: false,
      fileIds: files.map((f) => f.id),
      paths: files.map((f) => f.path),
      options: { to: "", compress: "off", outDir: state.dest, gpu: state.gpu, targetBytes: Math.round(sizeBytes()) },
    }];
  }
  for (const g of groups()) {
    const t = targetOf(g);
    const files = g.files.filter((f) => planFor(f, t).active);
    for (const f of g.files) if (!files.includes(f)) { f.status = "skipped"; f.note = planFor(f, t).label; }
    if (!files.length) continue;
    const merge = (g.kind === "pdf" && t === "merge") || (g.kind === "image" && t === "pdf" && state.mergeImages && files.length > 1) || (g.kind === "audio" && state.joinAudio && files.length > 1);
    jobs.push({
      id: "job" + Date.now() + g.kind,
      merge,
      fileIds: files.map((f) => f.id),
      paths: files.map((f) => f.path),
      options: {
        to: t === "merge" ? "pdf" : t === "same" ? "" : t,
        compress: state.compress,
        maxDim: maxDimFor(g.kind),
        outDir: state.dest,
        merge,
        normalize: state.normalize,
        gpu: state.gpu,
      },
    });
  }
  return jobs;
}
function start() {
  state.jobs = buildJobs();
  if (!state.jobs.length) return;
  state.phase = "running";
  state.startedAt = Date.now();
  state.totals = { done: 0, skipped: 0, failed: 0, cancelled: false, inBytes: 0, outBytes: 0, ms: 0, outputs: [], target: 0, final: 0,
    before: state.files.reduce((a, f) => a + f.size, 0), squeezed: state.jobs.every((j) => !j.options.to && !j.merge), tool: state.jobs.some((j) => j.tool) };
  state.began = performance.now();
  for (const j of state.jobs) for (const id of j.fileIds) { const f = state.files.find((x) => x.id === id); f.status = "queued"; f.progress = 0; }
  render();
  nextJob();
}
function nextJob() {
  state.job = state.jobs.shift() || null;
  if (!state.job) {
    state.phase = "done";
    state.totals.ms = Math.round(performance.now() - state.began);
    // Cancelled before anything was made: simply go back to where you were.
    if (state.totals.cancelled && !state.totals.done) resetResults();
    render();
    return;
  }
  B.convert(state.job.id, state.job.paths, state.job.options).catch((e) => {
    for (const id of state.job.fileIds) { const f = state.files.find((x) => x.id === id); if (f && f.status !== "done") { f.status = "failed"; f.error = String(e); } }
    state.totals.failed += state.job.fileIds.length;
    nextJob();
  });
}
let renderQueued = false;
function renderSoon() {
  if (renderQueued) return;
  renderQueued = true;
  requestAnimationFrame(() => { renderQueued = false; render(); });
}
B.onJobEvent(({ job, event: e }) => {
  const j = state.job;
  if (!j || j.id !== job) return;
  const f = e.index != null ? state.files.find((x) => x.id === j.fileIds[e.index]) : null;
  switch (e.type) {
    case "itemStart": if (f) f.status = "running"; break;
    case "itemProgress": if (f) { f.status = "running"; f.progress = e.fraction; } break;
    case "itemDone":
      if (!f) break;
      if (e.output) { f.status = "done"; f.output = e.output; f.outBytes = j.merge ? 0 : e.outBytes; f.merged = j.merge; f.note = j.tool ? e.note : null; }
      else { f.status = "skipped"; f.note = e.note || "Skipped"; }
      break;
    case "itemFailed": if (f) { f.status = e.error === "Cancelled" ? "skipped" : "failed"; f.error = e.error; f.note = "Cancelled"; } break;
    case "finished": {
      const t = state.totals;
      t.done += e.done; t.skipped += e.skipped; t.failed += e.failed; t.cancelled ||= e.cancelled;
      t.inBytes += e.inBytes; t.outBytes += e.outBytes; t.outputs.push(...e.outputs);
      if (e.targetBytes) { t.target = e.targetBytes; t.final = e.finalBytes; }
      if (e.cancelled) {
        for (const q of state.jobs) for (const id of q.fileIds) { const x = state.files.find((y) => y.id === id); if (x) { x.status = "skipped"; x.note = "Cancelled"; } }
        state.jobs = [];
      }
      nextJob();
      return;
    }
  }
  renderSoon();
});

// ------------------------------------------------------------------ wiring
async function go() {
  resetResults();
  if (state.mode === "tools") {
    // An AI tool may first need its model: ask, download, then start.
    const pics = Tools.pictures();
    $("btn-go").disabled = true;
    const ready = await Tools.ensure(pics.map((f) => f.path), Tools.options());
    $("btn-go").disabled = false;
    if (!ready) return;
  }
  start();
}
$("btn-go").onclick = () => {
  if (state.phase === "running") { B.cancel(); $("btn-go").disabled = true; $("btn-go").textContent = "Stopping…"; }
  else if (state.phase === "done" && state.totals.outputs[0]) B.reveal(state.totals.outputs[0]);
  else go();
};
$("mode").onclick = (e) => { const v = e.target.dataset?.v; if (v && state.phase !== "running") { resetResults(); state.mode = v; localStorage.setItem("rcc.mode", v); render(); } };
$("btn-again").onclick = () => { state.files = []; state.phase = "idle"; state.totals = null; render(); };
$("btn-choose").onclick = $("btn-add").onclick = async () => addPaths(await B.pickFiles());
$("btn-choose-folder").onclick = async () => { const d = await B.pickFolder("Choose a folder to convert"); if (d) addPaths([d]); };
$("btn-clear").onclick = () => { state.files = []; state.phase = "idle"; state.totals = null; render(); };
$("compress").onclick = (e) => { const v = e.target.dataset?.v; if (v) { resetResults(); state.compress = v; if (v !== "size") localStorage.setItem("rcc.compress", v); render(); } };
$("resize").onchange = (e) => { resetResults(); state.resize = Number(e.target.value); render(); };
function setSize(mb) {
  if (!(mb > 0)) return;
  resetResults(); state.sizeMb = mb; localStorage.setItem("rcc.sizeMb", String(mb)); render();
}
$("size-mb").oninput = (e) => setSize(Number(e.target.value));
$("size-chips").onclick = (e) => { const mb = Number(e.target.dataset?.mb); if (mb) { $("size-mb").value = String(mb); setSize(mb); } };
$("merge").onchange = (e) => { resetResults(); state.mergeImages = e.target.checked; render(); };
$("join").onchange = (e) => { resetResults(); state.joinAudio = e.target.checked; render(); };
$("normalize").onchange = (e) => { resetResults(); state.normalize = e.target.checked; render(); };
$("btn-dest").onclick = async () => {
  if (state.dest) state.dest = null;
  else state.dest = await B.pickFolder("Choose where to save converted files");
  resetResults(); render();
};
$("win-min").onclick = () => B.win.minimize();
$("win-max").onclick = () => B.win.toggleMaximize();
$("win-close").onclick = () => B.win.close();

// Settings
let settings = {};
async function loadSettings() {
  settings = await B.settings();
  state.gpu = settings.gpu;
  $("set-menu").checked = settings.menu;
  $("set-quick").value = settings.quickCompress;
  $("set-gpu").checked = settings.gpu && settings.gpuAvailable;
  $("set-gpu").disabled = !settings.gpuAvailable;
  $("set-gpu-sub").textContent = settings.gpuAvailable ? "Much faster video conversion." : "No supported graphics card was found.";
  $("about").textContent = "RightClick Convert " + (settings.version || "");
  $("set-naming").value = settings.naming || "paren";
  $("set-desktop").checked = !!settings.desktopShortcut;
  $("set-ai-backend").value = settings.aiBackend || "auto";
  $("set-ai-memory").value = String(settings.aiMemoryMb || 0);
  $("set-ask-download").checked = settings.askDownload !== false;
  $("tip-action").hidden = settings.menu;
  const fm = MAC ? "Finder" : "File Explorer";
  // The Microsoft Store copy: Windows adds the menu itself, as one "RightClick Convert" entry.
  if (settings.store) {
    document.documentElement.classList.add("store");
    $("w-intro").textContent = "One quick choice. You can change it any time in Settings.";
    $("tip-text").innerHTML = `<b>Faster:</b> right-click files in ${fm} and choose <b>RightClick Convert</b>.`;
    return;
  }
  if (!settings.menu) $("tip-text").innerHTML = `<b>Faster:</b> add <b>RightClick Convert</b> to the right-click menu in ${fm}.`;
  else $("tip-text").innerHTML = `<b>Faster:</b> right-click files in ${fm} and choose <b>Convert</b>, <b>Compress</b> or <b>Image Tools</b>.`;
}
$("btn-settings").onclick = () => { $("settings").showModal(); Tools.renderModels(); };
$("set-ai-backend").onchange = (e) => { settings.aiBackend = e.target.value; B.setSettings({ aiBackend: e.target.value }); };
$("set-ai-memory").onchange = (e) => { settings.aiMemoryMb = Number(e.target.value) || null; B.setSettings({ aiMemoryMb: Number(e.target.value) || null }); };
$("set-ask-download").onchange = (e) => { settings.askDownload = e.target.checked; B.setSettings({ askDownload: e.target.checked }); };
$("models-import").onclick = async () => {
  const folder = await B.pickFolder("Choose the folder with the model files");
  if (!folder) return;
  const r = await B.importModels(folder);
  $("models-used").textContent = r.error || (r.added.length ? `Added ${r.added.length}` : "No model files were found there");
  setTimeout(() => Tools.renderModels(), r.error || !r.added.length ? 3500 : 0);
};
$("settings-close").onclick = () => $("settings").close();
$("settings").addEventListener("click", (e) => { if (e.target === $("settings")) $("settings").close(); });
$("set-menu").onchange = async (e) => { e.target.checked = await B.setMenu(e.target.checked); loadSettings(); };
$("tip-action").onclick = async () => { await B.setMenu(true); loadSettings(); };
$("set-quick").onchange = (e) => B.setSettings({ quickCompress: e.target.value });
$("set-gpu").onchange = (e) => { state.gpu = e.target.checked; B.setSettings({ gpu: e.target.checked }); };
$("set-naming").onchange = (e) => B.setSettings({ naming: e.target.value });
$("set-desktop").onchange = async (e) => { e.target.checked = await B.setDesktopShortcut(e.target.checked); };

// Welcome screen, shown once
// `ai`: downloaded as "…with AI tools", so that switch starts on.
function showWelcome(ai) {
  const w = $("welcome");
  let naming = "paren";
  const box = $("w-ai-box"), sw = $("w-ai");
  sw.checked = !!ai;
  box.classList.toggle("on", sw.checked);
  sw.onchange = () => box.classList.toggle("on", sw.checked);
  B.addonStatus().then((a) => {
    if (a.on && !a.missingBytes) return;
    const gb = a.missingBytes / 1073741824;
    $("w-ai-size").textContent = `Upscale, Remove Background and Colorize. A one-time download of about ${gb >= 1 ? gb.toFixed(1) + " GB" : Math.max(1, Math.round(gb * 1024)) + " MB"}. Convert and Compress work without them.`;
    box.hidden = false;
  }).catch(() => {});
  $("w-naming").onclick = (e) => {
    const b = e.target.closest(".choice"); if (!b) return;
    naming = b.dataset.n;
    for (const c of $("w-naming").children) c.setAttribute("aria-checked", String(c === b));
  };
  w.addEventListener("cancel", (e) => e.preventDefault());
  $("w-go").onclick = async () => {
    $("w-go").disabled = true; $("w-go").textContent = "Setting up…";
    try { await B.finishOnboarding({ menu: $("w-menu").checked, desktop: $("w-desktop").checked, naming }); } catch {}
    w.close();
    loadSettings();
    // Straight on to the AI tools window: where to keep them, then download.
    if (sw.checked && !box.hidden) {
      state.mode = "tools";
      render();
      Tools.openAddon();
    }
  };
  w.showModal();
}

B.onDrag((type, paths) => {
  if (type === "enter") document.body.classList.add("dragging");
  else document.body.classList.remove("dragging");
  if (type === "drop") addPaths(paths);
});
function receive(payload) {
  const paths = Array.isArray(payload) ? payload : payload?.paths || [];
  if (payload?.targetSize && state.phase !== "running") {
    resetResults();
    state.compress = "size";
    setTimeout(() => { $("size-mb").focus(); $("size-mb").select(); }, 150);
  }
  if (payload?.tool && state.phase !== "running") { resetResults(); Tools.open(payload.tool); }
  return addPaths(paths).then(render);
}
B.onFiles(receive);
document.addEventListener("keydown", (e) => {
  if (e.key === "Enter" && state.phase === "idle" && state.files.length && !$("btn-go").disabled && !document.querySelector("dialog[open]") && e.target.tagName !== "BUTTON" && e.target.tagName !== "SELECT") go();
});
document.addEventListener("contextmenu", (e) => e.preventDefault());

// On a Mac: the system's own window buttons, Mac wording, no Windows-only settings.
const MAC = /Mac/.test(navigator.platform || navigator.userAgent);
if (MAC) {
  document.documentElement.classList.add("mac");
  for (const el of document.querySelectorAll("[data-mac]")) el.innerHTML = el.dataset.mac;
  $("tip-text").innerHTML = "<b>Faster:</b> right-click files in Finder and choose <b>Convert</b>, <b>Compress</b> or <b>Image Tools</b>.";
}

(async function init() {
  state.compress = localStorage.getItem("rcc.compress") || "off";
  // "To size" is a one-off choice, not a habit to restore.
  if (state.compress === "size") state.compress = "off";
  state.sizeMb = Number(localStorage.getItem("rcc.sizeMb")) || 10;
  state.catalog = await B.catalog();
  state.mode = localStorage.getItem("rcc.mode") === "tools" ? "tools" : "convert";
  await Tools.init();
  render();
  B.win.show();
  const first = await B.initialFiles();
  await loadSettings();
  // Installed from "…with AI tools": the welcome screen asks, with the AI
  // switch already on, instead of jumping straight to the download.
  const withAi = !settings.onboarded && first?.tool === "ai-tools";
  if (withAi) first.tool = null;
  receive(first);
  if (!settings.onboarded) showWelcome(withAi);
})();
