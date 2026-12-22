# The PAC verification loop for the renderer (Windows, PAC 2026 installed):
#  1. renders every HTML file of corpus/renderer with a11y-pdf, as <name>.a11y-pdf.pdf, and
#     checks each PDF with the checker;
#  2. checks the PDFs with PAC (pac-runner check), writing <name>.pac.json;
#  3. compares PAC's results with the checker (pac-runner compare), writing compare.txt.
# Commit the .pac.json files and compare.txt (not the PDFs) to the directory given with
# -Results, or send them, for triage.
# Usage: .\tools\pac-runner\corpus\renderer-loop.ps1 -Out C:\dev\joshua\corpora\renderer
#        [-Results tools\pac-runner\results\renderer] [-Pac C:\path\to\PAC.exe]
param(
    [Parameter(Mandatory = $true)][string]$Out,
    [string]$Results,
    [string]$Pac
)
$ErrorActionPreference = 'Stop'
$root = Resolve-Path (Join-Path $PSScriptRoot '..\..\..')
if (-not $Results) { $Results = Join-Path $Out 'pac' }
New-Item -ItemType Directory -Force $Out, $Results | Out-Null

Push-Location $root
try {
    cargo build --release --locked -q -p a11y-pdf-cli -p pac-runner
    if ($LASTEXITCODE -ne 0) { throw 'cargo build failed' }
    $bin = Join-Path $root 'target\release\a11y-pdf.exe'
    $runner = Join-Path $root 'target\release\pac-runner.exe'

    # 1. Render and check.
    foreach ($html in Get-ChildItem (Join-Path $PSScriptRoot 'renderer') -Filter *.html | Sort-Object Name) {
        $pdf = Join-Path $Out "$($html.BaseName).a11y-pdf.pdf"
        & $bin render $html.FullName -o $pdf | Out-Null
        if ($LASTEXITCODE -ne 0) { Write-Warning "render failed: $($html.Name)"; continue }
        & $bin check $pdf | Out-Null
        $state = if ($LASTEXITCODE -eq 0) { 'ok' } else { 'CHECKER FAILS' }
        "{0,-36} {1}" -f (Split-Path $pdf -Leaf), $state
    }

    # 2. PAC. PAC is driven through its window: leave it alone while this runs.
    $checkArgs = @('check', $Out, '--out', $Results, '--force')
    if ($Pac) { $checkArgs += @('--pac', $Pac) }
    & $runner @checkArgs
    if ($LASTEXITCODE -ne 0) { throw 'pac-runner check failed' }

    # 3. Compare.
    $deviations = Join-Path $root 'tools\pac-runner\data\deviations-renderer.tsv'
    $report = & $runner compare --results $Results --corpus $Out --deviations $deviations
    $report
    # (Not Tee-Object: Windows PowerShell writes UTF-16 with it.)
    [IO.File]::WriteAllLines((Join-Path (Resolve-Path $Results) 'compare.txt'), [string[]]$report)
}
finally {
    Pop-Location
}
