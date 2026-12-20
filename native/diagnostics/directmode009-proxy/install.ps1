[CmdletBinding()]
param(
	[switch]$Restore,
	[string]$SteamVR = "${env:ProgramFiles(x86)}\Steam\steamapps\common\SteamVR",
	[string]$SourceDriver = "${env:ProgramFiles(x86)}\Steam\steamapps\common\VIVEDriver\App\ViveVRRuntime\ViveVR_openvr_driver\ViveVR",
	[string]$Target = (Join-Path $env:LOCALAPPDATA "VivePro2-DirectMode009"),
	[string]$OriginalDll = ""
)

$ErrorActionPreference = "Stop"
$Source = Split-Path -Parent $PSCommandPath
$VrPathReg = Join-Path $SteamVR "bin\win64\vrpathreg.exe"
if (-not (Test-Path -LiteralPath $VrPathReg)) {
	throw "vrpathreg.exe not found at $VrPathReg"
}

function Get-ViveDrivers {
	& $VrPathReg show | ForEach-Object {
		if ($_ -match '^\s*viveVR\s*:\s*(.+?)\s*$') {
			$Matches[1]
		}
	}
}

if ($Restore) {
	foreach ($Driver in @(Get-ViveDrivers)) {
		if ([IO.Path]::GetFullPath($Driver) -ieq [IO.Path]::GetFullPath($Target)) {
			& $VrPathReg removedriver $Driver
			if ($LASTEXITCODE -ne 0) {
				throw "Failed to unregister $Driver"
			}
		}
	}
	& $VrPathReg adddriver $SourceDriver
	if ($LASTEXITCODE -ne 0) {
		throw "Failed to restore $SourceDriver"
	}
	Write-Host "HTC viveVR driver restored. Restart SteamVR and VIVE Console."
	return
}

$Running = Get-Process vrserver,vrcompositor,ViveVRServer,ViveVRCompositor -ErrorAction SilentlyContinue | Where-Object { $_.HandleCount -gt 0 }
if ($Running) {
	throw "Close SteamVR and VIVE Console before installing the proxy"
}
$ProxyDll = Join-Path $Source "bin\driver_viveVR.dll"
if (-not (Test-Path -LiteralPath $ProxyDll)) {
	throw "Proxy DLL not found. Run native/diagnostics/directmode009-proxy/build.ps1 first."
}
if (-not $OriginalDll) {
	$OriginalDll = Join-Path $SourceDriver "bin\win64\driver_viveVR.dll"
}
$ExpectedHash = "E9E4DFA233DAD16C066ADD2194F087BC75837DF00E9E13A7215EDA4793F8E0BB"
$ActualHash = (Get-FileHash -LiteralPath $OriginalDll -Algorithm SHA256).Hash
if ($ActualHash -ne $ExpectedHash) {
	throw "Unsupported original driver hash $ActualHash. Supply the matching original with -OriginalDll."
}

$TargetBin = Join-Path $Target "bin\win64"
$RealBin = Join-Path $Target "real\bin\win64"
New-Item -ItemType Directory -Path $TargetBin,$RealBin -Force | Out-Null
Copy-Item -LiteralPath (Join-Path $SourceDriver "driver.vrdrivermanifest") -Destination $Target -Force
if (Test-Path -LiteralPath (Join-Path $SourceDriver "resources")) {
	Copy-Item -LiteralPath (Join-Path $SourceDriver "resources") -Destination $Target -Recurse -Force
}
Copy-Item -LiteralPath $OriginalDll -Destination (Join-Path $RealBin "driver_viveVR_real.dll") -Force
Copy-Item -LiteralPath (Join-Path $SourceDriver "bin\win64\ViveVR_api.dll") -Destination $RealBin -Force
Copy-Item -LiteralPath $ProxyDll -Destination (Join-Path $TargetBin "driver_viveVR.dll") -Force
Copy-Item -LiteralPath $PSCommandPath -Destination $Target -Force

foreach ($Driver in @(Get-ViveDrivers)) {
	& $VrPathReg removedriver $Driver
	if ($LASTEXITCODE -ne 0) {
		throw "Failed to unregister $Driver"
	}
}
& $VrPathReg adddriver $Target
if ($LASTEXITCODE -ne 0) {
	throw "Failed to register $Target"
}
Write-Host "DirectMode 009 proxy installed at $Target. Start SteamVR."
