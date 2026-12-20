#Requires -RunAsAdministrator
[CmdletBinding()]
param(
	[int]$HoldSeconds = 45,
	[ValidateSet("InitOnly", "ServerOnly", "ServerService", "DirectMode")]
	[string]$Mode = "DirectMode"
)

$ErrorActionPreference = "Stop"
$Source = Split-Path -Parent $PSCommandPath
$Probe = Join-Path $Source "bin\hvr-init-probe.exe"
if ($Mode -eq "DirectMode") {
	$DirectProbe = Join-Path $Source "build\ViveVRCompositor.exe"
	Copy-Item $Probe $DirectProbe -Force
	$Probe = $DirectProbe
}
$ApiPath = "C:\Program Files (x86)\Steam\steamapps\common\VIVEDriver\App\ViveVRRuntime\ViveVR_openvr_driver\ViveVR\bin\win64\ViveVR_api.dll"
$ServiceName = "VIVE Runtime Service"
$ServiceWasRunning = (Get-Service -Name $ServiceName).Status -eq "Running"
$Watchdog = $null

function Get-ViveProcesses {
	Get-CimInstance Win32_Process |
		Where-Object { $_.Name -match "^(Vive|vive|vr|steamvr)" } |
		Select-Object Name,ProcessId,ParentProcessId,ExecutablePath,CommandLine
}

try {
	if ($ServiceWasRunning) {
		Stop-Service -Name $ServiceName -Force
	}
	Get-ViveProcesses | ForEach-Object {
		Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue
	}
	Start-Sleep -Seconds 4

	$Remaining = @(Get-ViveProcesses)
	Write-Host "Processes before HVR_Init:"
	if ($Remaining.Count -eq 0) {
		Write-Host "  none"
	} else {
		$Remaining | Format-List
	}

	$ApplicationType = if ($Mode -eq "DirectMode") { 20 } else { 3 }
	$ProbeFlag = if ($Mode -eq "DirectMode") { "--direct-startup" } else { "--init-only" }
	$UseService = $Mode -eq "ServerService" -or $Mode -eq "DirectMode"
	if ($UseService) {
		Start-Service -Name $ServiceName
		Start-Sleep -Seconds 2
		Write-Host "VIVE Runtime Service is allowed for this run."
	}

	$Watchdog = Start-Job -ArgumentList $ServiceName,$Mode,($HoldSeconds + 60),$Probe -ScriptBlock {
		param($ServiceName, $Mode, $TimeoutSeconds, $ProbePath)
		$Suppressed = @{}
		$Timer = [System.Diagnostics.Stopwatch]::StartNew()
		$UseService = $Mode -eq "ServerService" -or $Mode -eq "DirectMode"
		while ($Timer.Elapsed.TotalSeconds -lt $TimeoutSeconds) {
			if (-not $UseService -and (Get-Service -Name $ServiceName).Status -ne "Stopped") {
				Stop-Service -Name $ServiceName -Force -ErrorAction SilentlyContinue
			}
			$Processes = Get-CimInstance Win32_Process | Where-Object {
				$_.Name -match "^(Vive|vive|vr|steamvr)" -and $_.ExecutablePath -ne $ProbePath
			}
			if ($Mode -eq "ServerOnly") {
				$Processes = $Processes | Where-Object { $_.Name -ne "ViveVRServer.exe" }
			} elseif ($UseService) {
				$Processes = $Processes | Where-Object {
					$_.Name -ne "ViveVRServer.exe" -and $_.Name -ne "ViveAgentService.exe"
				}
			}
			$Processes | ForEach-Object {
				$Suppressed[$_.Name] = $true
				Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue
			}
			Start-Sleep -Milliseconds 250
		}
		$Suppressed.Keys | Sort-Object
	}

	Write-Host "Running $ProbeFlag in $Mode mode."
	Write-Host "Check the headset now; the probe runs for $HoldSeconds seconds after initialization returns."
	& $Probe $ApiPath "$ApplicationType" "$HoldSeconds" "$ProbeFlag"
	$ExitCode = $LASTEXITCODE
	Write-Host "Probe exit code: $ExitCode"

	Stop-Job $Watchdog
	$SuppressedNames = @(Receive-Job $Watchdog)
	Write-Host "HTC processes suppressed during isolation: $($SuppressedNames -join ', ')"
	if ($ExitCode -ne 0) {
		throw "Probe failed with exit code $ExitCode"
	}
} finally {
	if ($null -ne $Watchdog) {
		Stop-Job $Watchdog -ErrorAction SilentlyContinue
		Remove-Job $Watchdog -Force -ErrorAction SilentlyContinue
	}
	if (-not $ServiceWasRunning -and (Get-Service -Name $ServiceName).Status -ne "Stopped") {
		Stop-Service -Name $ServiceName -Force -ErrorAction SilentlyContinue
	}
	Get-ViveProcesses | ForEach-Object {
		Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue
	}
	if ($ServiceWasRunning) {
		Start-Service -Name $ServiceName
	}
}
