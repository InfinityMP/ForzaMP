# Builds forzamp-overlay.dll with MSVC from Visual Studio: the ForzaMP launcher 4.0's overlay, the launcher's toasts and its
# overlay page in the game's frame, from its local API (src/v4, include/fi_overlay_v4.h), on the render and input hooks of
# dx12.cpp and input.cpp.
#   powershell -File overlay\build.ps1 [-Release] [-OutputDirectory DIR]
# Output: overlay\build\forzamp-overlay.dll
param([switch]$Release, [string]$OutputDirectory)
$ErrorActionPreference = 'Stop'
$here = $PSScriptRoot
$vs = & "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe" -latest -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath
if (-not $vs) { throw 'Visual Studio with the C++ tools was not found' }
$vcvars = Join-Path $vs 'VC\Auxiliary\Build\vcvars64.bat'
$out = if ($OutputDirectory) { [IO.Path]::GetFullPath($OutputDirectory) } else { Join-Path $here 'build' }
New-Item -ItemType Directory -Force $out, "$out\obj" | Out-Null
$opt = if ($Release) { '/O2 /DNDEBUG' } else { '/O2 /Zi' }
$imgui = "$here\third_party\imgui"
$mh = "$here\third_party\minhook"
$common = "/nologo /std:c++20 /utf-8 /EHsc /MT /W4 /permissive- $opt /DUNICODE /D_UNICODE /DWIN32_LEAN_AND_MEAN /DNOMINMAX"
# Source paths compiled into the DLL keep only what follows this folder: no machine path ships.
$trim = "/d1trimfile:`"$here\\`""
$includes = "/I`"$here\include`" /I`"$imgui`" /I`"$mh\include`""
$sources = @(
    "$here\src\v4\main_v4.cpp", "$here\src\v4\kit_v4.cpp", "$here\src\v4\toasts_v4.cpp", "$here\src\v4\overlay_v4.cpp", "$here\src\dx12.cpp", "$here\src\input.cpp",
    "$imgui\imgui.cpp", "$imgui\imgui_draw.cpp", "$imgui\imgui_tables.cpp", "$imgui\imgui_widgets.cpp",
    "$imgui\backends\imgui_impl_dx12.cpp", "$imgui\backends\imgui_impl_win32.cpp"
) | ForEach-Object { "`"$_`"" }
$csources = @("$mh\src\buffer.c", "$mh\src\hook.c", "$mh\src\trampoline.c", "$mh\src\hde\hde64.c") | ForEach-Object { "`"$_`"" }
$cmd = @"
call "$vcvars" >nul
cl /nologo /c /MT /O2 /W3 $trim /I"$mh\include" $($csources -join ' ') /Fo"$out\obj\\" || exit /b 1
rc /nologo /fo "$out\obj\fonts_v4.res" "$here\src\v4\fonts_v4.rc" || exit /b 1
cl $common $trim $includes /LD $($sources -join ' ') "$out\obj\fonts_v4.res" "$out\obj\buffer.obj" "$out\obj\hook.obj" "$out\obj\trampoline.obj" "$out\obj\hde64.obj" /Fo"$out\obj\\" /Fd"$out\obj\\" /Fe"$out\forzamp-overlay.dll" /link /DEBUG /PDBALTPATH:forzamp-overlay.pdb /OPT:REF /OPT:ICF user32.lib gdi32.lib ole32.lib winhttp.lib || exit /b 1
"@
$bat = Join-Path $out 'build.cmd'
Set-Content -Path $bat -Value $cmd -Encoding ascii
cmd /c "`"$bat`""
if ($LASTEXITCODE -ne 0) { throw "build failed ($LASTEXITCODE)" }
Get-Item "$out\forzamp-overlay.dll" | Select-Object Name, Length