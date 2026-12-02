# Prints every HTML file of corpus/html to PDF with headless Chrome (tagged PDF, document
# outline), as <name>.chrome.pdf in the output directory. Edge gives the same output (same
# Skia PDF backend; only the Producer string differs), so it is not printed separately.
# Usage: .\print.ps1 -Out C:\dev\joshua\corpora\html-engines
param(
    [Parameter(Mandatory = $true)][string]$Out,
    [string]$Chrome = "$env:ProgramFiles\Google\Chrome\Application\chrome.exe"
)
$ErrorActionPreference = 'Stop'
New-Item -ItemType Directory -Force $Out | Out-Null
$profileDir = Join-Path $env:TEMP 'a11y-pdf-print-profile'
foreach ($html in Get-ChildItem (Join-Path $PSScriptRoot 'html') -Filter *.html | Sort-Object Name) {
    $pdf = Join-Path $Out "$($html.BaseName).chrome.pdf"
    $url = ([Uri]$html.FullName).AbsoluteUri
    $chromeArgs = @(
        '--headless=new', '--disable-gpu', '--no-first-run', '--disable-extensions',
        "--user-data-dir=$profileDir", '--no-pdf-header-footer',
        '--generate-pdf-document-outline', "--print-to-pdf=$pdf", $url
    )
    $p = Start-Process -FilePath $Chrome -ArgumentList $chromeArgs -Wait -PassThru -WindowStyle Hidden
    if ($p.ExitCode -ne 0 -or -not (Test-Path $pdf)) { Write-Warning "Chrome failed on $($html.Name)" }
    else { "{0,-40} {1,8} bytes" -f (Split-Path $pdf -Leaf), (Get-Item $pdf).Length }
}
