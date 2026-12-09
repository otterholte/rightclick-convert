//! Tiny command-line front end for the engine, used by the test suite.
//!   rcc-cli --to webp [--compress balanced] [--max 1920] [--merge]
//!             [--normalize] [--no-gpu] [--out DIR] FILES...
//!
//! Image tools:
//!   rcc-cli --tool upscale-4x [--download] FILES...
//!   rcc-cli --tool remove-bg --background "#ffffff" photo.jpg
//!   rcc-cli --tool resize --width 1200 photo.jpg
//!   rcc-cli --models list | install ID...|all | remove ID... | import FOLDER
//!   rcc-cli --ai-tools status | add [--folder DIR] | move DIR|default | use DIR | remove
//!   rcc-cli --plan photo.jpg      what Automatic Restoration would do
//!   rcc-cli --tool upscale --upscale-model quality --plan FILES...   how long it would take
//!   rcc-cli --engine-info

use rcc_engine::run::{run, Event};
use rcc_engine::tools::runtime::Backend;
use rcc_engine::tools::{Strength, ToolOptions, UpscaleModel};
use rcc_engine::{Level, Options};
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;

fn main() {
    let mut opts = Options::default();
    let mut files: Vec<PathBuf> = Vec::new();
    let mut quiet = false;
    let mut download = false;
    let mut plan_only = false;
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--to" => opts.to = args.next().unwrap_or_default(),
            "--compress" => opts.compress = Level::parse(&args.next().unwrap_or_default()).unwrap_or(Level::Balanced),
            "--max" => opts.max_dim = args.next().and_then(|s| s.parse().ok()),
            "--out" => opts.out_dir = args.next().map(PathBuf::from),
            "--merge" => opts.merge = true,
            "--naming" => opts.naming = rcc_engine::Naming::parse(&args.next().unwrap_or_default()).unwrap_or_default(),
            "--fit-mb" => opts.target_bytes = args.next().and_then(|s| s.parse::<f64>().ok()).map(|mb| (mb * 1_048_576.0) as u64),
            "--normalize" => opts.normalize = true,
            "--no-gpu" => opts.gpu = false,
            "--quiet" => quiet = true,
            "--tool" => {
                let id = args.next().unwrap_or_default();
                // Options given before --tool (a size, say) are kept.
                let chosen = ToolOptions::from_action(&id).unwrap_or_else(|| {
                    eprintln!("Unknown tool {id}");
                    std::process::exit(2);
                });
                let t = opts.tool.get_or_insert_with(ToolOptions::default);
                t.tool = chosen.tool;
                if id != "resize" && id != "upscale" {
                    (t.upscale, t.scale, t.percent, t.width, t.height) = (chosen.upscale, chosen.scale, chosen.percent, chosen.width, chosen.height);
                }
            }
            "--scale" => tool(&mut opts).scale = args.next().and_then(|s| s.parse().ok()).unwrap_or(4.0),
            "--width" => tool(&mut opts).width = args.next().and_then(|s| s.parse().ok()),
            "--height" => tool(&mut opts).height = args.next().and_then(|s| s.parse().ok()),
            "--percent" => tool(&mut opts).percent = args.next().and_then(|s| s.parse().ok()),
            "--strength" => tool(&mut opts).strength = Strength::parse(&args.next().unwrap_or_default()).unwrap_or_default(),
            "--background" => tool(&mut opts).background = args.next(),
            "--small-model" => tool(&mut opts).small_model = true,
            "--colorize" => tool(&mut opts).colorize = true,
            "--format" => tool(&mut opts).format = args.next(),
            "--backend" => tool(&mut opts).backend = Backend::parse(&args.next().unwrap_or_default()).unwrap_or_default(),
            "--memory-mb" => tool(&mut opts).memory_mb = args.next().and_then(|s| s.parse().ok()),
            "--upscale-model" => {
                tool(&mut opts).upscale = match args.next().unwrap_or_default().as_str() {
                    "quality" => UpscaleModel::Quality,
                    "balanced" => UpscaleModel::Balanced,
                    "artwork" => UpscaleModel::Artwork,
                    "lanczos" => UpscaleModel::Lanczos,
                    _ => UpscaleModel::Fast,
                }
            }
            // Fetch any models the job needs before starting.
            "--download" => download = true,
            "--plan" => plan_only = true,
            "--engine-info" => {
                // Unlike the app, this also tries the graphics backend for real.
                let mut info = serde_json::to_value(rcc_engine::tools::engine_info()).unwrap();
                match rcc_engine::tools::runtime::probe_gpu() {
                    Some(Ok(())) => info["gpuWorks"] = true.into(),
                    Some(Err(e)) => {
                        info["gpuWorks"] = false.into();
                        info["gpuProblem"] = e.into();
                    }
                    None => {}
                }
                println!("{info}");
                return;
            }
            "--ai-tools" => {
                let rest: Vec<String> = args.collect();
                std::process::exit(addon_command(&rest));
            }
            "--models" => {
                let rest: Vec<String> = args.collect();
                std::process::exit(models_command(&rest));
            }
            // What the Mac Finder extension needs to build its menu.
            "--menu-catalog" => {
                use rcc_engine::catalog::{all_exts, compress_target, targets_for_ext, targets_for_kind, KINDS};
                let list = |ts: Vec<rcc_engine::catalog::Target>| {
                    ts.iter().map(|t| serde_json::json!({ "id": t.id, "label": t.label })).collect::<Vec<_>>()
                };
                let mut exts = serde_json::Map::new();
                for (ext, kind) in all_exts() {
                    exts.insert(
                        ext.to_string(),
                        serde_json::json!({ "kind": kind, "targets": list(targets_for_ext(ext)), "compress": compress_target(ext).is_some() }),
                    );
                }
                let mut kinds = serde_json::Map::new();
                for kind in KINDS {
                    let key = serde_json::to_value(kind).unwrap().as_str().unwrap_or_default().to_string();
                    kinds.insert(key, serde_json::json!(list(targets_for_kind(kind))));
                }
                // Image tools: the same list for every picture type.
                // Every tool, marked when it belongs to the AI add-on; the
                // Finder menu leaves those out until the add-on is there.
                let tool = |t: &rcc_engine::catalog::ToolAction| {
                    serde_json::json!({
                        "id": t.id, "label": t.label, "flat": t.flat, "opensApp": t.opens_app, "ai": t.needs_ai(),
                        "group": rcc_engine::catalog::tool_group_label(t.group),
                    })
                };
                let tools: Vec<serde_json::Value> = rcc_engine::catalog::tool_actions().iter().map(tool).collect();
                let add_ai = tool(&rcc_engine::catalog::ADD_AI_TOOLS);
                let tool_exts: Vec<&str> = all_exts().into_iter().map(|(e, _)| e).filter(|e| rcc_engine::catalog::tools_ext(e)).collect();
                println!("{}", serde_json::json!({ "exts": exts, "kinds": kinds, "tools": tools, "addAi": add_ai, "toolExts": tool_exts }));
                return;
            }
            // The Microsoft Store package's AppxManifest.xml (scripts\make_store.ps1).
            "--store-manifest" => {
                println!("{}", store_manifest());
                return;
            }
            "--catalog" => {
                let mut map = serde_json::Map::new();
                for (ext, kind) in rcc_engine::catalog::all_exts() {
                    let targets: Vec<&str> = rcc_engine::catalog::targets_for_ext(ext).iter().map(|t| t.id).collect();
                    map.insert(
                        ext.to_string(),
                        serde_json::json!({ "kind": kind, "targets": targets, "compress": rcc_engine::catalog::compress_target(ext) }),
                    );
                }
                println!("{}", serde_json::Value::Object(map));
                return;
            }
            _ => files.push(PathBuf::from(a)),
        }
    }
    let cancel = AtomicBool::new(false);
    // `--plan` on its own asks about Automatic Restoration.
    if plan_only && opts.tool.is_none() {
        opts.tool = ToolOptions::from_action("restore");
    }
    if let Some(t) = opts.tool.clone() {
        if plan_only && t.tool == rcc_engine::tools::Tool::Upscale {
            // How long Best or Balanced would take here.
            println!("{}", serde_json::to_string(&rcc_engine::tools::upscale::seedvr_estimate(&t, &files)).unwrap_or_default());
            return;
        }
        if plan_only {
            for f in &files {
                match rcc_engine::tools::restore::plan_file(f, &t) {
                    Ok(p) => println!(
                        "{}",
                        serde_json::json!({
                            "file": f, "stages": p.stages.iter().map(|s| format!("{s:?}")).collect::<Vec<_>>(), "models": p.models(),
                            "monochrome": p.analysis.monochrome, "noise": p.analysis.noise, "blur": p.analysis.blur,
                        })
                    ),
                    Err(e) => println!("{}", serde_json::json!({ "file": f, "error": e.to_string() })),
                }
            }
            return;
        }
        if download {
            let ids = t.models_for(&files);
            let shown = std::sync::atomic::AtomicU64::new(u64::MAX);
            let res = rcc_engine::tools::install(&ids, &cancel, &|m, _have, done, total| {
                let pct = if total > 0 { done * 100 / total } else { 100 };
                if shown.swap(pct, std::sync::atomic::Ordering::Relaxed) != pct && !quiet {
                    println!("{}", serde_json::json!({ "type": "download", "model": m.id, "percent": pct }));
                }
            });
            if let Err(e) = res {
                eprintln!("{e:#}");
                std::process::exit(1);
            }
        }
    }
    let summary = run(&files, &opts, &cancel, &|e: Event| {
        if quiet {
            if !matches!(e, Event::ItemProgress { .. } | Event::ItemStart { .. } | Event::Started { .. }) {
                println!("{}", serde_json::to_string(&e).unwrap());
            }
        } else {
            println!("{}", serde_json::to_string(&e).unwrap());
        }
    });
    rcc_engine::office::finish_cleanup();
    std::process::exit(if summary.failed > 0 { 1 } else { 0 });
}

