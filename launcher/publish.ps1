# Publishes the launcher as it ships (launcher/docs/UPDATES.md, "The release"):
#   <Out>\forzamp.exe              single file, self-contained, compressed: every managed assembly inside it
#   <Out>\*.dll                  the native libraries beside it (WPF's *_cor3.dll, D3DCompiler): a portable
#                                launcher writes nothing outside its folder, so nothing is unpacked into %TEMP%\.net
#                                at start. The release zip carries them; the update helper swaps them with the exe.
#   <Out>\updater.exe            the update helper, Native AOT (needs Visual Studio's C++ x64 tools to link)
#   <Out>\i18n\, licenses\, forzamp-launcher.png, CHANGELOG.md
#   <Out>\server\forzamp-server.exe the player-hosted server ("Host online"; docs/design/PLAYER_HOSTED.md §4.1), built
#                                first from server/ of this repository:
#                                cargo build --release --target x86_64-pc-windows-msvc -p fi-node
# The hook (winmm.dll) and the overlay (forzamp-overlay.dll) are built from hook/ and overlay/ of this repository.
#
#   .\publish.ps1 -Out C:\tmp\forzamp            .\publish.ps1 -Out C:\tmp\forzamp -Version 1.5.0 -ArtifactsPath C:\tmp\obj
param(
    [Parameter(Mandatory)][string]$Out, [string]$Version, [string]$ArtifactsPath)
$ErrorActionPreference = 'Stop'
$root = $PSScriptRoot
$common = @('-c', 'Release', '-r', 'win-x64', '-p:DebugType=None', '-p:DebugSymbols=false', '-v', 'q', '-nologo', '-o', $Out)
if ($Version) { $common += "-p:Version=$Version" }
if ($ArtifactsPath) { $common += @('--artifacts-path', $ArtifactsPath) }

# The native libraries stay beside the exe (IncludeNativeLibrariesForSelfExtract=false): nothing is written outside
# the launcher's folder. A native library of an earlier publish that this one no longer has would be left there.
dotnet publish "$root/src/ForzaMP.App" --self-contained true -p:PublishSingleFile=true -p:IncludeNativeLibrariesForSelfExtract=false -p:EnableCompressionInSingleFile=true @common
if ($LASTEXITCODE -ne 0) { throw 'launcher publish failed' }
# The changelog is built into the exe (the What's New page); this loose copy beside it wins when it is there.
Copy-Item -LiteralPath "$root/CHANGELOG.md" -Destination (Join-Path $Out 'CHANGELOG.md') -Force

# The server "Host online" starts (ForzaMP.Core/Servers/ServerHost.cs: <launcher>\server\forzamp-server.exe).
$server = Join-Path $root '..\target\x86_64-pc-windows-msvc\release\forzamp-server.exe'
if (-not (Test-Path -LiteralPath $server)) { throw "forzamp-server.exe is not built: cargo build --release --target x86_64-pc-windows-msvc -p fi-node (expected at $server)" }
New-Item -ItemType Directory -Force (Join-Path $Out 'server') | Out-Null
Copy-Item -LiteralPath $server -Destination (Join-Path $Out 'server\forzamp-server.exe') -Force

# The native link looks vswhere.exe up on PATH (as in ForzaMP Launcher's build.ps1).
$vsInstaller = Join-Path ${env:ProgramFiles(x86)} 'Microsoft Visual Studio\Installer'
if (-not (Test-Path -LiteralPath (Join-Path $vsInstaller 'vswhere.exe'))) { throw 'the update helper (Native AOT) needs Visual Studio with the C++ x64 tools' }
$pathBefore = $env:PATH
$env:PATH = "$vsInstaller;$env:PATH"
try {
    dotnet publish "$root/src/ForzaMP.Updater" @common
    if ($LASTEXITCODE -ne 0) { throw 'update helper publish failed' }
} finally { $env:PATH = $pathBefore }

Get-ChildItem -LiteralPath $Out -Recurse -File | ForEach-Object { '{0,12:N0}  {1}' -f $_.Length, $_.FullName.Substring((Resolve-Path $Out).Path.Length + 1) }
