[CmdletBinding()]
param(
	[switch]$Restore,
	[string]$SteamVR = "${env:ProgramFiles(x86)}\Steam\steamapps\common\SteamVR",
	[string]$Target = (Join-Path $env:ProgramW6432 "VivePro2-Driver"),
	[string]$OriginalDriver = ""
)

$ErrorActionPreference = "Stop"
$Source = Split-Path -Parent $PSCommandPath
$VrPathReg = Join-Path $SteamVR "bin\win64\vrpathreg.exe"
if (-not (Test-Path -LiteralPath $VrPathReg)) {
	throw "vrpathreg.exe not found at $VrPathReg"
}
if (-not $OriginalDriver) {
	$OriginalDriver = Join-Path (Split-Path -Parent $SteamVR) "VIVEDriver\App\ViveVRRuntime\ViveVR_openvr_driver\ViveVR"
}

# Installing into Program Files needs admin rights. The Setup.exe path is already
# elevated; a direct run (e.g. from a source checkout) may not be, so relaunch
# ourselves elevated. -Restore is invoked by the (elevated) uninstaller and never
# relaunches.
if (-not $Restore) {
	$id = [Security.Principal.WindowsIdentity]::GetCurrent()
	$principal = New-Object Security.Principal.WindowsPrincipal($id)
	if (-not $principal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) {
		Start-Process powershell -Verb RunAs -ArgumentList @('-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', "`"$PSCommandPath`"")
		return
	}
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
	$OriginalRegistered = $false
	foreach ($Driver in @(Get-ViveDrivers)) {
		if ([IO.Path]::GetFullPath($Driver) -ieq [IO.Path]::GetFullPath($OriginalDriver)) {
			$OriginalRegistered = $true
		}
	}
	if (-not $OriginalRegistered) {
		& $VrPathReg adddriver $OriginalDriver
		if ($LASTEXITCODE -ne 0) {
			throw "Failed to restore $OriginalDriver"
		}
	}
	Write-Host "HTC viveVR driver restored. If disabled, run vive-runtime.ps1 -Enable before starting VIVE Console."
	return
}

$DriverDll = Join-Path $Source "bin\win64\driver_viveVR.dll"
if (-not (Test-Path -LiteralPath $DriverDll)) {
	throw "Windows driver not found. Run dist/build-windows.ps1 first."
}

# Stop SteamVR so the driver DLL is not locked while it is being replaced.
Get-Process -Name 'vrserver', 'vrcompositor', 'vrstartup' -ErrorAction SilentlyContinue |
	ForEach-Object { try { Stop-Process -Id $_.Id -Force -ErrorAction Stop } catch { } }

New-Item -ItemType Directory -Path (Join-Path $Target "bin") -Force | Out-Null
Copy-Item -LiteralPath (Join-Path $Source "driver.vrdrivermanifest") -Destination $Target -Force
Copy-Item -LiteralPath (Join-Path $Source "bin\win64") -Destination (Join-Path $Target "bin") -Recurse -Force
Copy-Item -LiteralPath (Join-Path $Source "resources") -Destination $Target -Recurse -Force
Copy-Item -LiteralPath $PSCommandPath -Destination $Target -Force
Copy-Item -LiteralPath (Join-Path $Source "vive-runtime.ps1") -Destination $Target -Force
$Exe = Join-Path $Source "switch-gui.exe"
if (Test-Path -LiteralPath $Exe) {
	Copy-Item -LiteralPath $Exe -Destination $Target -Force
}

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
Write-Host "Vive Pro 2 driver installed at $Target. Start SteamVR with VIVE Console closed."
Write-Host "Use the 'Vive Pro 2 Driver Switcher' Start Menu entry (or $Target\switch-gui.exe) to swap between this driver and HTC later."