fn tool(opts: &mut Options) -> &mut ToolOptions {
    opts.tool.get_or_insert_with(ToolOptions::default)
}

/// `--ai-tools status | add [--folder DIR] | move DIR|default | use DIR | remove`
fn addon_command(args: &[String]) -> i32 {
    use rcc_engine::tools::addon;
    let done = |r: anyhow::Result<()>| match r {
        Ok(()) => {
            println!("{}", serde_json::to_string_pretty(&addon::status()).unwrap());
            0
        }
        Err(e) => {
            eprintln!("{e:#}");
            1
        }
    };
    match args.first().map(String::as_str) {
        Some("status") | None => {
            addon::heal();
            done(Ok(()))
        }
        Some("add") => {
            let folder = args.iter().position(|a| a == "--folder").and_then(|i| args.get(i + 1)).map(std::path::PathBuf::from);
            let cancel = AtomicBool::new(false);
            let shown = std::sync::atomic::AtomicU64::new(u64::MAX);
            done(addon::add(folder.as_deref(), &cancel, &|m, _have, got, total| {
                let pct = if total > 0 { got * 100 / total } else { 100 };
                if shown.swap(pct, std::sync::atomic::Ordering::Relaxed) != pct {
                    println!("{}", serde_json::json!({ "type": "download", "model": m.id, "percent": pct }));
                }
            }))
        }
        Some("move") => match args.get(1).map(String::as_str) {
            Some("default") => done(addon::set_folder(None).map(|_| ())),
            Some(dir) => done(addon::set_folder(Some(std::path::Path::new(dir))).map(|_| ())),
            None => {
                eprintln!("Which folder?");
                2
            }
        },
        Some("use") => match args.get(1) {
            Some(dir) => done(addon::use_folder(std::path::Path::new(dir))),
            None => {
                eprintln!("Which folder?");
                2
            }
        },
        Some("remove") => done(addon::remove()),
        Some(other) => {
            eprintln!("Unknown AI tools command {other}");
            2
        }
    }
}

