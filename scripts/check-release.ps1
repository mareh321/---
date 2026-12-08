param([Parameter(Mandatory)][string] $Archive)
$ErrorActionPreference = 'Stop'
$zip = (Resolve-Path -LiteralPath $Archive).Path
$temp = Join-Path ([IO.Path]::GetTempPath()) ([guid]::NewGuid().ToString())
try {
    Expand-Archive -LiteralPath $zip -DestinationPath $temp
    & (Join-Path $PSScriptRoot 'verify.ps1') -Cli (Join-Path $temp 'bin/list-rs.exe')
    python -B (Join-Path $PSScriptRoot 'check_mcp.py') (Join-Path $temp 'bin/list-mcp.exe')
    if ($LASTEXITCODE -ne 0) { throw 'MCP release check failed.' }
    Get-FileHash -LiteralPath $zip -Algorithm SHA256
} finally {
    if (Test-Path -LiteralPath $temp) { Remove-Item -LiteralPath $temp -Recurse -Force }
}
