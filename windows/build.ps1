# Builds the Windows app from windows/Generated (made by windows/build-rust.sh on any machine with Rust and zig) into
# windows/dist/Plaintext, a self-contained folder that runs as it is, and zips it as windows/dist/plaintext-windows-x64.zip.
#   powershell -ExecutionPolicy Bypass -File windows\build.ps1 [-Screenshots]
# -Screenshots builds in PLAINTEXT_SCREENSHOTS (see README.md), for checking the UI; never ship that build.
# Needs the .NET 10 SDK (dotnet-install.ps1 installs it without admin rights). Nothing else: no Visual Studio.
param([switch]$Screenshots)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $MyInvocation.MyCommand.Path
$dotnet = if ($env:DOTNET) { $env:DOTNET } else { 'dotnet' }
foreach ($f in 'plaintext_ffi.dll', 'plaintext_ffi.cs') {
    if (-not (Test-Path "$root\Generated\$f")) { throw "windows\Generated\$f is missing: run windows/build-rust.sh first." }
}
$out = "$root\dist\Plaintext"
Remove-Item -Recurse -Force $out -ErrorAction SilentlyContinue
$env:DOTNET_CLI_TELEMETRY_OPTOUT = 1
$env:DOTNET_NOLOGO = 1
& $dotnet publish "$root\App\Plaintext.csproj" -c Release -o $out --nologo -v quiet "-p:Screenshots=$($Screenshots.IsPresent.ToString().ToLower())"
if ($LASTEXITCODE -ne 0) { throw "dotnet publish failed" }
Remove-Item "$out\*.pdb"
$zip = "$root\dist\plaintext-windows-x64.zip"
Remove-Item $zip -ErrorAction SilentlyContinue
Compress-Archive -Path $out -DestinationPath $zip
"Built $out and $zip"
