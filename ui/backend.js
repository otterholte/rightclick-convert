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
      win: { minimize: () => win.minimize(), toggleMaximize: () => win.toggleMaximize(), close: () => win.close(), show: () => win.show().then(() => win.setFocus()) },
      // toast window
      quickState: () => invoke("quick_state"),
      onQuickEvent: (cb) => listen("quick-event", (e) => cb(e.payload)),
      quickClose: () => invoke("quick_close"),
      openApp: () => invoke("open_app"),
    };
    return;
  }

  // ------------------------------------------------------------------ mock
  const listeners = { job: [], files: [], quick: [] };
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
          const out = options.compress === "off" ? size * 0.9 : size * 0.34;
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
    initialFiles: async () => ({ paths: (sample[demo.split(",")[0]] || []).map((x) => x[0]), targetSize: demo.includes("size") }),
    pickFiles: async () => sample.photos.map((x) => x[0]),
    pickFolder: async () => "C:\\Users\\you\\Desktop\\Converted",
    reveal: async () => {},
    thumb: async () => null,
    settings: async () => ({ quickCompress: "off", gpu: true, gpuAvailable: true, menu: true, version: "1.0.0", naming: "paren", onboarded: !demo.includes("welcome"), desktopShortcut: true }),
    setSettings: async () => {},
    setMenu: async (on) => on,
    finishOnboarding: async () => true,
    setDesktopShortcut: async (on) => on,
    win: { minimize() {}, toggleMaximize() {}, close() {}, show() {} },
    quickState: async () => window.__mockQuick || null,
    onQuickEvent: (cb) => listeners.quick.push(cb),
    quickClose: async () => {},
    openApp: async () => {},
    _emitQuick: (e) => listeners.quick.forEach((cb) => cb(e)),
  };
})();
