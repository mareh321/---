param(
    [string] $Cli = (Join-Path $PSScriptRoot '../target/release/list-rs.exe')
)

$ErrorActionPreference = 'Stop'
$executable = (Resolve-Path -LiteralPath $Cli).Path
$fixtures = Join-Path $PSScriptRoot '../fixtures'
$names = @(
    'Complex_numbers_variant_24.xmcd'
    'Complex_numbers_variant_24_calculations.xmcd'
    'Complex_numbers_variant_24_arctg_arcctg.xmcd',
    'mathcad15-calculus.xmcd',
    'mathcad15-atan2-statistics.xmcd',
    'mathcad15-log-round-mean.xmcd',
    'mathcad15-fft.xmcd',
    'mathcad15-regress.xmcd',
    'mathcad15-given-find.xmcd',
    'mathcad15-tolerances.xmcd',
    'mathcad15-minerr.xmcd',
    'mathcad15-mod-root.xmcd',
    'mathcad15-result-notation.xmcd',
    'mathcad15-extended-result-format.xmcd',
    'mathcad15-file-reads/worksheet.xmcd',
    'mathcad15-structured-prn/worksheet.xmcd',
    'mathcad15-output-table.xmcd'
)

foreach ($name in $names) {
    & $executable (Join-Path $fixtures $name) --check
    if ($LASTEXITCODE -ne 0) {
        throw "Ошибка сверки в $name (код $LASTEXITCODE)."
    }
}
