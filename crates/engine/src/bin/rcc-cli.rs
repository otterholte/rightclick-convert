//! Tiny command-line front end for the engine, used by the test suite.
//!   rcc-cli --to webp [--compress balanced] [--max 1920] [--merge]
//!             [--normalize] [--no-gpu] [--out DIR] FILES...

use rcc_engine::run::{run, Event};
use rcc_engine::{Level, Options};
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;

fn main() {
    let mut opts = Options::default();
    let mut files: Vec<PathBuf> = Vec::new();
    let mut quiet = false;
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
                println!("{}", serde_json::json!({ "exts": exts, "kinds": kinds }));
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

/// The Store package is one package, and Windows 11 groups all of one
/// package's entries under its name: "RightClick Convert › Convert ›" and
/// "RightClick Convert › Compress ›". The identity comes from Partner Center.
fn store_manifest() -> String {
    use rcc_engine::catalog::{all_exts, compress_target, guid_string, shell_clsid, shell_compress_clsid, COMPRESS_KINDS, KINDS};
    let class = |clsid| format!("              <com:Class Id=\"{}\" Path=\"rcc_shell.dll\" ThreadingModel=\"STA\"/>\n", guid_string(clsid));
    let mut classes = String::new();
    for kind in std::iter::once(None).chain(KINDS.iter().map(|k| Some(*k))) {
        classes.push_str(&class(shell_clsid(kind)));
    }
    for kind in COMPRESS_KINDS {
        classes.push_str(&class(shell_compress_clsid(kind)));
    }
    let mut types = String::new();
    for (ext, kind) in all_exts() {
        let mut verbs = format!("<desktop4:Verb Id=\"RCConvert\" Clsid=\"{}\"/>", guid_string(shell_clsid(Some(kind))));
        if compress_target(ext).is_some() && COMPRESS_KINDS.contains(&kind) {
            verbs.push_str(&format!("<desktop4:Verb Id=\"RCCompress\" Clsid=\"{}\"/>", guid_string(shell_compress_clsid(kind))));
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
      <uap:VisualElements DisplayName="RightClick Convert" Description="Convert and compress photos, video, audio and PDFs from the right-click menu."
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
