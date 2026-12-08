param(
    [string] $Cli = (Join-Path $PSScriptRoot '../target/release/list-rs.exe')
)

$ErrorActionPreference = 'Stop'
$executable = (Resolve-Path -LiteralPath $Cli).Path
$fixtures = Join-Path $PSScriptRoot '../fixtures'
$manifest = Import-PowerShellDataFile (Join-Path $PSScriptRoot 'snapshot-regions.psd1')
$total = 0
foreach ($name in ($manifest.Keys | Sort-Object)) {
    $file = Join-Path $fixtures $name
    $doc = [System.Xml.XmlDocument]::new()
    $doc.Load($file)
    $ns = [System.Xml.XmlNamespaceManager]::new($doc.NameTable)
    $ns.AddNamespace('math', 'http://schemas.mathsoft.com/math30')
    $ids = foreach ($result in $doc.SelectNodes('//math:result', $ns)) {
        [int]$result.SelectSingleNode('ancestor::*[@region-id][1]').GetAttribute('region-id')
    }
    $expected = $manifest[$name] -split ' '
    if (($ids | Sort-Object) -join ' ' -ne $manifest[$name]) {
        throw "Snapshot region IDs differ in $name. Expected $expected, found $ids."
    }
    $output = @(& $executable $file --check)
    $output
    if ($LASTEXITCODE -ne 0 -or $output[-1] -notmatch 'Совпало: (\d+)\.' -or [int]$Matches[1] -ne $expected.Count) {
        throw "Snapshot verification failed in $name (expected $($expected.Count) matches)."
    }
    $total += $expected.Count
}
Write-Output "Verified $total snapshots in $($manifest.Count) worksheets."
