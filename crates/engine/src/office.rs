//! Office documents, converted by the copy of Microsoft Office on this PC.
//! One hidden Word / Excel / PowerPoint is started per batch and reused for
//! every file in it.

use crate::util::quiet_command;
use crate::Level;
use anyhow::{anyhow, bail, Result};
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum App {
    Word,
    Excel,
    PowerPoint,
}

impl App {
    fn prog_id(self) -> &'static str {
        match self {
            App::Word => "Word.Application",
            App::Excel => "Excel.Application",
            App::PowerPoint => "PowerPoint.Application",
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            App::Word => "Microsoft Word",
            App::Excel => "Microsoft Excel",
            App::PowerPoint => "Microsoft PowerPoint",
        }
    }
    fn key(self) -> &'static str {
        match self {
            App::Word => "word",
            App::Excel => "excel",
            App::PowerPoint => "powerpoint",
        }
    }
}

#[cfg(not(windows))]
pub fn installed(_app: App) -> bool {
    false
}

#[cfg(windows)]
pub fn installed(app: App) -> bool {
    use winreg::enums::HKEY_CLASSES_ROOT;
    winreg::RegKey::predef(HKEY_CLASSES_ROOT)
        .open_subkey(format!("{}\\CLSID", app.prog_id()))
        .is_ok()
}

pub struct Item {
    pub index: usize,
    pub input: PathBuf,
    /// A file, or a folder for one-image-per-slide exports.
    pub output: PathBuf,
    pub format: String,
}

const SCRIPT: &str = r#"
$ErrorActionPreference = 'Stop'
$parsed = ConvertFrom-Json (Get-Content -LiteralPath $env:RCC_JOB -Raw -Encoding UTF8)
$jobs = @($parsed | ForEach-Object { $_ })
$small = $env:RCC_SMALL -eq '1'
$kind = $env:RCC_APP
$m = [Type]::Missing
$out = [Console]::Out
function Say($s) { $out.WriteLine($s); $out.Flush() }
$app = $null
$exe = @{ word = 'WINWORD'; excel = 'EXCEL'; powerpoint = 'POWERPNT' }[$kind]
$before = @(Get-Process $exe -ErrorAction SilentlyContinue | ForEach-Object Id)
try {
  if ($kind -eq 'word') {
    $app = New-Object -ComObject Word.Application
    $app.Visible = $false; $app.DisplayAlerts = 0
    try { $app.AutomationSecurity = 3 } catch {}
  } elseif ($kind -eq 'excel') {
    $app = New-Object -ComObject Excel.Application
    $app.Visible = $false; $app.DisplayAlerts = $false
    try { $app.AutomationSecurity = 3 } catch {}
  } else {
    $app = New-Object -ComObject PowerPoint.Application
    try { $app.DisplayAlerts = 1 } catch {}
  }
  # Tell RightClick Convert which hidden process is ours, so it can stop exactly that one
  # (and never a window the user has open) if it stops responding.
  foreach ($p in @(Get-Process $exe -ErrorAction SilentlyContinue | Where-Object { $before -notcontains $_.Id })) { Say "PID|$($p.Id)" }
  for ($i = 0; $i -lt $jobs.Count; $i++) {
    if (Test-Path -LiteralPath $env:RCC_CANCEL) { break }
    $j = $jobs[$i]
    Say "START|$($j.index)"
    try {
      if ($kind -eq 'word') {
        # A dummy password makes protected files fail fast instead of prompting.
        # PDFs are pre-checked by RightClick Convert, and the dummy makes Word crawl on them.
        if ($j.input -like '*.pdf') { $doc = $app.Documents.Open($j.input, $false, $true, $false) }
        else { $doc = $app.Documents.Open($j.input, $false, $true, $false, 'rcc-no-password') }
        try {
          switch ($j.format) {
            'pdf'  { $doc.ExportAsFixedFormat($j.output, 17, $false, $(if ($small) { 1 } else { 0 })) }
            'docx' { $doc.SaveAs2($j.output, 16) }
            'rtf'  { $doc.SaveAs2($j.output, 6) }
            'html' { $doc.WebOptions.Encoding = 65001; $doc.SaveAs2($j.output, 10) }
            'txt'  {
              $t = $doc.Content.Text
              $t = $t -replace "`r`n", "`n" -replace "`r", "`n" -replace [string][char]11, "`n" -replace [string][char]7, "`t" -replace [string][char]12, "`n"
              [IO.File]::WriteAllText($j.output, ($t -replace "`n", "`r`n"), (New-Object Text.UTF8Encoding $false))
            }
            default { throw "Word cannot save as $($j.format)" }
          }
        } finally { $doc.Close($false) }
      } elseif ($kind -eq 'excel') {
        $wb = $app.Workbooks.Open($j.input, 0, $true, $m, 'rcc-no-password')
        try {
          switch ($j.format) {
            'pdf'  { $wb.ExportAsFixedFormat(0, $j.output, $(if ($small) { 1 } else { 0 })) }
            'xlsx' { $wb.SaveAs($j.output, 51) }
            'csv'  { $wb.SaveAs($j.output, 62) }
            default { throw "Excel cannot save as $($j.format)" }
          }
        } finally { $wb.Close($false) }
      } else {
        $p = $app.Presentations.Open($j.input, -1, 0, 0)
        try {
          if ($j.format -eq 'pdf') { $p.SaveAs($j.output, 32) }
          else {
            $null = New-Item -ItemType Directory -Force -Path $j.output
            $w = if ($small) { 1280 } else { 1920 }
            $h = [int]($w * $p.PageSetup.SlideHeight / $p.PageSetup.SlideWidth)
            $n = $p.Slides.Count; $digits = [Math]::Max(2, "$n".Length)
            $stem = [IO.Path]::GetFileName($j.output) -replace ' slides( \(\d+\))?$', ''
            $filter = if ($j.format -eq 'jpg') { 'JPG' } else { 'PNG' }
            foreach ($s in $p.Slides) {
              $name = "{0}-{1}.{2}" -f $stem, "$($s.SlideIndex)".PadLeft($digits, '0'), $j.format
              $s.Export((Join-Path $j.output $name), $filter, $w, $h)
            }
          }
        } finally { $p.Close() }
      }
      Say "OK|$($j.index)"
    } catch {
      $msg = "$($_.Exception.Message)" -replace "[\r\n]+", ' '
      Say "ERR|$($j.index)|$msg"
    }
  }
} catch {
  $msg = "$($_.Exception.Message)" -replace "[\r\n]+", ' '
  Say "FATAL|$msg"
} finally {
  if ($app) {
    try {
      # PowerPoint is one shared instance: never close the user's own session.
      if ($kind -ne 'powerpoint' -or $app.Presentations.Count -eq 0) { $app.Quit() }
    } catch {}
    try { [void][Runtime.InteropServices.Marshal]::FinalReleaseComObject($app) } catch {}
  }
  [GC]::Collect(); [GC]::WaitForPendingFinalizers()
}
"#;

