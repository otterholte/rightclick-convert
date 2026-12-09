// One small API for the UI. Inside the app it talks to the Rust engine;
// opened in a plain browser it fakes everything so the design can be worked on.
(function () {
  const T = window.__TAURI__;

  if (T) {
    const { invoke } = T.core;
    const { listen } = T.event;
    const win = T.window.getCurrentWindow();
    window.backend = {
      real: true,
      inspect: (paths) => invoke("inspect", { paths }),
      catalog: () => invoke("catalog"),
      convert: (job, paths, options) => invoke("convert", { job, paths, options }),
      cancel: () => invoke("cancel"),
      onJobEvent: (cb) => listen("job-event", (e) => cb(e.payload)),
      onFiles: (cb) => listen("files-added", (e) => cb(e.payload)),
      onDrag: (cb) => {
        listen("tauri://drag-enter", () => cb("enter"));
        listen("tauri://drag-leave", () => cb("leave"));
        listen("tauri://drag-drop", (e) => cb("drop", e.payload.paths || []));
      },
      initialFiles: () => invoke("initial_files"),
      pickFiles: async () => {
        const r = await T.dialog.open({ multiple: true, title: "Choose files to convert" });
        return r ? (Array.isArray(r) ? r : [r]) : [];
      },
      pickFolder: async (title) => (await T.dialog.open({ directory: true, title: title || "Choose a folder" })) || null,
      reveal: (path) => invoke("reveal", { path }),
      thumb: (path) => invoke("thumb", { path }),
      settings: () => invoke("get_settings"),
      setSettings: (patch) => invoke("set_settings", { patch }),
      setMenu: (on) => invoke("set_menu", { on }),
      finishOnboarding: (answers) => invoke("finish_onboarding", answers),
      setDesktopShortcut: (on) => invoke("set_desktop_shortcut", { on }),
      // image tools
      toolCatalog: () => invoke("tool_catalog"),
      toolNeeds: (paths, options) => invoke("tool_needs", { paths, options }),
      upscaleEstimate: (paths, options) => invoke("upscale_estimate", { paths, options }),
      toolPreview: (path, options) => invoke("tool_preview", { path, options }),
      modelsStatus: () => invoke("models_status"),
      installModels: (ids) => invoke("models_install", { ids }),
      cancelModels: () => invoke("models_cancel"),
      removeModel: (id) => invoke("models_remove", { id }),
      importModels: (folder) => invoke("models_import", { folder }),
      addonStatus: () => invoke("addon_status"),
      addonWhere: (chosen) => invoke("addon_where", { chosen }),
      addonAdd: (folder) => invoke("addon_add", { folder }),
      addonMove: (folder) => invoke("addon_move", { folder }),
      addonRemove: () => invoke("addon_remove"),
      onModelsEvent: (cb) => listen("models-event", (e) => cb(e.payload)),
      win: { minimize: () => win.minimize(), toggleMaximize: () => win.toggleMaximize(), close: () => win.close(), show: () => win.show().then(() => win.setFocus()) },
      // toast window
      quickState: () => invoke("quick_state"),
      onQuickEvent: (cb) => listen("quick-event", (e) => cb(e.payload)),
      quickClose: () => invoke("quick_close"),
      quickDownload: (ok) => invoke("quick_download", { ok }),
      onQuickDownload: (cb) => listen("quick-download", (e) => cb(e.payload)),
      onQuickHint: (cb) => listen("quick-hint", (e) => cb(e.payload)),
      onQuickPower: (cb) => listen("quick-power", (e) => cb(e.payload)),
      powerState: () => invoke("power_state"),
      openApp: () => invoke("open_app"),
    };
    return;
  }

  // ------------------------------------------------------------------ mock
  const listeners = { job: [], files: [], quick: [], models: [], quickDownload: [] };
  const m = (id, name, use, mb, license, installed, bundled) => ({ id, name, use, bytes: Math.round(mb * 1048576), license, installed: !!installed, bundled: !!bundled });
  const MODELS = [
    m("realesr-general-x4v3", "Real-ESRGAN General v3", "Quick Upscale", 4.6, "BSD-3-Clause", true),
    m("realesrgan-x4plus", "Real-ESRGAN x4plus", "Upscale, without a graphics card", 63.9, "BSD-3-Clause"),
    m("isnet-general", "IS-Net General", "Remove Background", 170.4, "Apache-2.0"),
    m("u2netp", "U²-Net small", "Remove Background (small model)", 4.4, "Apache-2.0"),
    m("yunet", "YuNet face detector", "Finds faces", 0.22, "MIT", true, true),
    m("ddcolor", "DDColor", "Colorize", 934.2, "Apache-2.0"),
  ];
  const USUAL = "C:\\Users\\you\\AppData\\Local\\RightClick Convert\\models";
  const ADDON = { on: (new URLSearchParams(location.search).get("demo") || "").includes("addon"), folder: USUAL, custom: false, freeBytes: 212 * 1073741824, problem: null };
  const addonStatus = () => {
    const rest = MODELS.filter((x) => !x.bundled);
    return { ...ADDON, totalBytes: rest.reduce((a, x) => a + x.bytes, 0), missingBytes: rest.filter((x) => !x.installed).reduce((a, x) => a + x.bytes, 0) };
  };
  const NEEDS = { upscale: { fast: ["realesr-general-x4v3"], quality: ["realesrgan-x4plus"] } };
  const needed = (t) => {
    if (!t) return [];
    if (t.tool === "upscale") return NEEDS.upscale[t.upscale || "fast"];
    return { "remove-background": [t.smallModel ? "u2netp" : "isnet-general"], colorize: ["ddcolor"] }[t.tool] || [];
  };
  const swatch = (a, b) => "data:image/svg+xml," + encodeURIComponent(`<svg xmlns="http://www.w3.org/2000/svg" width="640" height="420"><defs><linearGradient id="g" x1="0" y1="0" x2="1" y2="1"><stop offset="0" stop-color="${a}"/><stop offset="1" stop-color="${b}"/></linearGradient></defs><rect width="640" height="420" fill="url(#g)"/><circle cx="320" cy="200" r="110" fill="#fff" fill-opacity=".85"/></svg>`);
  const KINDS = {
    jpg: "image", jpeg: "image", jfif: "image", png: "image", webp: "image", heic: "image", gif: "image",
    mp4: "video", mov: "video", mp3: "audio", wav: "audio", pdf: "pdf", docx: "document", xlsx: "spreadsheet", pptx: "presentation",
  };
  const COMPRESS = { jpg: "jpg", jpeg: "jpg", jfif: "jpg", png: "png", webp: "webp", mp4: "mp4", mov: "mp4", mp3: "mp3", wav: "flac", pdf: "pdf" };
  const t = (id, label, hint) => ({ id, label, hint });
  const CATALOG = {
    image: [t("jpg", "JPG", "Photos, works everywhere"), t("png", "PNG", "Lossless, keeps transparency"), t("webp", "WebP", "Small files for the web"), t("avif", "AVIF", "Smallest files, newest format"), t("pdf", "PDF", "Document you can share or print"), t("gif", "GIF", "Simple graphics"), t("bmp", "BMP", "Uncompressed bitmap"), t("tiff", "TIFF", "Print and archiving"), t("ico", "ICO", "Windows icon")],
    video: [t("mp4", "MP4", "Plays everywhere"), t("webm", "WebM", "Open format for the web"), t("mov", "MOV", "Apple and editing apps"), t("mkv", "MKV", "Flexible container"), t("gif", "GIF", "Short silent loop"), t("mp3", "MP3", "Audio only"), t("m4a", "M4A", "Audio only, AAC"), t("wav", "WAV", "Audio only, uncompressed")],
    audio: [t("mp3", "MP3", "Plays everywhere"), t("m4a", "M4A", "AAC, small and clear"), t("wav", "WAV", "Uncompressed"), t("flac", "FLAC", "Lossless, half the size of WAV"), t("ogg", "OGG", "Open format"), t("opus", "Opus", "Best quality at low bitrates")],
    pdf: [t("jpg", "JPG", "One image per page"), t("png", "PNG", "One sharp image per page"), t("webp", "WebP", "One small image per page"), t("txt", "Text", "Just the words"), t("docx", "Word", "Editable document")],
    document: [t("pdf", "PDF", "Looks the same everywhere"), t("docx", "Word", "Modern Word document"), t("txt", "Text", "Just the words"), t("html", "HTML", "Web page"), t("rtf", "RTF", "Opens in any editor")],
    spreadsheet: [t("pdf", "PDF", "Looks the same everywhere"), t("xlsx", "Excel", "Modern Excel workbook"), t("csv", "CSV", "Plain data, first sheet")],
    presentation: [t("pdf", "PDF", "One page per slide"), t("png", "PNG", "One image per slide"), t("jpg", "JPG", "One image per slide")],
  };
  const info = (path, size) => {
    const name = path.split(/[\\/]/).pop();
    const ext = name.split(".").pop().toLowerCase();
    return { path, name, ext, kind: KINDS[ext] || null, size, compressTarget: COMPRESS[ext] || null };
  };
  let cancelled = false;
  const params = new URLSearchParams(location.search);
  const demo = params.get("demo") || "";
  const sample = {
    photos: Array.from({ length: 14 }, (_, i) => [`C:\\Users\\you\\Pictures\\Trip\\IMG_${4120 + i}.jfif`, 2.1e6 + i * 173e3]),
    mixed: [["C:\\Users\\you\\Downloads\\Product-photo.png", 3.4e6], ["C:\\Users\\you\\Downloads\\banner with a really long descriptive file name final v3.jfif", 1.2e6], ["C:\\Users\\you\\Videos\\Recording.mov", 184e6], ["C:\\Users\\you\\Documents\\Proposal.docx", 88e3], ["C:\\Users\\you\\Documents\\Scan.pdf", 6.1e6], ["C:\\Users\\you\\Music\\Interview.wav", 52e6]],
  };
  window.backend = {
    real: false,
    inspect: async (paths) => paths.map((p) => info(p, 1e6 + Math.random() * 4e6)).filter((f) => f.kind),
    catalog: async () => CATALOG,
    convert: async (job, paths, options) => {
      cancelled = false;
      const emit = (event) => listeners.job.forEach((cb) => cb({ job, event }));
      emit({ type: "started", total: paths.length });
      let done = 0, inB = 0, outB = 0, failed = 0;
      const run = (i) => new Promise((res) => {
        emit({ type: "itemStart", index: i });
        let f = 0;
        const step = () => {
          if (cancelled) { emit({ type: "itemFailed", index: i, error: "Cancelled" }); return res(); }
          f += 0.12 + Math.random() * 0.2;
          if (f < 1) { emit({ type: "itemProgress", index: i, fraction: f }); return setTimeout(step, 110); }
          const size = 2e6 + i * 1e5;
          if (demo.includes("fail") && i === 2) { failed++; emit({ type: "itemFailed", index: i, error: "This image could not be read (unknown format)" }); return res(); }
          const out = options.tool ? size * 3.1 : options.compress === "off" ? size * 0.9 : size * 0.34;
          done++; inB += size; outB += out;
          emit({ type: "itemDone", index: i, output: paths[i].replace(/\.\w+$/, "." + (options.to || "jpg")), inBytes: size, outBytes: out, ms: 300, note: null });
          res();
        };
        setTimeout(step, 80);
      });
      for (let i = 0; i < paths.length; i += 3) await Promise.all([i, i + 1, i + 2].filter((x) => x < paths.length).map(run));
      emit({ type: "finished", done, skipped: 0, failed, cancelled, inBytes: inB, outBytes: outB, ms: 2000, outputs: ["C:\\out"], firstError: null, targetBytes: options.targetBytes || null, finalBytes: options.targetBytes ? options.targetBytes * 0.94 : 0 });
    },
    cancel: async () => { cancelled = true; },
    onJobEvent: (cb) => listeners.job.push(cb),
    onFiles: (cb) => listeners.files.push(cb),
    onDrag: () => {},
    initialFiles: async () => ({ paths: (sample[demo.split(",")[0]] || []).map((x) => x[0]), targetSize: demo.includes("size"), tool: params.get("tool") }),
    pickFiles: async () => sample.photos.map((x) => x[0]),
    pickFolder: async () => "C:\\Users\\you\\Desktop\\Converted",
    reveal: async () => {},
    thumb: async () => null,
    settings: async () => ({ quickCompress: "off", gpu: true, gpuAvailable: true, menu: true, version: "1.0.0", naming: "paren", onboarded: !demo.includes("welcome"), desktopShortcut: true, aiBackend: "auto", aiMemoryMb: null, askDownload: true }),
    setSettings: async () => {},
    setMenu: async (on) => on,
    finishOnboarding: async () => true,
    setDesktopShortcut: async (on) => on,
    toolCatalog: async () => ({
      exts: ["jpg", "jpeg", "jfif", "png", "webp", "heic", "gif", "bmp", "tiff", "avif"],
      actions: ["resize-50", "resize-1920", "resize", "upscale-4x-hq", "upscale-art", "upscale", "remove-bg", "restore-denoise", "restore-scratches", "strip-metadata"].map((id) => ({ id })),
    }),
    toolNeeds: async (paths, options) => {
      const missing = needed(options.tool).map((id) => MODELS.find((x) => x.id === id)).filter((x) => x && !x.installed);
      return { problem: demo.includes("noengine") ? "The AI engine (ONNX Runtime) is missing from the RightClick Convert folder" : null, missing, bytes: missing.reduce((a, x) => a + x.bytes, 0) };
    },
    // ?demo=slowpc pretends there is no graphics card.
    upscaleEstimate: async (paths, options) => {
      if (options.tool?.upscale === "fast") return null;
      const slow = demo.includes("slowpc"), balanced = options.tool?.upscale === "balanced";
      const best = paths.length * (slow ? 290 : 19), bal = paths.length * (slow ? 165 : 11);
      return { seconds: balanced || slow ? bal : best, bestSeconds: best, switched: slow && !balanced, device: slow ? "builtin" : "card", measured: !slow };
    },
    toolPreview: async () => new Promise((res) => setTimeout(() => res({ before: swatch("#8a8f98", "#5d6470"), after: swatch("#f7a65c", "#d9481a"), note: null, piece: false }), 500)),
    modelsStatus: async () => ({ models: MODELS, engine: { problem: null, gpu: "DirectML", memoryMb: 16087, defaultBudgetMb: 5362, modelsDir: "C:\\Users\\you\\AppData\\Local\\RightClick Convert\\models" } }),
    installModels: async (ids) => {
      const list = ids.map((id) => MODELS.find((x) => x.id === id)).filter(Boolean);
      const total = list.reduce((a, x) => a + x.bytes, 0);
      let done = 0;
      // ?demo=slowdl pretends to be a 1.2 MB/s connection, to see the time left.
      const slow = demo.includes("slowdl");
      for (const x of list) {
        for (let have = 0; have < x.bytes; ) {
          await new Promise((r) => setTimeout(r, slow ? 250 : 90));
          have = Math.min(x.bytes, have + (slow ? 314573 : x.bytes / 8));
          listeners.models.forEach((cb) => cb({ type: "progress", id: x.id, name: x.name, have, bytes: x.bytes, done: done + have, total }));
        }
        done += x.bytes; x.installed = true;
      }
      listeners.models.forEach((cb) => cb({ type: "done" }));
    },
    addonStatus: async () => addonStatus(),
    addonWhere: async (chosen) => ({ folder: chosen ? chosen + "\\RightClick Convert AI tools" : USUAL, freeBytes: chosen ? 931 * 1073741824 : ADDON.freeBytes }),
    addonAdd: async (folder) => {
      if (folder) { ADDON.folder = folder + "\\RightClick Convert AI tools"; ADDON.custom = true; ADDON.freeBytes = 931 * 1073741824; }
      ADDON.on = true;
      await window.backend.installModels(MODELS.filter((x) => !x.installed).map((x) => x.id));
    },
    addonMove: async (folder) => { ADDON.folder = folder ? folder + "\\RightClick Convert AI tools" : USUAL; ADDON.custom = !!folder; return null; },
    addonRemove: async () => { for (const x of MODELS) if (!x.bundled) x.installed = false; ADDON.on = false; ADDON.folder = USUAL; ADDON.custom = false; return null; },
    cancelModels: async () => {},
    removeModel: async (id) => { const x = MODELS.find((y) => y.id === id); if (x) x.installed = false; return null; },
    importModels: async () => ({ added: [] }),
    onModelsEvent: (cb) => listeners.models.push(cb),
    quickDownload: async () => {},
    onQuickDownload: (cb) => listeners.quickDownload.push(cb),
    _emitQuickDownload: (e) => listeners.quickDownload.forEach((cb) => cb(e)),
    onQuickHint: (cb) => (window.__quickHint = cb),
    onQuickPower: (cb) => (window.__quickPower = cb),
    powerState: async () => ({ battery: demo.includes("battery") }),
    win: { minimize() {}, toggleMaximize() {}, close() {}, show() {} },
    quickState: async () => window.__mockQuick || null,
    onQuickEvent: (cb) => listeners.quick.push(cb),
    quickClose: async () => {},
    openApp: async () => {},
    _emitQuick: (e) => listeners.quick.forEach((cb) => cb(e)),
  };
})();
