$ErrorActionPreference = 'Stop'
$toolsDir = Split-Path -Parent $MyInvocation.MyCommand.Definition

# The portable app, a folder that runs as it is: tools\Plaintext\Plaintext.exe
Install-ChocolateyZipPackage -PackageName $env:ChocolateyPackageName -UnzipLocation $toolsDir `
  -Url64bit 'https://git.borodutch.com/backmeupplz/plaintext/releases/download/v@VERSION@/plaintext-windows-@VERSION@.zip' `
  -Checksum64 '@APP_SHA256@' -ChecksumType64 'sha256'

# No command-line shims for the app's programs (the plaintext package owns that name): a Start menu entry instead.
Get-ChildItem $toolsDir -Recurse -Filter *.exe | ForEach-Object { New-Item "$($_.FullName).ignore" -ItemType File -Force | Out-Null }
Install-ChocolateyShortcut -ShortcutFilePath "$([Environment]::GetFolderPath('CommonPrograms'))\Plaintext.lnk" `
  -TargetPath "$toolsDir\Plaintext\Plaintext.exe"
