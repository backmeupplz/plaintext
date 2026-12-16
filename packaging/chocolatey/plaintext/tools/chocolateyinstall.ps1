$ErrorActionPreference = 'Stop'
$toolsDir = Split-Path -Parent $MyInvocation.MyCommand.Definition

# plaintext.exe, which Chocolatey puts on the PATH as `plaintext`
Install-ChocolateyZipPackage -PackageName $env:ChocolateyPackageName -UnzipLocation $toolsDir `
  -Url64bit 'https://github.com/backmeupplz/plaintext/releases/download/v@VERSION@/plaintext-x86_64-pc-windows-gnu.zip' `
  -Checksum64 '@CLI_SHA256@' -ChecksumType64 'sha256'
