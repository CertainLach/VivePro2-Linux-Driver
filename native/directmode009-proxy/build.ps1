[CmdletBinding()]
param()

$ErrorActionPreference = "Stop"
$Source = Split-Path -Parent $PSCommandPath
$VsWhere = "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe"
$VsInstall = & $VsWhere -latest -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath
if (-not $VsInstall) {
	throw "Visual Studio C++ build tools were not found"
}
Import-Module (Join-Path $VsInstall "Common7\Tools\Microsoft.VisualStudio.DevShell.dll")
Enter-VsDevShell -VsInstallPath $VsInstall -SkipAutomaticLocation -DevCmdArguments "-arch=x64 -host_arch=x64" | Out-Null

$BuildDir = Join-Path $Source "build"
$OutputDir = Join-Path $Source "bin"
New-Item -ItemType Directory -Path $BuildDir,$OutputDir -Force | Out-Null
$OutputDll = Join-Path $OutputDir "driver_viveVR.dll"
$SourceFile = Join-Path $Source "proxy.cpp"
$DefFile = Join-Path $Source "proxy.def"
Push-Location $BuildDir
try {
	& cl.exe /nologo /std:c++17 /EHsc /O2 /MD /W4 /permissive- /LD $SourceFile /link "/DEF:$DefFile" "/OUT:$OutputDll"
	if ($LASTEXITCODE -ne 0) {
		throw "MSVC build failed with exit code $LASTEXITCODE"
	}
	Write-Host "DirectMode 009 proxy built at $OutputDll"
} finally {
	Pop-Location
}
