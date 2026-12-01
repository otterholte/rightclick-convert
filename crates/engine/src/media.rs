//! Audio and video, through the bundled FFmpeg.

use crate::catalog::{canonical, compress_target, ext_of};
use crate::image_conv::Converted;
use crate::util::{ffmpeg_path, file_size, output_path, quiet_command, temp_sibling, unique_path};
use crate::{Level, Options};
use anyhow::{anyhow, bail, Context, Result};
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;

pub const VIDEO_OUT: &[&str] = &["mp4", "mov", "mkv", "webm", "gif"];
pub const AUDIO_OUT: &[&str] = &["mp3", "m4a", "wav", "flac", "ogg", "opus", "aac"];

#[derive(Debug, Default, Clone)]
pub struct Probe {
    pub duration: Option<f64>,
    pub vcodec: Option<String>,
    pub acodec: Option<String>,
    pub sample_rate: Option<u32>,
    pub hi_res_audio: bool,
}

fn parse_clock(s: &str) -> Option<f64> {
    let mut parts = s.trim().split(':');
    let h: f64 = parts.next()?.parse().ok()?;
    let m: f64 = parts.next()?.parse().ok()?;
    let sec: f64 = parts.next()?.parse().ok()?;
    Some(h * 3600.0 + m * 60.0 + sec)
}

/// Read what is inside a media file (codecs, length) without decoding it.
pub fn probe(path: &Path) -> Result<Probe> {
    let out = quiet_command(ffmpeg_path()?)
        .args(["-hide_banner", "-nostdin", "-i"])
        .arg(path)
        .output()
        .context("FFmpeg could not start")?;
    let text = String::from_utf8_lossy(&out.stderr);
    let mut p = Probe::default();
    for line in text.lines() {
        let l = line.trim();
        if let Some(rest) = l.strip_prefix("Duration:") {
            p.duration = rest.split(',').next().and_then(parse_clock);
        } else if l.starts_with("Stream #") {
            if let Some(i) = l.find("Video: ") {
                if !l.contains("attached pic") && p.vcodec.is_none() {
                    p.vcodec = l[i + 7..].split([' ', ',']).next().map(str::to_string);
                }
            } else if let Some(i) = l.find("Audio: ") {
                if p.acodec.is_none() {
                    let rest = &l[i + 7..];
                    p.acodec = rest.split([' ', ',']).next().map(str::to_string);
                    p.sample_rate = rest
                        .split(',')
                        .find_map(|f| f.trim().strip_suffix(" Hz").and_then(|n| n.parse().ok()));
                    p.hi_res_audio = rest.contains("(24 bit)") || rest.contains("s32") || rest.contains("flt");
                }
            }
        }
    }
    if p.vcodec.is_none() && p.acodec.is_none() {
        let last = text.lines().last().unwrap_or("").trim();
        bail!("This file could not be read as audio or video ({last})");
    }
    Ok(p)
}

/// Run FFmpeg to completion, reporting progress and honouring cancel.
fn run_ffmpeg(
    args: &[std::ffi::OsString],
    duration: Option<f64>,
    cancel: &AtomicBool,
    progress: &(dyn Fn(f32) + Sync),
) -> Result<()> {
    let mut child = quiet_command(ffmpeg_path()?)
        .args(["-hide_banner", "-nostdin", "-y", "-v", "error", "-progress", "pipe:1", "-nostats"])
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .context("FFmpeg could not start")?;

    let mut stderr = child.stderr.take().unwrap();
    let err_thread = std::thread::spawn(move || {
        let mut s = String::new();
        let _ = stderr.read_to_string(&mut s);
        s
    });

    let stdout = child.stdout.take().unwrap();
    let mut cancelled = false;
    for line in BufReader::new(stdout).lines() {
        let Ok(line) = line else { break };
        if cancel.load(Ordering::Relaxed) {
            cancelled = true;
            let _ = child.kill();
            break;
        }
        if let (Some(us), Some(total)) = (line.strip_prefix("out_time_us="), duration) {
            if let Ok(us) = us.trim().parse::<f64>() {
                if total > 0.0 {
                    progress(((us / 1_000_000.0) / total).clamp(0.0, 0.99) as f32);
                }
            }
        }
    }
    let status = child.wait()?;
    let errors = err_thread.join().unwrap_or_default();
    if cancelled || cancel.load(Ordering::Relaxed) {
        bail!("Cancelled");
    }
    if !status.success() {
        let last = errors
            .lines()
            .rev()
            .find(|l| !l.trim().is_empty())
            .unwrap_or("FFmpeg failed")
            .trim()
            .to_string();
        bail!("{}", friendly(&last));
    }
    Ok(())
}

