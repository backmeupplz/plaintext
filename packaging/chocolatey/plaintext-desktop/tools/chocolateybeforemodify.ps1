# A running app holds its files, so an upgrade or uninstall closes it first.
$toolsDir = Split-Path -Parent $MyInvocation.MyCommand.Definition
Get-Process Plaintext -ErrorAction SilentlyContinue | Where-Object { $_.Path -like "$toolsDir\*" } | Stop-Process -Force
