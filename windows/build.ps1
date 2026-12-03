# Builds the Windows app from windows/Generated (made by windows/build-rust.sh on any machine with Rust and zig) into
# windows/dist/Plaintext, a self-contained folder that runs as it is, and zips it as windows/dist/plaintext-windows-x64.zip.
#   powershell -ExecutionPolicy Bypass -File windows\build.ps1 [-Screenshots] [-Msix <test build number>]
# -Screenshots builds in PLAINTEXT_SCREENSHOTS (see README.md), for checking the UI; never ship that build.
# -Msix N also packs that folder into windows/dist/plaintext-windows-x64.msix as version <csproj Version>.N (an MSIX
# installs only over an older version), signed with the PFX file in $env:PLAINTEXT_MSIX_PFX whose password is in
# $env:PLAINTEXT_MSIX_PASSWORD. Its subject must be App/AppxManifest.xml's Publisher.
# Needs the .NET 10 SDK (dotnet-install.ps1 installs it without admin rights). Nothing else: no Visual Studio.
param([switch]$Screenshots, [ValidateRange(1, 65535)][int]$Msix)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $MyInvocation.MyCommand.Path
$dotnet = if ($env:DOTNET) { $env:DOTNET } else { 'dotnet' }
foreach ($f in 'plaintext_ffi.dll', 'plaintext_ffi.cs') {
    if (-not (Test-Path "$root\Generated\$f")) { throw "windows\Generated\$f is missing: run windows/build-rust.sh first." }
}
if ($Msix -and $Screenshots) { throw "-Msix makes a build to ship, and -Screenshots one never to ship: pick one." }
if ($Msix) {
    if (-not ($env:PLAINTEXT_MSIX_PFX -and $env:PLAINTEXT_MSIX_PASSWORD)) { throw "-Msix needs PLAINTEXT_MSIX_PFX and PLAINTEXT_MSIX_PASSWORD." }
    # Checked before the build, so a wrong PFX or password fails at once.
    $password = ConvertTo-SecureString $env:PLAINTEXT_MSIX_PASSWORD -AsPlainText -Force
    $cert = (Get-PfxData -FilePath $env:PLAINTEXT_MSIX_PFX -Password $password).EndEntityCertificates[0]
    $publisher = ([xml](Get-Content -Raw "$root\App\AppxManifest.xml")).Package.Identity.Publisher
    if ($cert.Subject -ne $publisher) { throw "The PFX's certificate is $($cert.Subject), but App/AppxManifest.xml's Publisher is $publisher." }
}
$out = "$root\dist\Plaintext"
$zip = "$root\dist\plaintext-windows-x64.zip"
$msixFile = "$root\dist\plaintext-windows-x64.msix"
$cer = "$root\dist\plaintext-test-builds.cer"
# The last build's files all go first, so dist never mixes builds.
Remove-Item -Recurse -Force $out, $zip, $msixFile, $cer -ErrorAction SilentlyContinue
$env:DOTNET_CLI_TELEMETRY_OPTOUT = 1
$env:DOTNET_NOLOGO = 1
& $dotnet publish "$root\App\Plaintext.csproj" -c Release -o $out --nologo -v quiet "-p:Screenshots=$($Screenshots.IsPresent.ToString().ToLower())"
if ($LASTEXITCODE -ne 0) { throw "dotnet publish failed" }
Remove-Item "$out\*.pdb"
# The zip's manifest gets the MSIX's version too, so a folder registered in developer mode matches the package.
if ($Msix) {
    $base = [version]"$(([xml](Get-Content -Raw "$root\App\Plaintext.csproj")).Project.PropertyGroup.Version)"
    if ($base.Build -lt 0 -or $base.Revision -ge 0) { throw "Plaintext.csproj's Version must be three numbers, like 0.1.3." }
    $version = "$base.$Msix"
    $m = "$out\AppxManifest.xml"
    [IO.File]::WriteAllText($m, ((Get-Content -Raw $m) -replace '(<Identity [^>]*Version=")[^"]*', "`${1}$version"))
}
Compress-Archive -Path $out -DestinationPath $zip
"Built $out and $zip"
if (-not $Msix) { return }

# The MSIX is that same folder, packed and signed with the SDK tools the build already downloaded.
$nuget = if ($env:NUGET_PACKAGES) { $env:NUGET_PACKAGES } else { "$env:USERPROFILE\.nuget\packages" }
$tools = Get-ChildItem "$nuget\microsoft.windows.sdk.buildtools" -Recurse -Filter makeappx.exe -ErrorAction SilentlyContinue |
    Where-Object FullName -Match '\\x64\\' | Sort-Object { $_.Directory.Parent.Parent.Parent.Name -as [version] }, { $_.Directory.Parent.Name -as [version] } | Select-Object -Last 1 | Split-Path
if (-not $tools) { throw "makeappx.exe isn't in $nuget\microsoft.windows.sdk.buildtools: the build should have downloaded it." }
$log = & "$tools\makeappx.exe" pack /o /h SHA256 /d $out /p $msixFile
if ($LASTEXITCODE -ne 0) { $log; Remove-Item $msixFile -ErrorAction SilentlyContinue; throw "makeappx failed" }
# Signed by thumbprint from the user's certificate store, so the password never sits on a command line. A certificate
# that was already in the store stays there.
$stored = "Cert:\CurrentUser\My\$($cert.Thumbprint)"
$had = Test-Path $stored
if (-not $had) { Import-PfxCertificate -FilePath $env:PLAINTEXT_MSIX_PFX -CertStoreLocation Cert:\CurrentUser\My -Password $password | Out-Null }
try {
    & "$tools\signtool.exe" sign /q /fd SHA256 /sha1 $cert.Thumbprint /tr http://timestamp.digicert.com /td SHA256 $msixFile | Out-Null
    if ($LASTEXITCODE -ne 0) { Remove-Item $msixFile; throw "signtool failed, so there's no MSIX" }
} finally { if (-not $had) { Remove-Item $stored -DeleteKey } }
# Testers trust this certificate once before installing (README.md); it goes on the release next to the MSIX.
Export-Certificate -Cert $cert -FilePath $cer | Out-Null
"Built $msixFile ($version, signed by $($cert.Subject), thumbprint $($cert.Thumbprint): README.md must show it) and $cer"