/// `--models list | install ID...|all | remove ID... | import FOLDER`
fn models_command(args: &[String]) -> i32 {
    use rcc_engine::tools::models;
    let cancel = AtomicBool::new(false);
    match args.first().map(String::as_str) {
        Some("list") | None => {
            println!("{}", serde_json::to_string_pretty(&models::status()).unwrap());
            0
        }
        Some("install") => {
            let all: Vec<&str> = models::manifest().models.iter().map(|m| m.id.as_str()).collect();
            let ids: Vec<&str> = if args.get(1).map(String::as_str) == Some("all") { all } else { args[1..].iter().map(String::as_str).collect() };
            if let Some(bad) = ids.iter().find(|id| models::model(id).is_err()) {
                eprintln!("Unknown model {bad}");
                return 2;
            }
            let shown = std::sync::atomic::AtomicU64::new(u64::MAX);
            let res = rcc_engine::tools::install(&ids, &cancel, &|m, _have, done, total| {
                let pct = if total > 0 { done * 100 / total } else { 100 };
                if shown.swap(pct, std::sync::atomic::Ordering::Relaxed) != pct {
                    println!("{}", serde_json::json!({ "type": "download", "model": m.id, "percent": pct }));
                }
            });
            match res {
                Ok(()) => 0,
                Err(e) => {
                    eprintln!("{e:#}");
                    1
                }
            }
        }
        Some("remove") => {
            let mut code = 0;
            for id in &args[1..] {
                if let Err(e) = models::remove(id) {
                    eprintln!("{e:#}");
                    code = 1;
                }
            }
            code
        }
        Some("import") => match args.get(1).map(|f| models::import_folder(std::path::Path::new(f))) {
            Some(Ok(added)) => {
                println!("{}", serde_json::json!({ "added": added }));
                0
            }
            Some(Err(e)) => {
                eprintln!("{e:#}");
                1
            }
            None => {
                eprintln!("Which folder?");
                2
            }
        },
        Some(other) => {
            eprintln!("Unknown models command {other}");
            2
        }
    }
}

