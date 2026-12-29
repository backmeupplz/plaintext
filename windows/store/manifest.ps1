# Turns the AppxManifest.xml of an app folder (windows/dist/Plaintext, or a release's unpacked zip) into the Microsoft
# Store's: the identity Partner Center shows for the app, a version ending in .0, and no way to write outside the
# package, since Microsoft refuses unvirtualizedResources (README.md). build.ps1 -StoreName runs it, and so does whoever
# repacks a release. The app reads that same manifest to know it's this build (Native.StoreBuild).
param([Parameter(Mandatory)][string]$Folder, [Parameter(Mandatory)][string]$Name, [Parameter(Mandatory)][string]$Publisher,
    [Parameter(Mandatory)][string]$PublisherName, [Parameter(Mandatory)][string]$DisplayName)
$ErrorActionPreference = 'Stop'
$path = (Resolve-Path "$Folder\AppxManifest.xml").Path # .NET has a current folder of its own
$xml = New-Object Xml.XmlDocument
$xml.Load($path)
$p = $xml.Package
$v = [version]$p.Identity.Version
$p.Identity.Version = "$($v.Major).$($v.Minor).$($v.Build).0" # the Store wants the last number 0
$p.Identity.Name = $Name
$p.Identity.Publisher = $Publisher
$p.Properties.PublisherDisplayName = $PublisherName
$p.Properties.DisplayName = $DisplayName # Partner Center refuses a name that isn't reserved
# The capability, the virtualization switches and lists, and the comment about them.
$out = "//*[local-name()='Capability' and @Name='unvirtualizedResources'] | //*[local-name()='Properties']/*[contains(local-name(), 'WriteVirtualization')] | //*[local-name()='Properties']/comment()"
foreach ($n in @($xml.SelectNodes($out))) { $n.ParentNode.RemoveChild($n) | Out-Null }
$p.RemoveAttribute('xmlns:desktop6')
$p.RemoveAttribute('xmlns:virtualization')
$p.SetAttribute('IgnorableNamespaces', 'uap rescap com desktop')
if ($xml.OuterXml -match 'irtualiz') { throw "$path still mentions virtualization: $($Matches[0])" }
$xml.Save($path)