fn friendly(msg: &str) -> String {
    let m = msg.to_ascii_lowercase();
    if m.contains("no such file") {
        "The file could not be found. Was it moved or deleted?".into()
    } else if m.contains("permission denied") {
        "Windows would not let Morph write here. Try another folder.".into()
    } else if m.contains("invalid data found") {
        "This file is damaged or not really the format its name says".into()
    } else if m.contains("no space left") {
        "The disk is full".into()
    } else if m.contains("does not contain any stream") || m.contains("matches no streams") {
        "There is nothing in this file to convert".into()
    } else {
        msg.to_string()
    }
}

/// Is an NVIDIA hardware H.264 encoder usable? Tested once with a real
/// (tiny) encode, then remembered for a week.
pub fn nvenc_available() -> bool {
    static CACHE: OnceLock<bool> = OnceLock::new();
    *CACHE.get_or_init(|| {
        let marker = std::env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir)
            .join("Morph")
            .join("gpu-check.txt");
        if let Ok(meta) = std::fs::metadata(&marker) {
            let fresh = meta
                .modified()
                .ok()
                .and_then(|t| t.elapsed().ok())
                .map(|d| d.as_secs() < 7 * 24 * 3600)
                .unwrap_or(false);
            if fresh {
                if let Ok(s) = std::fs::read_to_string(&marker) {
                    return s.trim() == "nvenc";
                }
            }
        }
        let ok = ffmpeg_path()
            .ok()
            .and_then(|ff| {
                quiet_command(ff)
                    .args([
                        "-v", "error", "-nostdin", "-f", "lavfi", "-i",
                        "color=c=black:s=320x240:d=0.2:r=30", "-c:v", "h264_nvenc", "-f", "null", "-",
                    ])
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status()
                    .ok()
            })
            .map(|s| s.success())
            .unwrap_or(false);
        if let Some(dir) = marker.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(&marker, if ok { "nvenc" } else { "none" });
        ok
    })
}

fn os(args: &[&str]) -> Vec<std::ffi::OsString> {
    args.iter().map(|s| s.into()).collect()
}

fn audio_codec_args(target: &str, level: Level, probe: &Probe) -> Result<Vec<String>> {
    let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
    Ok(match target {
        "mp3" => s(&["-c:a", "libmp3lame", "-b:a", level.pick("256k", "192k", "128k", "96k"), "-id3v2_version", "3"]),
        "m4a" | "aac" => s(&["-c:a", "aac", "-b:a", level.pick("256k", "192k", "128k", "96k")]),
        "ogg" => s(&["-c:a", "libvorbis", "-q:a", level.pick("7", "5", "4", "2")]),
        "opus" => s(&["-c:a", "libopus", "-b:a", level.pick("192k", "128k", "96k", "64k")]),
        "flac" => s(&["-c:a", "flac", "-compression_level", level.pick("5", "5", "8", "12")]),
        "wav" => s(&["-c:a", if probe.hi_res_audio { "pcm_s24le" } else { "pcm_s16le" }]),
        other => bail!("Audio cannot be converted to {other}"),
    })
}

fn video_codec_args(level: Level, use_gpu: bool) -> Vec<String> {
    let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
    if use_gpu {
        s(&[
            "-c:v", "h264_nvenc", "-preset", "p5", "-tune", "hq", "-rc", "vbr", "-cq",
            level.pick("21", "24", "28", "32"), "-b:v", "0", "-pix_fmt", "yuv420p",
        ])
    } else {
        s(&[
            "-c:v", "libx264", "-preset", level.pick("veryfast", "veryfast", "faster", "medium"), "-crf",
            level.pick("20", "23", "26", "29"), "-pix_fmt", "yuv420p",
        ])
    }
}

fn scale_filter(max_h: Option<u32>) -> String {
    match max_h {
        // Keep the shape, never enlarge, and keep both sides even (H.264 needs that).
        Some(h) => format!("scale=-2:'min({h},trunc(ih/2)*2)'"),
        None => "scale=trunc(iw/2)*2:trunc(ih/2)*2".to_string(),
    }
}

