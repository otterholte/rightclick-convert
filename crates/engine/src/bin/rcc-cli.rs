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