/// PowerShell's -EncodedCommand wants base64 of UTF-16LE. Passing the script
/// this way sidesteps every command-line quoting problem.
fn encoded_script() -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let bytes: Vec<u8> = SCRIPT.encode_utf16().flat_map(|u| u.to_le_bytes()).collect();
    let mut out = String::with_capacity(bytes.len() * 4 / 3 + 4);
    for chunk in bytes.chunks(3) {
        let b = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
        out.push(T[(b[0] >> 2) as usize] as char);
        out.push(T[(((b[0] & 3) << 4) | (b[1] >> 4)) as usize] as char);
        out.push(if chunk.len() > 1 { T[(((b[1] & 15) << 2) | (b[2] >> 6)) as usize] as char } else { '=' });
        out.push(if chunk.len() > 2 { T[(b[2] & 63) as usize] as char } else { '=' });
    }
    out
}

fn friendly(app: App, msg: &str) -> String {
    let m = msg.to_ascii_lowercase();
    if m.contains("password") {
        "This file is password-protected. Remove the password first.".into()
    } else if m.contains("corrupt") || m.contains("cannot be opened") || m.contains("can't be opened") {
        format!("{} could not open this file. It may be damaged.", app.name())
    } else if msg.trim().is_empty() {
        format!("{} could not convert this file", app.name())
    } else {
        msg.trim().to_string()
    }
}

pub enum Update {
    Start(usize),
    Done(usize),
    Failed(usize, String),
}