/// The Store package is one package, and Windows 11 groups all of one
/// package's entries under its name: "RightClick Convert › Convert ›" and
/// "RightClick Convert › Compress ›". The identity comes from Partner Center.
fn store_manifest() -> String {
    use rcc_engine::catalog::{all_exts, compress_target, guid_string, shell_clsid, shell_compress_clsid, shell_tools_clsid, tools_ext, COMPRESS_KINDS, KINDS};
    let class = |clsid| format!("              <com:Class Id=\"{}\" Path=\"rcc_shell.dll\" ThreadingModel=\"STA\"/>\n", guid_string(clsid));
    let mut classes = String::new();
    for kind in std::iter::once(None).chain(KINDS.iter().map(|k| Some(*k))) {
        classes.push_str(&class(shell_clsid(kind)));
    }
    for kind in COMPRESS_KINDS {
        classes.push_str(&class(shell_compress_clsid(kind)));
    }
    classes.push_str(&class(shell_tools_clsid()));
    let mut types = String::new();
    for (ext, kind) in all_exts() {
        let mut verbs = format!("<desktop4:Verb Id=\"RCConvert\" Clsid=\"{}\"/>", guid_string(shell_clsid(Some(kind))));
        if compress_target(ext).is_some() && COMPRESS_KINDS.contains(&kind) {
            verbs.push_str(&format!("<desktop4:Verb Id=\"RCCompress\" Clsid=\"{}\"/>", guid_string(shell_compress_clsid(kind))));
        }
        if tools_ext(ext) {
            verbs.push_str(&format!("<desktop4:Verb Id=\"RCTools\" Clsid=\"{}\"/>", guid_string(shell_tools_clsid())));
        }
        types.push_str(&format!("            <desktop4:ItemType Type=\".{ext}\">{verbs}</desktop4:ItemType>\n"));
    }
    types.push_str(&format!(
        "            <desktop5:ItemType Type=\"Directory\"><desktop5:Verb Id=\"RCConvert\" Clsid=\"{}\"/></desktop5:ItemType>\n",
        guid_string(shell_clsid(None))
    ));
    let version = format!("{}.0", env!("CARGO_PKG_VERSION"));
    format!(
        r#"<?xml version="1.0" encoding="utf-8"?>
<Package
  xmlns="http://schemas.microsoft.com/appx/manifest/foundation/windows10"
  xmlns:uap="http://schemas.microsoft.com/appx/manifest/uap/windows10"
  xmlns:rescap="http://schemas.microsoft.com/appx/manifest/foundation/windows10/restrictedcapabilities"
  xmlns:desktop4="http://schemas.microsoft.com/appx/manifest/desktop/windows10/4"
  xmlns:desktop5="http://schemas.microsoft.com/appx/manifest/desktop/windows10/5"
  xmlns:com="http://schemas.microsoft.com/appx/manifest/com/windows10"
  IgnorableNamespaces="uap rescap desktop4 desktop5 com">
  <Identity Name="HoltDesignCo.RightClickConvert" Publisher="CN=BEC75BEB-85F7-44ED-92AF-A20E29B8966B" Version="{version}" ProcessorArchitecture="x64"/>
  <Properties>
    <DisplayName>RightClick Convert</DisplayName>
    <PublisherDisplayName>Holt Design Co.</PublisherDisplayName>
    <Logo>Assets\StoreLogo.png</Logo>
  </Properties>
  <Resources>
    <Resource Language="en-us"/>
  </Resources>
  <Dependencies>
    <TargetDeviceFamily Name="Windows.Desktop" MinVersion="10.0.19041.0" MaxVersionTested="10.0.26100.0"/>
  </Dependencies>
  <Capabilities>
    <rescap:Capability Name="runFullTrust"/>
  </Capabilities>
  <Applications>
    <Application Id="RightClickConvert" Executable="rightclick-convert.exe" EntryPoint="Windows.FullTrustApplication">
      <uap:VisualElements DisplayName="RightClick Convert" Description="Convert, compress, upscale and restore photos, and convert video, audio and PDFs, from the right-click menu."
        BackgroundColor="transparent" Square150x150Logo="Assets\Square150x150Logo.png" Square44x44Logo="Assets\Square44x44Logo.png">
        <uap:DefaultTile Wide310x150Logo="Assets\Wide310x150Logo.png"/>
      </uap:VisualElements>
      <Extensions>
        <desktop4:Extension Category="windows.fileExplorerContextMenus">
          <desktop4:FileExplorerContextMenus>
{types}          </desktop4:FileExplorerContextMenus>
        </desktop4:Extension>
        <com:Extension Category="windows.comServer">
          <com:ComServer>
            <com:SurrogateServer DisplayName="RightClick Convert right-click menu">
{classes}            </com:SurrogateServer>
          </com:ComServer>
        </com:Extension>
      </Extensions>
    </Application>
  </Applications>
</Package>
"#
    )
}
