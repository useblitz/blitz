# Puts the pinned OpenConsole and its conpty.dll into each given folder, beside blitz-server.exe,
# which then uses them instead of the ConPTY built into Windows.
#
# A server that is already running keeps the conpty.dll it loaded but would start the new
# OpenConsole.exe, so raise VERSION in crates/blitz-ipc/src/protocol.rs along with $version.
param([Parameter(Mandatory, ValueFromRemainingArguments)][string[]] $Destination)

$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
Add-Type -AssemblyName System.IO.Compression.FileSystem

$version = '1.25.261218001'
$sha256 = '86E2D70F26646B6D717471D31D3C66651DE9C2D96FD3E893A798E1682C9054ED'
$url = "https://api.nuget.org/v3-flatcontainer/microsoft.windows.console.conpty/$version/microsoft.windows.console.conpty.$version.nupkg"
# Blitz releases Windows builds for x64 only.
$files = @{
    'conpty.dll'      = 'runtimes/win-x64/native/conpty.dll'
    'OpenConsole.exe' = 'build/native/runtimes/x64/OpenConsole.exe'
}

$root = Split-Path $PSScriptRoot
$package = Join-Path $root "target\conpty\$version.nupkg"
if (-not (Test-Path $package) -or (Get-FileHash $package -Algorithm SHA256).Hash -ne $sha256) {
    New-Item -ItemType Directory -Force (Split-Path $package) | Out-Null
    [Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12
    Invoke-WebRequest $url -OutFile $package -UseBasicParsing
    if ((Get-FileHash $package -Algorithm SHA256).Hash -ne $sha256) {
        Remove-Item $package
        throw "the ConPTY package does not match its pinned SHA-256"
    }
}

$zip = [IO.Compression.ZipFile]::OpenRead($package)
try {
    foreach ($folder in $Destination) {
        $folder = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($folder)
        New-Item -ItemType Directory -Force $folder | Out-Null
        foreach ($name in $files.Keys) {
            $source = Join-Path (Split-Path $package) $name
            $target = Join-Path $folder $name
            [IO.Compression.ZipFileExtensions]::ExtractToFile($zip.GetEntry($files[$name]), $source, $true)
            # An unchanged file may be in use by a running server, so it is left alone.
            if (-not (Test-Path $target) -or
                (Get-FileHash $source).Hash -ne (Get-FileHash $target).Hash) {
                Copy-Item $source $target -Force
            }
        }
        Copy-Item (Join-Path $PSScriptRoot 'OpenConsole-LICENSE.txt') $folder -Force
    }
} finally {
    $zip.Dispose()
}
