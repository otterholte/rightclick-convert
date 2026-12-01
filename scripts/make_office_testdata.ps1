# Builds Office samples in testdata/in using the installed Office apps.
$ErrorActionPreference = 'Stop'
$in = Join-Path (Split-Path $PSScriptRoot -Parent) 'testdata\in'
New-Item -ItemType Directory -Force $in | Out-Null

$word = New-Object -ComObject Word.Application
$word.Visible = $false; $word.DisplayAlerts = 0
try {
  $doc = $word.Documents.Add()
  $sel = $word.Selection
  $sel.Style = 'Heading 1'; $sel.TypeText('Quarterly report'); $sel.TypeParagraph()
  $sel.Style = 'Normal'
  1..40 | ForEach-Object { $sel.TypeText("Paragraph $_ of the sample document. Caf" + [char]0xE9 + " & r" + [char]0xE9 + "sum" + [char]0xE9 + " <tagged> text with enough words to wrap across the line."); $sel.TypeParagraph() }
  $t = $doc.Tables.Add($sel.Range, 2, 2)
  $t.Cell(1,1).Range.Text = 'Name'; $t.Cell(1,2).Range.Text = 'Total'
  $t.Cell(2,1).Range.Text = 'Widgets'; $t.Cell(2,2).Range.Text = '42'
  $doc.SaveAs2((Join-Path $in 'report.docx'), 16)
  $doc.SaveAs2((Join-Path $in 'legacy.doc'), 0)
  $doc.SaveAs2((Join-Path $in 'notes.rtf'), 6)
  $doc.SaveAs2((Join-Path $in 'open.odt'), 23)
  $doc.ExportAsFixedFormat((Join-Path $in 'text.pdf'), 17)
  $doc.Close($false)
} finally { $word.Quit() }

$xl = New-Object -ComObject Excel.Application
$xl.Visible = $false; $xl.DisplayAlerts = $false
try {
  $wb = $xl.Workbooks.Add()
  $ws = $wb.Worksheets.Item(1)
  $ws.Cells.Item(1,1) = 'Item'; $ws.Cells.Item(1,2) = 'Price'
  2..30 | ForEach-Object { $ws.Cells.Item($_,1) = "Product $_"; $ws.Cells.Item($_,2) = $_ * 1.5 }
  $wb.SaveAs((Join-Path $in 'budget.xlsx'), 51)
  $wb.SaveAs((Join-Path $in 'data.csv'), 62)
  $wb.Close($false)
} finally { $xl.Quit() }

$pp = New-Object -ComObject PowerPoint.Application
$hadOpen = $pp.Presentations.Count
try {
  $p = $pp.Presentations.Add(0)
  1..4 | ForEach-Object {
    $s = $p.Slides.Add($_, 2)
    $s.Shapes.Item(1).TextFrame.TextRange.Text = "Slide $_"
    $s.Shapes.Item(2).TextFrame.TextRange.Text = "Point one`rPoint two"
  }
  $p.SaveAs((Join-Path $in 'deck.pptx'), 24)
  $p.Close()
} finally { if ($hadOpen -eq 0) { $pp.Quit() } }
'office ok'
