# Embedded in the guard. The release supplies a version, never a command or download host.
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'

function Get-ExplorustAsset($Release, [version]$Installed) {
    $tag = $Release.tag_name
    if ($Release.draft -or $Release.prerelease -or $tag -cnotmatch '^v(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\z') {
        throw 'Invalid stable release'
    }
    if ([version]$tag.Substring(1) -le $Installed) { return }
    $asset = @($Release.assets | Where-Object name -CEQ 'explorust-setup.exe')
    if ($asset.Count -ne 1 -or $asset[0].digest -notmatch '^sha256:[a-f0-9]{64}\z') {
        throw 'Missing installer or SHA-256 digest'
    }
    return $asset[0]
}

function Assert-ExplorustSetup($Path, $Version, $Signer, $Digest) {
    if ((Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash -ne $Digest) {
        throw 'Installer download does not match the release'
    }
    $signature = Get-AuthenticodeSignature -LiteralPath $Path
    if ($signature.Status -ne 'Valid' -or $signature.SignerCertificate.GetRawCertDataString() -cne $Signer) {
        throw 'Invalid explorust signature'
    }
    $info = [Diagnostics.FileVersionInfo]::GetVersionInfo($Path)
    if ($info.OriginalFilename -cne 'explorust-setup.exe' -or $info.ProductVersion -cne $Version) {
        throw 'Wrong installer or version'
    }
}

function Invoke-ExplorustUpdate($Installed, $Approved, $Signer) {
    [Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12
    $repo = 'klNuno/explorust'
    $release = Invoke-RestMethod -Uri "https://api.github.com/repos/$repo/releases/latest" -UserAgent 'explorust' -TimeoutSec 20
    $asset = Get-ExplorustAsset $release $Installed
    if (!$asset) { return 'current' }
    $tag = $release.tag_name
    if (!$Approved) { return $tag }
    if ($tag -cne $Approved) { throw 'Release changed. Check again.' }

    $dir = Join-Path ([IO.Path]::GetTempPath()) ([guid]::NewGuid().ToString())
    $null = New-Item -ItemType Directory -Path $dir
    $path = Join-Path $dir 'explorust-setup.exe'
    try {
        $url = "https://github.com/$repo/releases/download/$tag/explorust-setup.exe"
        Invoke-WebRequest -UseBasicParsing -Uri $url -OutFile $path -TimeoutSec 180
        # Disallow writes and replacement from verification through process creation.
        $file = [IO.File]::OpenRead($path)
        try {
            Assert-ExplorustSetup $path $tag.Substring(1) $Signer $asset.digest.Substring(7)
            $setup = Start-Process -FilePath $path -WorkingDirectory $dir -Verb RunAs -PassThru
        } catch {
            if ($_.Exception.NativeErrorCode -eq 1223) { return 'cancelled' }
            throw
        } finally {
            $file.Dispose()
        }
        $setup.WaitForExit()
        return 'started'
    } finally {
        Remove-Item -LiteralPath $path -Force -ErrorAction SilentlyContinue
        [IO.Directory]::Delete($dir)
    }
}
