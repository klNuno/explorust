# Run after building the release binaries on a fresh Windows runner.
using namespace System.Security.Cryptography
using namespace System.Security.Cryptography.X509Certificates
param([switch]$TestSigning)
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
$sdk = Get-ChildItem "$([Environment]::GetEnvironmentVariable('ProgramFiles(x86)'))\Windows Kits\10\bin\*\x64" |
    Where-Object { (Test-Path "$_\makeappx.exe") -and (Test-Path "$_\signtool.exe") } |
    Sort-Object FullName -Descending | Select-Object -First 1
if (!$sdk) { throw 'Windows SDK tools are missing' }

$cert = [X509Certificate2]::new((Resolve-Path crates/guard/res/explorust-codesign.cer).Path)
if ($TestSigning) {
    $rsa = [RSA]::Create(3072)
    # Exercise packaging on pull requests with a throwaway key. Never upload this build.
    $req = [CertificateRequest]::new($cert.SubjectName, $rsa, [HashAlgorithmName]::SHA256, [RSASignaturePadding]::Pkcs1)
    $oids = [OidCollection]::new()
    $null = $oids.Add([Oid]::new('1.3.6.1.5.5.7.3.3'))
    $req.CertificateExtensions.Add([X509EnhancedKeyUsageExtension]::new($oids, $true))
    $temporary = $req.CreateSelfSigned([DateTimeOffset]::UtcNow.AddMinutes(-5), [DateTimeOffset]::UtcNow.AddHours(2))
    [IO.File]::WriteAllBytes("$PWD/test.cer", $temporary.RawData)
    $cert = [X509Certificate2]::new($temporary.RawData)
    $pem = $rsa.ExportPkcs8PrivateKeyPem()
    $temporary.Dispose()
    $rsa.Dispose()
} else {
    if (!$env:EXPLORUST_SIGN_KEY) { throw 'Missing signing key' }
    $pem = [Text.Encoding]::ASCII.GetString([Convert]::FromBase64String($env:EXPLORUST_SIGN_KEY))
    Remove-Item Env:EXPLORUST_SIGN_KEY
}
Add-Type -TypeDefinition @'
using System.Security.Cryptography;
using System.Security.Cryptography.X509Certificates;
public static class SignKey {
    public static X509Certificate2 Load(X509Certificate2 cert, string pem) {
        using var rsa = RSA.Create();
        rsa.ImportFromPem(pem);
        using var pair = cert.CopyWithPrivateKey(rsa);
        return X509CertificateLoader.LoadPkcs12(pair.Export(X509ContentType.Pfx), "", X509KeyStorageFlags.UserKeySet);
    }
}
'@
$signer = [SignKey]::Load($cert, $pem)
Remove-Variable pem
$payload = (New-Item -ItemType Directory target/payload).FullName
$files = 'explorust.exe','explorust-guard.exe','explorust-supervisor.exe','explorust-switch.exe',
    'explorust-keys.exe','explorust-open.exe','explorust_inject.dll','explorust-notify.exe',
    'explorust-viewer.exe','explorust-taskman.exe','explorust-index.exe','explorust-settings.exe'
foreach ($name in $files) { Copy-Item "target/release/$name" $payload }
python crates/notify/package/make-msix.py target/msix --shell
& "$sdk\makeappx.exe" pack /d target/msix /p "$payload\explorust-shell.msix" /nv /o

# SignTool needs a persisted key in the current user's store. Keep the PFX in memory.
$store = [X509Store]::new('My', [StoreLocation]::CurrentUser)
function Sign-Files([string[]]$Paths) {
    $store.Open([OpenFlags]::ReadWrite)
    try { $store.Add($signer) } finally { $store.Close() }
    try {
        & "$sdk\signtool.exe" sign /fd SHA256 /sha1 $signer.Thumbprint @Paths
    } finally {
        Remove-Item -LiteralPath "Cert:\CurrentUser\My\$($signer.Thumbprint)"
    }
}

try {
    Sign-Files (Get-ChildItem -File $payload).FullName
    python tools/third-party-licenses.py "$payload\THIRD-PARTY-LICENSES.txt"
    $env:EXPLORUST_PAYLOAD = $payload
    cargo +stable-x86_64-pc-windows-gnu build --release --locked -p setup
    Copy-Item target/release/explorust-setup.exe .
    Sign-Files @('explorust-setup.exe')
} finally {
    $signer.Dispose()
}
