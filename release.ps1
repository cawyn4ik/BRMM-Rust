[CmdletBinding()]
param([switch]$Offline, [string]$Tag)
$ErrorActionPreference = "Stop"
Push-Location $PSScriptRoot
try {
    $version = (Select-String -Path Cargo.toml -Pattern '^version\s*=\s*"(\d+\.\d+\.\d+)"$').Matches.Groups[1].Value
    if (!$version -or ($Tag -and $Tag -cne "v$version")) { throw "Tag must match Cargo.toml: v$version" }
    .\build.ps1 -Offline:$Offline

    $tools = New-Item -ItemType Directory -Path 'target\installer-tools' -Force
    $compiler = Join-Path $tools 'inno-6.7.3.zip'
    $web = Join-Path $tools 'MicrosoftEdgeWebview2Setup.exe'
    if (!(Test-Path -LiteralPath $compiler) -and !$Offline) {
        Invoke-WebRequest -UseBasicParsing 'https://api.nuget.org/v3-flatcontainer/tools.innosetup/6.7.3/tools.innosetup.6.7.3.nupkg' -OutFile $compiler
    }
    if ((Get-FileHash $compiler).Hash -ne 'F780898E402FF80612CC8D9FCB8C6E02932BD1CB4C900FFDAA31F9341CFB49F4') {
        throw 'Invalid compiler package'
    }
    $inno = Join-Path $tools 'inno-6.7.3'
    Expand-Archive -LiteralPath $compiler -DestinationPath $inno -Force
    if (!$Offline) {
        Invoke-WebRequest -UseBasicParsing 'https://go.microsoft.com/fwlink/p/?LinkId=2124703' -OutFile $web
    }
    $signature = Get-AuthenticodeSignature -LiteralPath $web
    if ($signature.Status -ne 'Valid' -or $signature.SignerCertificate.Subject -notmatch '^CN=Microsoft Corporation,') {
        throw 'WebView2 bootstrapper signature check failed'
    }
    $dest = New-Item -ItemType Directory -Path 'target\release-assets' -Force
    $zip = Join-Path $dest "BRMM-$version-Portable-x64.zip"
    $setup = Join-Path $dest "BRMM-$version-Setup-x64.exe"
    Copy-Item 'target\BRMM-Windows-x64.zip' $zip -Force
    $options = @('/Qp', "/DAppVersion=$version")
    if ((rustc -vV) -match '^host: x86_64-pc-windows-gnu$') { $options += '/DWithLoader' }
    & "$inno\tools\ISCC.exe" @options 'installer\BRMM.iss'
    if ($LASTEXITCODE -or !(Test-Path $setup)) { throw 'Setup compilation failed' }
    Get-FileHash -Algorithm SHA256 -LiteralPath $setup,$zip | ForEach-Object {
        '{0}  {1}' -f $_.Hash.ToLowerInvariant(), (Split-Path -Leaf $_.Path)
    } | Set-Content (Join-Path $dest 'SHA256SUMS.txt') -Encoding ascii
    Get-Content (Join-Path $dest 'SHA256SUMS.txt')
} finally { Pop-Location }
