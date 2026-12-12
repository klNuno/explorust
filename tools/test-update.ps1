param([string]$Setup, [string]$Version, [string]$Certificate, [string]$Functions = "$PSScriptRoot/../crates/guard/src/update.ps1")
. $Functions

function MustReject([scriptblock]$Action, $Message) {
    try { & $Action } catch {
        if ($_.Exception.Message -like "$Message*") { return }
        throw
    }
    throw "Accepted an invalid update: $Message"
}

$installer = @{name='explorust-setup.exe'; digest=('sha256:' + ('a' * 64))}
$r = @{tag_name='v0.10.0'; assets=@($installer); draft=$false; prerelease=$false}
if (!(Get-ExplorustAsset $r '0.9.9')) { throw 'Numeric version comparison failed' }
if (Get-ExplorustAsset $r '0.10.0') { throw 'Same version' }
if (Get-ExplorustAsset $r '1.0.0') { throw 'Downgrade' }
foreach ($tag in @('v1', 'v1.2.3-beta', 'v1.02.3', 'v1.2.3/other')) {
    $r.tag_name = $tag
    MustReject { Get-ExplorustAsset $r '0.1.0' } 'Invalid stable'
}
$r.tag_name = 'v1.0.0'
foreach ($flag in @('draft', 'prerelease')) {
    $r[$flag] = $true
    MustReject { Get-ExplorustAsset $r '0.1.0' } 'Invalid stable'
    $r[$flag] = $false
}
foreach ($invalid in @(@(), @($installer,$installer), @(@{name='explorust-setup.exe'; digest='bad'}))) {
    $r.assets = $invalid
    MustReject { Get-ExplorustAsset $r '0.1.0' } 'Missing installer'
}
'Release selection passed'
if ($Setup) {
    $file = (Resolve-Path -LiteralPath $Setup).Path
    $signer = [Security.Cryptography.X509Certificates.X509Certificate2]::new((Resolve-Path $Certificate).Path).GetRawCertDataString()
    $hash = (Get-FileHash -LiteralPath $file -Algorithm SHA256).Hash
    Assert-ExplorustSetup $file $Version $signer $hash
    MustReject { Assert-ExplorustSetup $file $Version $signer 'bad' } 'Installer download'
    MustReject { Assert-ExplorustSetup $file $Version 'bad' $hash } 'Invalid explorust signature'
    MustReject { Assert-ExplorustSetup $file 'invalid' $signer $hash } 'Wrong installer'
    "Signed setup verified for $Version. Rejected wrong digest, certificate and version."
}
