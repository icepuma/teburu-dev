# OPTIONAL, UNEXECUTED desktop Excel COM acceptance harness.
#
# See docs/EXCEL-ACCEPTANCE.md. This script is intentionally not wired into CI:
# Teburu has no Windows desktop Excel environment in its development loop. Run
# it only in a disposable, network-isolated Windows VM against copies of
# checked-in fixtures. Macros are forcibly disabled via AutomationSecurity.
#
# It opens a workbook read-only, records whether COM reports an error/repair
# prompt, and writes a JSON transcript. It does NOT mark Excel validation
# complete; a reviewer must inspect the workbook and record evidence in
# docs/EXCEL-ACCEPTANCE.md and docs/UNVERIFIED-PARITY.md.

param(
    [Parameter(Mandatory = $true)]
    [string]$FixturePath,

    [Parameter(Mandatory = $true)]
    [string]$OutputPath
)

$ErrorActionPreference = 'Stop'

if (-not (Test-Path -LiteralPath $FixturePath)) {
    throw "Fixture not found: $FixturePath"
}

$result = [ordered]@{
    fixture           = (Resolve-Path -LiteralPath $FixturePath).Path
    executed_in_excel = $true
    excel_validated   = $false
    opened            = $false
    sheets            = @()
    error             = $null
    warnings          = @(
        'Review open-without-repair visually; COM cannot reliably capture every repair dialog.',
        'Wild macro workbooks must stay parse-only; AutomationSecurity is forced to disable macros.'
    )
}

$excel = $null
$workbook = $null
try {
    $excel = New-Object -ComObject Excel.Application
    $excel.Visible = $false
    $excel.DisplayAlerts = $false
    $excel.AutomationSecurity = 3 # msoAutomationSecurityForceDisable
    $excel.EnableEvents = $false
    $excel.AskToUpdateLinks = $false

    # UpdateLinks=0, ReadOnly=$true, AddToMru=$false
    $workbook = $excel.Workbooks.Open($result.fixture, 0, $true, [Type]::Missing, [Type]::Missing, [Type]::Missing, $true, [Type]::Missing, [Type]::Missing, $false, $false, [Type]::Missing, $false, $false, 0)
    $result.opened = $true

    $names = @()
    foreach ($sheet in $workbook.Worksheets) {
        $names += [string]$sheet.Name
    }
    $result.sheets = $names
}
catch {
    $result.error = $_.Exception.Message
}
finally {
    if ($null -ne $workbook) {
        try { $workbook.Close($false) } catch { }
        [void][System.Runtime.InteropServices.Marshal]::ReleaseComObject($workbook)
    }
    if ($null -ne $excel) {
        try { $excel.Quit() } catch { }
        [void][System.Runtime.InteropServices.Marshal]::ReleaseComObject($excel)
    }
    [GC]::Collect()
    [GC]::WaitForPendingFinalizers()
}

$result | ConvertTo-Json -Depth 6 | Set-Content -LiteralPath $OutputPath -Encoding UTF8