/// Convert a batch with one Office app. Every item gets exactly one `Done`
/// or `Failed`.
pub fn run_batch(app: App, items: &[Item], level: Level, cancel: &AtomicBool, on: &(dyn Fn(Update) + Sync)) -> Result<()> {
    if items.is_empty() {
        return Ok(());
    }
    if !installed(app) {
        bail!("{} is needed for this conversion and is not installed", app.name());
    }
    let tmp = std::env::temp_dir();
    let stamp = format!("{}-{}", std::process::id(), items[0].index);
    let job_file = tmp.join(format!("rcc-office-{stamp}.json"));
    let cancel_file = tmp.join(format!("rcc-office-{stamp}.cancel"));
    let _ = std::fs::remove_file(&cancel_file);
    let jobs: Vec<serde_json::Value> = items
        .iter()
        .map(|i| {
            serde_json::json!({
                "index": i.index,
                "input": i.input.to_string_lossy(),
                "output": i.output.to_string_lossy(),
                "format": i.format,
            })
        })
        .collect();
    std::fs::write(&job_file, serde_json::to_vec(&jobs)?)?;

    let mut child = quiet_command("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-EncodedCommand", &encoded_script()])
        .env("RCC_JOB", &job_file)
        .env("RCC_CANCEL", &cancel_file)
        .env("RCC_APP", app.key())
        .env("RCC_SMALL", if matches!(level, Level::Balanced | Level::Max) { "1" } else { "0" })
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| anyhow!("Could not start {}: {e}", app.name()))?;

    let mut stderr = child.stderr.take().unwrap();
    let err_thread = std::thread::spawn(move || {
        let mut s = String::new();
        let _ = stderr.read_to_string(&mut s);
        s
    });

    // Read lines on a helper thread so a frozen Office app can be noticed.
    let (tx, rx) = std::sync::mpsc::channel::<String>();
    let stdout = child.stdout.take().unwrap();
    let reader = std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines() {
            let Ok(line) = line else { break };
            if tx.send(line).is_err() {
                break;
            }
        }
    });

    let mut settled = vec![false; items.len()];
    let pos = |index: usize| items.iter().position(|i| i.index == index);
    let mut fatal: Option<String> = None;
    let mut asked_cancel: Option<std::time::Instant> = None;
    let mut app_pids: Vec<u32> = Vec::new();
    let mut last_activity = std::time::Instant::now();
    let mut frozen = false;
    // Generous: a 300-page document can take a while, a hidden prompt takes forever.
    const STALL: std::time::Duration = std::time::Duration::from_secs(150);
    loop {
        let line = match rx.recv_timeout(std::time::Duration::from_millis(200)) {
            Ok(l) => l,
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                if cancel.load(Ordering::Relaxed) && asked_cancel.is_none() {
                    let _ = std::fs::write(&cancel_file, b"1");
                    asked_cancel = Some(std::time::Instant::now());
                }
                let cancel_overdue = asked_cancel.map(|t| t.elapsed().as_secs() >= 5).unwrap_or(false);
                if last_activity.elapsed() > STALL || cancel_overdue {
                    frozen = !cancel_overdue;
                    let _ = child.kill();
                    break;
                }
                continue;
            }
        };
        last_activity = std::time::Instant::now();
        let mut parts = line.trim().splitn(3, '|');
        match (parts.next(), parts.next().and_then(|s| s.parse::<usize>().ok())) {
            (Some("PID"), Some(pid)) => app_pids.push(pid as u32),
            (Some("START"), Some(i)) => on(Update::Start(i)),
            (Some("OK"), Some(i)) => {
                if let Some(p) = pos(i) {
                    settled[p] = true;
                }
                on(Update::Done(i));
            }
            (Some("ERR"), Some(i)) => {
                if let Some(p) = pos(i) {
                    settled[p] = true;
                }
                on(Update::Failed(i, friendly(app, parts.next().unwrap_or(""))));
            }
            (Some("FATAL"), _) => {
                fatal = Some(line.trim().trim_start_matches("FATAL|").to_string());
            }
            _ => {}
        }
        if settled.iter().all(|s| *s) {
            break;
        }
    }
    // Results are in. Closing the Office app takes a couple of seconds, and
    // nobody should wait for that: finish it off in the background.
    let pids = app_pids.clone();
    let cleanup = std::thread::spawn(move || {
        let _ = child.wait();
        let _ = reader.join();
        let _ = err_thread.join();
        let _ = std::fs::remove_file(&job_file);
        let _ = std::fs::remove_file(&cancel_file);
        // PowerPoint is one shared process the user may have joined meanwhile:
        // only end it when it is truly stuck.
        if app != App::PowerPoint || frozen {
            stop_leftovers(&pids);
        }
    });
    CLEANUPS.lock().unwrap().push(cleanup);
    let reason = if cancel.load(Ordering::Relaxed) {
        "Cancelled".to_string()
    } else if frozen {
        format!("{} stopped responding, so this file was skipped", app.name())
    } else if let Some(f) = fatal {
        format!("{} could not start ({})", app.name(), f)
    } else {
        format!("{} stopped unexpectedly", app.name())
    };
    for (p, done) in settled.iter().enumerate() {
        if !done {
            on(Update::Failed(items[p].index, reason.clone()));
        }
    }
    Ok(())
}

