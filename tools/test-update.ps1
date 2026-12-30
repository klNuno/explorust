# Without arguments, which releases the update takes. With a packaged installer, that the update
# accepts it with its own digest, certificate and version, and with no other.
param([string]$Setup, [string]$Version, [string]$Certificate)
$ErrorActionPreference = 'Stop'

$filter = if ($Setup) {
    $env:EXR_SETUP = (Resolve-Path -LiteralPath $Setup).Path
    $env:EXR_VERSION = $Version
    $env:EXR_CERTIFICATE = (Resolve-Path -LiteralPath $Certificate).Path
    'update::verify::tests::a_signed_installer_passes_and_every_other_is_refused', '--ignored', '--exact'
} else {
    'update::'
}
# Cargo writes its progress to stderr, which Windows PowerShell takes for errors when they stop it.
$ErrorActionPreference = 'Continue'
$output = cargo +stable-x86_64-pc-windows-gnu test --locked -p guard --lib -- @filter 2>&1 | ForEach-Object { "$_" }
$code = $LASTEXITCODE
$output
# A name that matches no test passes too.
if ($code -or !($output -match 'test result: ok\. [1-9]')) { throw 'The update tests failed' }
