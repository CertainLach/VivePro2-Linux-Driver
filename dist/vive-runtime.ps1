#Requires -RunAsAdministrator
[CmdletBinding()]
param(
	[switch]$Enable
)

$ErrorActionPreference = "Stop"
$ServiceName = "VIVE Runtime Service"

function Stop-HtcRuntimeProcesses {
	Get-CimInstance Win32_Process |
		Where-Object { $_.Name -match "^(Vive|vive|WaveConsole)" } |
		ForEach-Object { Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }
}

if ($Enable) {
	Set-Service -Name $ServiceName -StartupType Automatic
	Start-Service -Name $ServiceName
	Write-Host "VIVE Runtime Service restored to Automatic startup."
	Write-Host "Run dist/install.ps1 -Restore before using the HTC driver again."
} else {
	Set-Service -Name $ServiceName -StartupType Disabled
	Stop-Service -Name $ServiceName -Force -ErrorAction SilentlyContinue
	Stop-HtcRuntimeProcesses
	Write-Host "VIVE Runtime Service and HTC runtime processes are stopped."
	Write-Host "The service will remain disabled when the link box is power-cycled."
	Write-Host "Run this script with -Enable to restore HTC runtime startup."
}