static CLEANUPS: std::sync::Mutex<Vec<std::thread::JoinHandle<()>>> = std::sync::Mutex::new(Vec::new());

/// Wait for hidden Office apps started by earlier jobs to be fully closed.
/// Call before the process exits.
pub fn finish_cleanup() {
    let handles: Vec<_> = std::mem::take(&mut *CLEANUPS.lock().unwrap());
    for h in handles {
        let _ = h.join();
    }
}

/// Give our hidden Office process a moment to exit by itself, then end it.
/// Only ever touches the process ids this job started.
fn stop_leftovers(pids: &[u32]) {
    if pids.is_empty() {
        return;
    }
    let alive = |pid: u32| -> bool {
        quiet_command("tasklist")
            .args(["/FI", &format!("PID eq {pid}"), "/NH", "/FO", "CSV"])
            .output()
            .map(|o| String::from_utf8_lossy(&o.stdout).contains(&format!("\"{pid}\"")))
            .unwrap_or(false)
    };
    for _ in 0..15 {
        if !pids.iter().any(|p| alive(*p)) {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(200));
    }
    for pid in pids {
        if alive(*pid) {
            let _ = quiet_command("taskkill").args(["/PID", &pid.to_string(), "/F"]).output();
        }
    }
}
/// Plain text straight out of a .docx, without starting Word.
pub fn docx_text(path: &Path) -> Result<String> {
    use quick_xml::events::Event;
    let file = std::fs::File::open(path).map_err(|e| crate::util::friendly_io(&e, path))?;
    let mut zip = zip::ZipArchive::new(std::io::BufReader::new(file))
        .map_err(|_| anyhow!("This is not a valid Word document"))?;
    let mut xml = String::new();
    zip.by_name("word/document.xml")
        .map_err(|_| anyhow!("This is not a valid Word document"))?
        .read_to_string(&mut xml)?;
    let mut reader = quick_xml::Reader::from_str(&xml);
    let mut out = String::new();
    let mut in_text = false;
    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => {
                if e.name().as_ref() == "w:t" {
                    in_text = true;
                }
            }
            Ok(Event::Empty(e)) => match e.name().as_ref() {
                "w:tab" => out.push('\t'),
                "w:br" | "w:cr" => out.push('\n'),
                _ => {}
            },
            Ok(Event::Text(t)) if in_text => {
                out.push_str(&t.xml10_content());
            }
            Ok(Event::GeneralRef(r)) if in_text => {
                let name: String = AsRef::<str>::as_ref(&r).to_string();
                match name.as_str() {
                    "amp" => out.push('&'),
                    "lt" => out.push('<'),
                    "gt" => out.push('>'),
                    "quot" => out.push('"'),
                    "apos" => out.push('\''),
                    other => {
                        let code = other
                            .strip_prefix("#x")
                            .and_then(|h| u32::from_str_radix(h, 16).ok())
                            .or_else(|| other.strip_prefix('#').and_then(|d| d.parse().ok()));
                        if let Some(c) = code.and_then(char::from_u32) {
                            out.push(c);
                        }
                    }
                }
            }
            Ok(Event::End(e)) => match e.name().as_ref() {
                "w:t" => in_text = false,
                "w:p" => out.push('\n'),
                "w:tc" => {
                    // Cells on one line, separated by tabs.
                    if out.ends_with('\n') {
                        out.pop();
                    }
                    out.push('\t');
                }
                "w:tr" => {
                    if out.ends_with('\t') {
                        out.pop();
                    }
                    out.push('\n');
                }
                _ => {}
            },
            Ok(Event::Eof) => break,
            Err(_) => bail!("This Word document is damaged"),
            _ => {}
        }
    }
    Ok(out)
}
