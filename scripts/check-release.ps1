param([Parameter(Mandatory)][string] $Archive)
$ErrorActionPreference = 'Stop'
$zip = (Resolve-Path -LiteralPath $Archive).Path
$tempRoot = (Resolve-Path -LiteralPath ([IO.Path]::GetTempPath())).Path
$temp = Join-Path $tempRoot ('list-release-' + [guid]::NewGuid().ToString())
$requiredFiles = @(
    'bin/list-desktop.exe'
    'bin/list-rs.exe'
    'bin/list-mcp.exe'
    'MCP.md'
    'examples/pressure.xmcd'
    'examples/chart-y2.xmcd'
)
try {
    Expand-Archive -LiteralPath $zip -DestinationPath $temp
    $missing = foreach ($name in $requiredFiles) {
        $file = Get-Item -LiteralPath (Join-Path $temp $name) -ErrorAction SilentlyContinue
        if ($null -eq $file -or $file.PSIsContainer -or $file.Length -eq 0) {
            $name
        }
    }
    if ($missing) {
        throw "Required release files missing or empty: $($missing -join ', ')."
    }
    & (Join-Path $PSScriptRoot 'verify.ps1') -Cli (Join-Path $temp 'bin/list-rs.exe')
    python -B (Join-Path $PSScriptRoot 'check_mcp.py') (Join-Path $temp 'bin/list-mcp.exe')
    if ($LASTEXITCODE -ne 0) { throw 'MCP release check failed.' }
    Get-FileHash -LiteralPath $zip -Algorithm SHA256
} finally {
    $extracted = Get-Item -LiteralPath $temp -ErrorAction SilentlyContinue
    if ($extracted -and $extracted.PSIsContainer -and $extracted.FullName -eq $temp) {
        Remove-Item -LiteralPath $extracted.FullName -Recurse -Force
    }
}
