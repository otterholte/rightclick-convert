// Image tools in the main window: resize, AI upscale, background removal,
// photo restoration and metadata removal. Loaded before app.js, which calls
// into `Tools`; everything here that needs app.js looks it up when called.
const Tools = (() => {
  const PLUG = '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M9 3v5M15 3v5M6 8h12v4a6 6 0 0 1-12 0zM12 18v3"/></svg>';
  const KINDS = [
    { id: "resize", label: "Resize", hint: "Change the size. No AI, instant." },
    { id: "upscale", label: "AI Upscale", hint: "Enlarge with added detail, for small or soft pictures." },
    { id: "background", label: "Remove Background", hint: "Cuts out the subject. Saves a transparent PNG." },
    { id: "restore", label: "Restore Photo", hint: "Repairs old, noisy or damaged photos." },
    { id: "metadata", label: "Remove Metadata", hint: "Takes out location, camera details and dates. No quality loss." },
  ];
  const UPSCALE_MODELS = [
    { id: "quality", label: "Best", hint: "The most natural detail and texture (SeedVR2, on the graphics card). Large pictures can take several minutes." },
    { id: "fast", label: "Quick", hint: "Faster and smoother, with less added detail." },
    { id: "artwork", label: "Artwork", hint: "For drawings, anime and digital art." },
    { id: "lanczos", label: "No AI", hint: "Plain smooth enlargement. Instant, adds no detail." },
  ];
  const RESTORE = [
    { id: "restore", label: "Automatic", hint: "Looks at each photo and applies only what it needs." },
    { id: "denoise", label: "Remove Noise", hint: "Cleans up grain and speckle. Large photos take minutes without a graphics card." },
    { id: "scratches", label: "Repair Scratches", hint: "Fills scratches, dust and tears on old prints." },
    { id: "colorize", label: "Colorize Black & White", hint: "Adds natural colour to black-and-white photos." },
  ];
  const s = {
    kind: "upscale",
    resizeMode: "percent", percent: 50, width: 1920, height: 1920,
    upModel: "quality", upSize: "4", upW: "", upH: "",
    bg: "transparent", bgColour: "#ffffff", small: false,
    restore: "denoise", strength: "standard",
    format: "",
    exts: new Set(["jpg", "jpeg", "jfif", "png", "webp", "heic", "heif", "avif", "bmp", "tif", "tiff", "gif"]),
    available: new Set(["restore", "faces", "denoise", "scratches", "colorize"]),
  };
  // The AI add-on: Upscale, Remove Background and Restore Photo are only
  // there once the user has added them (one download, to a folder they pick).
  let addon = { on: true };
  const AI_KINDS = new Set(["upscale", "background", "restore"]);
  const needsAddon = () => !addon.on && AI_KINDS.has(s.kind) && !(s.kind === "upscale" && s.upModel === "lanczos");
  const usable = (f) => f.kind === "image" && s.exts.has(f.ext);
  const pictures = () => state.files.filter(usable);
  const num = (v) => { const n = Math.round(Number(v)); return n > 0 ? n : null; };

  /** The engine's options for the current choices. */
  function options() {
    const t = { format: s.format || null };
    if (s.kind === "resize") {
      t.tool = "resize";
      if (s.resizeMode === "percent") t.percent = Math.max(1, Number(s.percent) || 50);
      else { t.width = num(s.width); t.height = num(s.height); }
    } else if (s.kind === "upscale") {
      t.tool = "upscale";
      t.upscale = s.upModel;
      if (s.upSize === "custom") { t.width = num(s.upW); t.height = num(s.upH); }
      else t.scale = Number(s.upSize);
    } else if (s.kind === "background") {
      t.tool = "remove-background";
      t.smallModel = s.small;
      t.background = s.bg === "transparent" ? null : s.bg === "white" ? "#ffffff" : s.bg === "black" ? "#000000" : s.bgColour;
    } else if (s.kind === "restore") {
      t.tool = s.restore;
      t.strength = s.strength;
    } else t.tool = "strip-metadata";
    return { outDir: state.dest, tool: t };
  }
  /** Why the current choices cannot run yet, or "". */
  function problem() {
    if (s.kind === "resize" && s.resizeMode === "size" && !num(s.width) && !num(s.height)) return "Type a width or a height.";
    if (s.kind === "upscale" && s.upSize === "custom" && !num(s.upW) && !num(s.upH)) return "Type a width or a height.";
    return "";
  }
  function planFor(f) {
    if (!usable(f)) return { label: "Pictures only", active: false };
    const label = { resize: "Resize", upscale: s.upSize === "custom" ? "Upscale" : `Upscale ${s.upSize}×`, background: "Remove background", restore: "Restore", metadata: "Remove metadata" }[s.kind];
    return { label, active: true };
  }
  function jobs() {
    const files = pictures();
    for (const f of state.files) if (!files.includes(f)) { f.status = "skipped"; f.note = "Pictures only"; }
    if (!files.length) return [];
    return [{ id: "job" + Date.now() + "tool", merge: false, tool: true, fileIds: files.map((f) => f.id), paths: files.map((f) => f.path), options: options() }];
  }

  // ----------------------------------------------------------------- panel
  function seg(items, current, pick, cls) {
    const box = el("div", { class: "seg" + (cls ? " " + cls : ""), role: "group" });
    for (const it of items) box.append(el("button", { type: "button", "aria-pressed": String(it.id === current), onclick: () => pick(it.id) }, it.label));
    return box;
  }
  function field(label, value, set, unit) {
    const input = el("input", { type: "number", min: "1", inputmode: "numeric", value: value ?? "", "aria-label": label, placeholder: "auto" });
    input.oninput = () => { set(input.value); refreshFoot(); };
    return el("label", { class: "px-field" }, el("span", {}, label), el("div", { class: "size-input" }, input, el("span", {}, unit || "px")));
  }
  const change = (fn) => (v) => { resetResults(); fn(v); save(); render(); };
  function save() {
    const keep = (({ exts, available, fresh, ...rest }) => rest)(s);
    localStorage.setItem("rcc.tools", JSON.stringify(keep));
  }
  function load() {
    try { Object.assign(s, JSON.parse(localStorage.getItem("rcc.tools") || "{}")); } catch {}
    if (!KINDS.some((k) => k.id === s.kind)) s.kind = "upscale";
    s.fresh = !localStorage.getItem("rcc.tools");
  }

  function renderPanel() {
    const pane = $("pane-tools");
    const focused = document.activeElement?.closest?.("#pane-tools") && document.activeElement.tagName === "INPUT";
    if (focused) return; // do not rebuild under someone's typing
    pane.replaceChildren();
    const list = el("div", { class: "tool-list", role: "group", "aria-label": "Tool" });
    for (const k of KINDS) list.append(el("button", { class: "chip", type: "button", "aria-pressed": String(k.id === s.kind), onclick: () => change((v) => (s.kind = v))(k.id) }, k.label));
    pane.append(el("div", { class: "group" }, el("h3", {}, "Tool"), list, el("p", { class: "hint" }, KINDS.find((k) => k.id === s.kind).hint)));

    if (needsAddon()) {
      pane.append(el("div", { class: "group addon-note" }, el("h3", {}, "A free add-on"),
        el("p", { class: "hint" }, `${KINDS.find((k) => k.id === s.kind).label} is one of the free AI tools. They cost nothing: a one-time download of about ${mb(addon.totalBytes || 0)}, kept in a folder you choose. After that they work without the internet, and your pictures never leave this computer.`),
        el("button", { class: "btn", type: "button", onclick: () => openAddon() }, "Add free AI tools…")));
    }
    if (s.kind === "resize") {
      const g = el("div", { class: "group" }, el("h3", {}, "Size"),
        seg([{ id: "percent", label: "Percentage" }, { id: "size", label: "Fit within" }], s.resizeMode, change((v) => (s.resizeMode = v))));
      if (s.resizeMode === "percent") g.append(el("div", { class: "px-row" }, field("Scale", s.percent, (v) => { s.percent = v; save(); }, "%")),
        el("p", { class: "hint" }, "50% halves the width and the height."));
      else g.append(el("div", { class: "px-row" }, field("Width", s.width, (v) => { s.width = v; save(); }), field("Height", s.height, (v) => { s.height = v; save(); })),
        el("p", { class: "hint" }, "The picture keeps its shape and fits inside this box."));
      pane.append(g);
    }
    if (s.kind === "upscale") {
      const m = UPSCALE_MODELS.find((x) => x.id === s.upModel) || UPSCALE_MODELS[0];
      pane.append(el("div", { class: "group" }, el("h3", {}, "Quality"),
        seg(UPSCALE_MODELS, s.upModel, change((v) => (s.upModel = v)), "four"), el("p", { class: "hint" }, m.hint),
        battery && s.upModel === "quality" ? plugNote() : ""));
      const g = el("div", { class: "group" }, el("h3", {}, "Size"),
        seg([{ id: "2", label: "2×" }, { id: "4", label: "4×" }, { id: "custom", label: "Custom" }], s.upSize, change((v) => (s.upSize = v))));
      if (s.upSize === "custom") g.append(el("div", { class: "px-row" }, field("Width", s.upW, (v) => { s.upW = v; save(); }), field("Height", s.upH, (v) => { s.upH = v; save(); })),
        el("p", { class: "hint" }, "The picture keeps its shape and fits inside this box."));
      pane.append(g);
    }
    if (s.kind === "background") {
      const g = el("div", { class: "group" }, el("h3", {}, "New background"),
        seg([{ id: "transparent", label: "None" }, { id: "white", label: "White" }, { id: "black", label: "Black" }, { id: "custom", label: "Colour" }], s.bg, change((v) => (s.bg = v)), "four"));
      if (s.bg === "custom") {
        const c = el("input", { type: "color", value: s.bgColour, "aria-label": "Background colour", class: "colour" });
        c.oninput = () => { s.bgColour = c.value; save(); };
        g.append(el("div", { class: "opt" }, el("div", { class: "lbl" }, el("b", {}, "Colour")), c));
      }
      g.append(el("p", { class: "hint" }, s.bg === "transparent" ? "Saved as a PNG with a see-through background." : "The subject is placed on this colour."));
      const sw = el("input", { type: "checkbox" }); sw.checked = s.small;
      sw.onchange = () => change((v) => (s.small = v))(sw.checked);
      g.append(el("div", { class: "opt" }, el("div", { class: "lbl" }, el("b", {}, "Small model"), el("span", {}, "Faster, less memory, rougher edges")), el("label", { class: "switch" }, sw, el("i"))));
      pane.append(g);
    }
    if (s.kind === "restore") {
      const items = RESTORE.filter((r) => s.available.has(r.id));
      // Only what the menu offers too (Automatic is no longer one of them).
      if (!items.some((r) => r.id === s.restore)) s.restore = items[0]?.id || "denoise";
      const grid = el("div", { class: "tool-list", role: "group", "aria-label": "Restoration" });
      for (const r of items) grid.append(el("button", { class: "chip", type: "button", "aria-pressed": String(r.id === s.restore), onclick: () => change((v) => (s.restore = v))(r.id) }, r.label));
      pane.append(el("div", { class: "group" }, el("h3", {}, "What to fix"), grid, el("p", { class: "hint" }, items.find((r) => r.id === s.restore)?.hint || "")));
      if (s.restore === "denoise" || s.restore === "faces") {
        pane.append(el("div", { class: "group" }, el("h3", {}, "Strength"),
          seg([{ id: "light", label: "Light" }, { id: "standard", label: "Standard" }, { id: "strong", label: "Strong" }], s.strength, change((v) => (s.strength = v))),
          el("p", { class: "hint" }, s.strength === "light" ? "Keeps more of the original." : s.strength === "strong" ? "Changes the most." : "A balance of the two.")));
      }
    }
    const opts = el("div", { class: "group" }, el("h3", {}, "Options"));
    if (s.kind !== "metadata") {
      const sel = el("select", { class: "select", "aria-label": "Save as" });
      const formats = [["", "Same as original"], ["png", "PNG"], ["webp", "WebP"]];
      if (!(s.kind === "background" && s.bg === "transparent")) formats.splice(1, 0, ["jpg", "JPG"]);
      for (const [v, l] of formats) sel.append(el("option", { value: v, selected: v === s.format }, l));
      sel.onchange = () => change((v) => (s.format = v))(sel.value);
      opts.append(el("div", { class: "opt" }, el("div", { class: "lbl" }, el("b", {}, "Save as"), el("span", {}, "Originals are kept")), sel));
    }
    opts.append(el("div", { class: "opt" }, el("div", { class: "lbl" }, el("b", {}, "Save to"), el("span", { title: state.dest || "" }, state.dest || "Next to the originals")),
      el("button", { class: "btn small", type: "button", onclick: async () => { state.dest = state.dest ? null : await B.pickFolder("Choose where to save the results"); resetResults(); render(); } }, state.dest ? "Reset" : "Change")));
    pane.append(opts);
  }

  function refreshFoot() {
    const go = $("btn-go"), why = $("why");
    const n = pictures().length, bad = problem();
    go.className = "btn primary big";
    go.disabled = n === 0 || !!bad;
    const verb = { resize: "Resize", upscale: "Upscale", background: "Remove background from", restore: "Restore", metadata: "Clean" }[s.kind];
    go.textContent = needsAddon() ? "Add free AI tools…" : n === 0 ? verb.replace(" from", "") : `${verb} ${n} ${n === 1 ? "picture" : "pictures"}`;
    if (needsAddon()) go.disabled = false;
    why.hidden = !(bad || n === 0) || needsAddon();
    why.textContent = bad || "Image tools work on pictures.";
    $("btn-preview").hidden = n === 0 || s.kind === "resize" || s.kind === "metadata" || needsAddon();
    $("btn-preview").disabled = !!bad;
  }

  // ------------------------------------------------- models and downloads
  const mb = (n) => (n < 1048576 ? Math.max(1, Math.round(n / 1024)) + " KB" : n < 1073741824 ? (n / 1048576).toFixed(n < 10485760 ? 1 : 0) + " MB" : (n / 1073741824).toFixed(2) + " GB");
  let downloadWaiter = null;
  window.backend.onModelsEvent?.((e) => {
    if (e.type === "progress") {
      const frac = e.total ? e.done / e.total : 0;
      $("dl-bar").firstElementChild.style.width = Math.round(frac * 100) + "%";
      $("dl-status").textContent = `${e.name} · ${mb(e.done)} of ${mb(e.total)}`;
      $("ad-bar").firstElementChild.style.width = Math.round(frac * 100) + "%";
      $("ad-status").textContent = `${e.name} · ${mb(e.done)} of ${mb(e.total)}`;
      for (const row of document.querySelectorAll(`[data-model="${e.id}"] .m-state`)) row.textContent = Math.round((100 * e.have) / e.bytes) + "%";
      return;
    }
    const w = downloadWaiter; downloadWaiter = null;
    if (w) w(e);
    if ($("settings").open) renderModels();
  });
  function install(ids) {
    return new Promise((resolve) => { downloadWaiter = resolve; B.installModels(ids); });
  }
  /** Make sure the models for a job are here, asking first. Resolves true to go ahead. */
  async function ensure(paths, opts) {
    // Without the add-on, offer all of it in one go instead of one model at a time.
    if (needsAddon()) {
      if (!(await openAddon())) return false;
      if (!paths.length) return false;
    }
    const need = await B.toolNeeds(paths, opts);
    if (need.problem) { showProblem(need.problem); return false; }
    if (!need.missing.length) return true;
    const d = $("download");
    $("dl-list").replaceChildren(...need.missing.map((m) => el("li", {}, el("b", {}, m.name), el("span", {}, mb(m.bytes)))));
    $("dl-total").textContent = need.missing.length > 1 ? `${mb(need.bytes)} in total. ` : "";
    $("dl-progress").hidden = true; $("dl-error").hidden = true;
    $("dl-go").hidden = false; $("dl-go").disabled = false; $("dl-go").textContent = `Download ${mb(need.bytes)}`;
    return new Promise((resolve) => {
      let busy = false;
      const finish = (ok) => { d.close(); resolve(ok); };
      const run = async () => {
        busy = true;
        $("dl-go").disabled = true; $("dl-progress").hidden = false; $("dl-error").hidden = true;
        $("dl-bar").firstElementChild.style.width = "0%"; $("dl-status").textContent = "Starting…";
        const r = await install(need.missing.map((m) => m.id));
        busy = false;
        if (r.type === "done") return finish(true);
        if (r.type === "cancelled") return finish(false);
        $("dl-progress").hidden = true; $("dl-error").hidden = false; $("dl-error").textContent = r.error || "The download failed.";
        $("dl-go").disabled = false; $("dl-go").textContent = "Try again";
      };
      $("dl-go").onclick = run;
      $("dl-cancel").onclick = () => { if (busy) B.cancelModels(); else finish(false); };
      d.oncancel = (e) => { e.preventDefault(); $("dl-cancel").onclick(); };
      d.showModal();
      if (settings.askDownload === false) run();
    });
  }
  function showProblem(text) {
    const why = $("why");
    why.hidden = false; why.textContent = text; why.classList.add("err");
    setTimeout(() => why.classList.remove("err"), 8000);
  }

  // ------------------------------------------------------- the AI add-on
  async function refreshAddon() {
    try { addon = await B.addonStatus(); } catch { addon = { on: true }; }
    const sum = $("ad-summary");
    if (sum) {
      sum.textContent = addon.problem ? addon.problem
        : addon.on ? `Added. ${mb(addon.totalBytes - addon.missingBytes)} in ${addon.folder}`
        : `Upscale, Remove Background and Restore Photo. Free; a one-time download of about ${mb(addon.totalBytes)}.`;
      sum.classList.toggle("err", !!addon.problem);
      $("ad-open").textContent = addon.on ? "Manage…" : "Add free…";
    }
    return addon;
  }
  /** The add-on window. Resolves true once the AI tools are there. */
  async function openAddon() {
    await refreshAddon();
    const d = $("addon");
    let chosen, busy = false, where = { folder: addon.folder, freeBytes: addon.freeBytes };
    const show = () => {
      const on = addon.on, need = addon.missingBytes;
      $("ad-lead").textContent = on
        ? "The free AI tools are added. Right-click a picture and look under Image Tools. They run on this computer: no internet needed, and your pictures are never uploaded."
        : "Upscale, Remove Background and Restore Photo are free. No account, no limits, nothing to pay later. One download and they are yours: they run on this computer, work without the internet, and your pictures are never uploaded.";
      $("ad-what").hidden = on;
      $("ad-folder").textContent = where.folder; $("ad-folder").title = where.folder;
      const room = (n) => (n >= 10 * 1073741824 ? Math.round(n / 1073741824) + " GB" : mb(n));
      $("ad-free").textContent = addon.problem && on ? "" : where.freeBytes != null ? `${room(where.freeBytes)} free there` : "";
      $("ad-keep").textContent = on ? "Kept in" : "Keep them in";
      $("ad-change").textContent = on ? "Move…" : "Change…";
      $("ad-change").disabled = busy;
      $("ad-size").textContent = on ? `${mb(addon.totalBytes - need)} on disk` : `${mb(need)} to download`;
      $("ad-remove").hidden = !on || busy;
      $("ad-cancel").textContent = busy ? "Cancel" : on ? "Done" : "Not now";
      $("ad-go").hidden = on && !need;
      $("ad-go").disabled = busy;
      $("ad-go").textContent = on ? `Download the missing ${mb(need)}` : `Download free · ${mb(need)}`;
      if (addon.problem && !busy) { $("ad-error").hidden = false; $("ad-error").textContent = addon.problem; }
    };
    $("ad-progress").hidden = true; $("ad-error").hidden = true;
    show();
    return new Promise((resolve) => {
      const finish = () => { d.close(); render(); resolve(addon.on && !addon.missingBytes); };
      $("ad-change").onclick = async () => {
        const folder = await B.pickFolder(addon.on ? "Choose where to move the AI tools" : "Choose where to keep the AI tools");
        if (!folder) return;
        $("ad-error").hidden = true;
        if (addon.on) {
          busy = true; show();
          $("ad-progress").hidden = false; $("ad-bar").firstElementChild.style.width = "100%"; $("ad-status").textContent = "Moving…";
          const err = await B.addonMove(folder);
          busy = false; $("ad-progress").hidden = true;
          await refreshAddon();
          where = { folder: addon.folder, freeBytes: addon.freeBytes };
          if (err) { $("ad-error").hidden = false; $("ad-error").textContent = err; }
        } else {
          chosen = folder;
          where = await B.addonWhere(folder);
        }
        show();
      };
      $("ad-go").onclick = async () => {
        busy = true; show();
        $("ad-error").hidden = true; $("ad-progress").hidden = false;
        $("ad-bar").firstElementChild.style.width = "0%"; $("ad-status").textContent = "Starting…";
        const r = await new Promise((res) => { downloadWaiter = res; B.addonAdd(chosen || null); });
        busy = false; $("ad-progress").hidden = true;
        await refreshAddon();
        where = { folder: addon.folder, freeBytes: addon.freeBytes };
        if (r.type === "failed") { $("ad-error").hidden = false; $("ad-error").textContent = r.error || "The download failed."; }
        show();
        render();
        if (r.type === "failed") $("ad-go").textContent = "Try again";
      };
      $("ad-remove").onclick = async () => {
        if ($("ad-remove").dataset.sure !== "1") { $("ad-remove").dataset.sure = "1"; $("ad-remove").textContent = "Delete the AI tools?"; return; }
        delete $("ad-remove").dataset.sure; $("ad-remove").textContent = "Remove AI tools";
        const err = await B.addonRemove();
        await refreshAddon();
        where = { folder: addon.folder, freeBytes: addon.freeBytes };
        if (err) { $("ad-error").hidden = false; $("ad-error").textContent = err; }
        show();
      };
      $("ad-cancel").onclick = () => { if (busy) B.cancelModels(); else finish(); };
      $("ad-close").onclick = () => $("ad-cancel").onclick();
      d.oncancel = (e) => { e.preventDefault(); $("ad-cancel").onclick(); };
      delete $("ad-remove").dataset.sure; $("ad-remove").textContent = "Remove AI tools";
      if (!d.open) d.showModal();
    });
  }

  // A laptop on battery: the graphics card slows right down, so Best asks to
  // plug in. Checked every few seconds; the note goes when the charger goes in.
  let battery = false;
  function plugNote() {
    const n = el("div", { class: "plug-note", role: "note" });
    n.innerHTML = `${PLUG}<span><b>Plug in your laptop.</b> On battery the graphics card slows down, so Best takes much longer.</span>`;
    return n;
  }
  async function checkPower() {
    let now = false;
    try { now = !!(await window.backend.powerState?.())?.battery; } catch {}
    if (now === battery) return;
    battery = now;
    if (s.kind === "upscale" && $("pane-tools")?.childElementCount) renderPanel();
  }
  setTimeout(checkPower, 0);
  setInterval(checkPower, 5000);

  // The list in Settings.
  async function renderModels() {
    const box = $("models");
    if (!box) return;
    refreshAddon();
    const { models, engine } = await B.modelsStatus();
    const used = models.filter((m) => m.installed && !m.bundled).reduce((a, m) => a + m.bytes, 0);
    box.replaceChildren();
    for (const m of models) {
      const state = el("span", { class: "m-state" }, m.bundled ? "Included" : "");
      const btn = m.bundled ? null : m.installed
        ? el("button", { class: "btn small ghost danger", type: "button", onclick: async () => { await B.removeModel(m.id); renderModels(); } }, "Remove")
        : el("button", { class: "btn small", type: "button", onclick: async (e) => { e.target.disabled = true; state.textContent = "0%"; await install([m.id]); renderModels(); } }, "Download");
      box.append(el("li", { "data-model": m.id }, el("div", { class: "m-info" }, el("b", {}, m.name), el("span", {}, `${m.use} · ${mb(m.bytes)} · ${m.license}`)), state, btn));
    }
    $("models-used").textContent = used ? `${mb(used)} used` : "Nothing downloaded yet";
    $("models-dir").textContent = engine.modelsDir; $("models-dir").title = engine.modelsDir;
    const gb = (engine.memoryMb / 1024).toFixed(0);
    $("ai-engine").textContent = engine.problem ? engine.problem
      : engine.gpu ? `Graphics card (${engine.gpu}) with the processor as fallback. ${gb} GB memory.` : `Runs on the processor. ${gb} GB memory.`;
    $("ai-engine").classList.toggle("err", !!engine.problem);
  }

  // --------------------------------------------------------------- preview
  async function preview() {
    const f = pictures()[0];
    if (!f) return;
    const opts = options();
    if (!(await ensure([f.path], opts))) return;
    const d = $("preview");
    $("pv-title").textContent = f.name;
    $("pv-stage").hidden = true; $("pv-busy").hidden = false; $("pv-note").textContent = "";
    $("pv-busy").textContent = "Making a preview…";
    d.showModal();
    const r = await B.toolPreview(f.path, opts);
    if (!d.open) return;
    if (r.error || !r.after) { $("pv-busy").textContent = r.error || r.note || "There was nothing to change in this picture."; return; }
    $("pv-before").src = r.before; $("pv-after").src = r.after;
    $("pv-busy").hidden = true; $("pv-stage").hidden = false;
    $("pv-stage").classList.toggle("checker", s.kind === "background" && s.bg === "transparent");
    $("pv-note").textContent = [r.piece ? "Showing a piece from the middle at full detail." : "", r.note || ""].filter(Boolean).join(" ");
    setSplit(50);
  }
  function setSplit(pct) {
    const p = Math.max(0, Math.min(100, pct));
    $("pv-stage").style.setProperty("--split", p + "%");
  }
  function wirePreview() {
    const stage = $("pv-stage");
    const move = (e) => { const r = stage.getBoundingClientRect(); setSplit(((e.clientX - r.left) / r.width) * 100); };
    stage.addEventListener("pointerdown", (e) => { stage.setPointerCapture(e.pointerId); move(e); stage.onpointermove = move; });
    stage.addEventListener("pointerup", () => { stage.onpointermove = null; });
    stage.addEventListener("keydown", (e) => {
      const now = parseFloat(stage.style.getPropertyValue("--split")) || 50;
      if (e.key === "ArrowLeft") setSplit(now - 5);
      if (e.key === "ArrowRight") setSplit(now + 5);
    });
    $("pv-close").onclick = () => $("preview").close();
    $("btn-preview").onclick = preview;
  }

  async function init() {
    load();
    try {
      const cat = await B.toolCatalog();
      s.exts = new Set(cat.exts);
      const ids = new Set(cat.actions.map((a) => a.id));
      s.available = new Set(["restore", "faces", "denoise", "scratches", "colorize"].filter((r) => ids.has(r === "restore" ? "restore" : "restore-" + r)));
    } catch {}
    await refreshAddon();
    // Someone new to the tools starts on one that works straight away.
    if (s.fresh && !addon.on) s.kind = "resize";
    $("ad-open").onclick = async () => { await openAddon(); renderModels(); refreshAddon(); };
    wirePreview();
  }
  /** Opened from the right-click menu on a tool that asks for a size. */
  function open(id) {
    if (id === "ai-tools") {
      // "Add AI Tools…" in the right-click menu.
      state.mode = "tools";
      if (!AI_KINDS.has(s.kind)) s.kind = "upscale";
      setTimeout(openAddon, 250);
      return;
    }
    if (id === "resize") { s.kind = "resize"; s.resizeMode = "size"; }
    else if (id === "upscale") { s.kind = "upscale"; s.upSize = "custom"; }
    else return;
    state.mode = "tools";
    setTimeout(() => document.querySelector("#pane-tools .px-field input")?.focus(), 200);
  }

  return { s, usable, pictures, options, planFor, jobs, renderPanel, refreshFoot, ensure, renderModels, init, open, problem, openAddon, needsAddon };
})();