/// Convert one audio or video file (or animated GIF) with FFmpeg.
pub fn convert(
    input: &Path,
    target: &str,
    opts: &Options,
    cancel: &AtomicBool,
    progress: &(dyn Fn(f32) + Sync),
) -> Result<Converted> {
    let src_ext = ext_of(input);
    let probe = probe(input)?;
    let level = opts.compress;
    let same_format = canonical(&src_ext) == canonical(target);
    let squeezing = opts.keeps_format() || (same_format && level != Level::Off);
    // "Compress" with no level chosen still has to compress.
    let level = if opts.keeps_format() && level == Level::Off { Level::Balanced } else { level };
    let suffix = if squeezing || (same_format && src_ext == target) { "-compressed" } else { "" };

    let out = output_path(input, opts.out_dir.as_deref(), suffix, target);
    let tmp = temp_sibling(&out);
    let finish = |res: Result<()>| -> Result<Converted> {
        match res {
            Ok(()) => {
                if squeezing && file_size(&tmp) >= file_size(input) {
                    let _ = std::fs::remove_file(&tmp);
                    return Ok(Converted { output: None, note: Some("Already as small as it gets".into()) });
                }
                std::fs::rename(&tmp, &out).map_err(|e| anyhow!("Could not save the result: {e}"))?;
                Ok(Converted { output: Some(out.clone()), note: None })
            }
            Err(e) => {
                let _ = std::fs::remove_file(&tmp);
                Err(e)
            }
        }
    };

    let mut input_args: Vec<std::ffi::OsString> = vec!["-i".into(), input.into()];

    // ---- audio out (from audio, or the soundtrack of a video)
    if AUDIO_OUT.contains(&target) {
        if probe.acodec.is_none() {
            bail!("This video has no sound to save");
        }
        let mut a = input_args.clone();
        a.extend(os(&["-vn", "-map", "0:a:0", "-map_metadata", "0"]));
        if opts.normalize {
            let rate = probe.sample_rate.unwrap_or(48000).min(48000).to_string();
            a.extend(os(&["-af", "loudnorm=I=-16:TP=-1.5:LRA=11", "-ar", &rate]));
        }
        a.extend(audio_codec_args(target, level, &probe)?.into_iter().map(Into::into));
        a.push(tmp.clone().into());
        return finish(run_ffmpeg(&a, probe.duration, cancel, progress));
    }

    if probe.vcodec.is_none() {
        bail!("There is no picture in this file to convert");
    }

    match target {
        "gif" => {
            let (w, fps) = level.pick((640, 15), (540, 12), (480, 10), (360, 8));
            let w = opts.max_dim.unwrap_or(w);
            let vf = format!(
                "fps={fps},scale='min({w},iw)':-1:flags=lanczos,split[a][b];[a]palettegen=stats_mode=diff[p];[b][p]paletteuse=dither=bayer:bayer_scale=5:diff_mode=rectangle"
            );
            input_args.extend(os(&["-an", "-filter_complex", &vf, "-loop", "0"]));
            input_args.push(tmp.clone().into());
            finish(run_ffmpeg(&input_args, probe.duration, cancel, progress))
        }
        "webp" => {
            // Animated GIF -> animated WebP.
            let q = crate::image_conv::webp_quality(level).to_string();
            input_args.extend(os(&["-an", "-c:v", "libwebp_anim", "-lossless", "0", "-q:v", &q, "-loop", "0"]));
            input_args.push(tmp.clone().into());
            finish(run_ffmpeg(&input_args, probe.duration, cancel, progress))
        }
        "webm" => {
            let v = probe.vcodec.as_deref().unwrap_or("");
            let a = probe.acodec.as_deref();
            let copyable = matches!(v, "vp9" | "vp8" | "av1") && matches!(a, None | Some("opus") | Some("vorbis"));
            if copyable && level == Level::Off && opts.max_dim.is_none() && !same_format {
                let mut c = input_args.clone();
                c.extend(os(&["-map", "0:v:0", "-map", "0:a:0?", "-c", "copy"]));
                c.push(tmp.clone().into());
                if run_ffmpeg(&c, probe.duration, cancel, progress).is_ok() {
                    return finish(Ok(()));
                }
            }
            let crf = level.pick("31", "34", "37", "41");
            let mut a = input_args.clone();
            a.extend(os(&[
                "-map", "0:v:0", "-map", "0:a:0?", "-vf", &scale_filter(opts.max_dim), "-c:v", "libvpx-vp9", "-crf", crf,
                "-b:v", "0", "-row-mt", "1", "-tile-columns", "2", "-threads", "16", "-deadline", "realtime", "-cpu-used",
                level.pick("6", "6", "5", "4"), "-pix_fmt", "yuv420p", "-c:a",
                "libopus", "-b:a", level.pick("160k", "128k", "96k", "64k"),
            ]));
            a.push(tmp.clone().into());
            finish(run_ffmpeg(&a, probe.duration, cancel, progress))
        }
        "mp4" | "mov" | "mkv" => {
            let v = probe.vcodec.as_deref().unwrap_or("");
            let a = probe.acodec.as_deref();
            // Same codecs, different box: copy the streams across. Instant and lossless.
            let copyable = v == "h264" && (matches!(a, None | Some("aac") | Some("mp3")) || target == "mkv");
            if copyable && level == Level::Off && opts.max_dim.is_none() && !same_format {
                let mut c = input_args.clone();
                c.extend(os(&["-map", "0:v:0", "-map", "0:a:0?", "-c", "copy"]));
                if target != "mkv" {
                    c.extend(os(&["-movflags", "+faststart"]));
                }
                c.push(tmp.clone().into());
                if run_ffmpeg(&c, probe.duration, cancel, progress).is_ok() {
                    return finish(Ok(()));
                }
                let _ = std::fs::remove_file(&tmp);
                if cancel.load(Ordering::Relaxed) {
                    bail!("Cancelled");
                }
            }
            let build = |gpu: bool| {
                let mut x = input_args.clone();
                x.extend(os(&["-map", "0:v:0", "-map", "0:a:0?", "-vf", &scale_filter(opts.max_dim)]));
                x.extend(video_codec_args(level, gpu).into_iter().map(Into::into));
                x.extend(os(&["-c:a", "aac", "-b:a", level.pick("192k", "160k", "128k", "96k")]));
                if target != "mkv" {
                    x.extend(os(&["-movflags", "+faststart"]));
                }
                x.push(tmp.clone().into());
                x
            };
            if opts.gpu && nvenc_available() {
                match run_ffmpeg(&build(true), probe.duration, cancel, progress) {
                    Ok(()) => return finish(Ok(())),
                    Err(_) if !cancel.load(Ordering::Relaxed) => {
                        // Hardware said no (odd pixel format, busy GPU): the
                        // software encoder always works.
                        let _ = std::fs::remove_file(&tmp);
                    }
                    Err(e) => return finish(Err(e)),
                }
            }
            finish(run_ffmpeg(&build(false), probe.duration, cancel, progress))
        }
        other => bail!("Video cannot be converted to {other}"),
    }
}

