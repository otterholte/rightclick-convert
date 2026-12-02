# Drives the installed RightClick Convert window through real flows using its debug port.
$ErrorActionPreference = 'Continue'
$root = Split-Path $PSScriptRoot -Parent
Set-Location $root
$exe = "$env:LOCALAPPDATA\Programs\RightClick Convert\rightclick-convert.exe"
$shots = "$root\testdata\out\_shots"; New-Item -ItemType Directory -Force $shots | Out-Null
$work = "$root\testdata\out\_appwork2"
Remove-Item $work -Recurse -Force -ErrorAction SilentlyContinue; New-Item -ItemType Directory $work | Out-Null
$in = "$root\testdata\in"
Copy-Item "$in\long1080.mp4","$in\report.docx","$in\text.pdf","$in\song.wav","$in\quiet.wav","$in\budget.xlsx","$in\deck.pptx","$in\logo.png" $work
Get-Process rightclick-convert -ErrorAction SilentlyContinue | Where-Object { $_.Path -eq $exe } | Stop-Process -Force
$env:WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS = "--remote-debugging-port=9333"
function Js($code) { node scripts\cdp.mjs 9333 eval $code main }
function Shot($name) { node scripts\cdp.mjs 9333 shot "$shots\$name.png" main | Out-Null }
$wait = "const done = async (ms) => { const t0 = performance.now(); while (document.getElementById('summary').hidden) { await new Promise(r => setTimeout(r, 40)); if (performance.now() - t0 > ms) return 'TIMEOUT'; } return Math.round(performance.now() - t0); }; const click = (sel, text) => { const b = [...document.querySelectorAll(sel)].find(b => b.textContent.trim() === text); if (!b) throw new Error('no ' + text); b.click(); }; const rows = () => [...document.querySelectorAll('.file')].map(r => r.querySelector('.name').textContent + ' => ' + r.querySelector('.state').textContent.trim() + (r.querySelector('.meta.err') ? ' !! ' + r.querySelector('.meta').textContent : '')).join('\n');"

"=== 1. mixed batch: every kind of file in one go"
Start-Process $exe -ArgumentList "`"$work`""
Js "new Promise(r => setTimeout(() => r(document.querySelectorAll('.file').length + ' files, groups: ' + [...document.querySelectorAll('#targets h3')].map(h => h.textContent).join(' | ')), 1500))"
Shot 'mixed-loaded'
Js "(async () => { $wait click('#compress button', 'Balanced'); await new Promise(r => setTimeout(r, 100)); document.getElementById('btn-go').click(); const ms = await done(120000); return ms + ' ms\n' + document.getElementById('summary-title').textContent + ' | ' + document.getElementById('summary-sub').textContent + '\n' + rows(); })()"
Shot 'mixed-done'
"outputs:"; Get-ChildItem $work | Where-Object { $_.LastWriteTime -gt (Get-Date).AddMinutes(-3) -and $_.Name -notin 'long1080.mp4','report.docx','text.pdf','song.wav','quiet.wav','budget.xlsx','deck.pptx','logo.png' } | ForEach-Object { "  {0}  {1:N0} KB" -f $_.Name, $(if ($_.PSIsContainer) { ((Get-ChildItem $_.FullName | Measure-Object Length -Sum).Sum/1KB) } else { $_.Length/1KB }) }

"=== 2. second launch adds files to the open window"
Start-Process $exe -ArgumentList "`"$in\photo.jpg`"","`"$in\download.jfif`""
Js "new Promise(r => setTimeout(() => r('now ' + document.getElementById('count').textContent + ' (list was replaced after a finished run): ' + [...document.querySelectorAll('.name')].map(n => n.textContent).join(', ')), 1200))"
"app processes: " + @(Get-Process rightclick-convert).Count

"=== 3. cancel in the middle of a video"
Js "(async () => { document.getElementById('btn-clear').click(); return 'cleared'; })()"
Start-Process $exe -ArgumentList "`"$work\long1080.mp4`""
Js "(async () => { $wait await new Promise(r => setTimeout(r, 1200)); click('.chip', 'WebM'); await new Promise(r => setTimeout(r, 100)); document.getElementById('btn-go').click(); await new Promise(r => setTimeout(r, 1500)); const mid = rows(); document.getElementById('btn-go').click(); const ms = await done(20000); return 'mid-run: ' + mid + '\nafter cancel (' + ms + ' ms): ' + document.getElementById('summary-title').textContent + '\n' + rows(); })()"
"webm or temp files left behind: " + @(Get-ChildItem $work -Force | Where-Object { $_.Name -match '\.webm$' }).Count
"ffmpeg still running: " + @(Get-Process ffmpeg -ErrorAction SilentlyContinue).Count

"=== 4. settings: right-click menu off and on again"
Js "(async () => { document.getElementById('btn-settings').click(); await new Promise(r => setTimeout(r, 400)); const m = document.getElementById('set-menu'); const before = m.checked; m.click(); await new Promise(r => setTimeout(r, 900)); return 'menu before=' + before + ' after click=' + m.checked + ' gpu available=' + !document.getElementById('set-gpu').disabled; })()"
"registry key present after turning off: " + (Test-Path "HKCU:\Software\Classes\SystemFileAssociations\.jfif\shell\RightClick Convert")
Js "(async () => { const m = document.getElementById('set-menu'); m.click(); await new Promise(r => setTimeout(r, 900)); return 'menu back on=' + m.checked; })()"
"registry key present after turning on: " + (Test-Path "HKCU:\Software\Classes\SystemFileAssociations\.jfif\shell\RightClick Convert")
Shot 'settings'
Js "document.getElementById('settings-close').click(); 'closed'"