/// Join audio files end to end into one.
pub fn combine_audio(
    inputs: &[PathBuf],
    target: &str,
    opts: &Options,
    cancel: &AtomicBool,
    progress: &(dyn Fn(f32) + Sync),
) -> Result<PathBuf> {
    if inputs.len() < 2 {
        bail!("Pick at least two audio files to combine");
    }
    let mut total = 0.0;
    let mut first = Probe::default();
    for (i, p) in inputs.iter().enumerate() {
        let pr = probe(p)?;
        if pr.acodec.is_none() {
            bail!("{} has no sound", p.file_name().unwrap_or_default().to_string_lossy());
        }
        total += pr.duration.unwrap_or(0.0);
        if i == 0 {
            first = pr;
        }
    }
    let target = if target.is_empty() || target == "same" {
        compress_target(&ext_of(&inputs[0])).unwrap_or("mp3")
    } else {
        target
    };
    let dir = opts
        .out_dir
        .clone()
        .or_else(|| inputs[0].parent().map(Path::to_path_buf))
        .unwrap_or_default();
    let out = unique_path(&dir, &format!("{} combined", crate::util::stem_of(&inputs[0])), target);
    let tmp = temp_sibling(&out);

    let mut a: Vec<std::ffi::OsString> = Vec::new();
    let mut graph = String::new();
    for (i, p) in inputs.iter().enumerate() {
        a.push("-i".into());
        a.push(p.into());
        graph.push_str(&format!("[{i}:a:0]"));
    }
    graph.push_str(&format!("concat=n={}:v=0:a=1", inputs.len()));
    if opts.normalize {
        graph.push_str(",loudnorm=I=-16:TP=-1.5:LRA=11");
    }
    graph.push_str("[out]");
    a.extend(os(&["-filter_complex", &graph, "-map", "[out]"]));
    if opts.normalize {
        let rate = first.sample_rate.unwrap_or(48000).min(48000).to_string();
        a.extend(os(&["-ar", &rate]));
    }
    a.extend(audio_codec_args(target, opts.compress, &first)?.into_iter().map(Into::into));
    a.push(tmp.clone().into());
    match run_ffmpeg(&a, Some(total), cancel, progress) {
        Ok(()) => {
            std::fs::rename(&tmp, &out).map_err(|e| anyhow!("Could not save the result: {e}"))?;
            Ok(out)
        }
        Err(e) => {
            let _ = std::fs::remove_file(&tmp);
            Err(e)
        }
    }
}
