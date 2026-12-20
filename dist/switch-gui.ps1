#requires -version 5
<#
.SYNOPSIS
    Vive Pro 2 driver switcher - a small GUI to swap the active SteamVR HMD driver
    between the Vive Pro 2 replacement driver and HTC's viveVR driver.

.DESCRIPTION
    Reuses the same vrpathreg registration logic, install paths, and VIVE Runtime
    Service handling as install.ps1 and vive-runtime.ps1. Swapping the driver only
    changes SteamVR's registration (both drivers stay on disk); it does not copy files.

    Requires administrator rights, because switching also toggles the HTC
    "VIVE Runtime Service" (via vive-runtime.ps1). If not already elevated, the GUI
    relaunches itself elevated.

.NOTES
    Launch with Switch.bat (double-click) or:
        powershell -NoProfile -ExecutionPolicy Bypass -STA -File switch-gui.ps1
#>
[CmdletBinding()]
param(
    [string]$Target = (Join-Path $env:LOCALAPPDATA 'VivePro2-Driver'),
    [string]$SteamVR = "${env:ProgramFiles(x86)}\Steam\steamapps\common\SteamVR",
    [string]$HtcDriver = ''
)

$ErrorActionPreference = 'Stop'

# ---------------------------------------------------------------------------
# Paths / constants (kept in sync with install.ps1 and vive-runtime.ps1)
# ---------------------------------------------------------------------------
$VrPathReg  = Join-Path $SteamVR 'bin\win64\vrpathreg.exe'
$ServiceName = 'VIVE Runtime Service'
if (-not $HtcDriver) {
    $HtcDriver = Join-Path (Split-Path -Parent $SteamVR) 'VIVEDriver\App\ViveVRRuntime\ViveVR_openvr_driver\ViveVR'
}
$RuntimeScript = Join-Path $PSScriptRoot 'vive-runtime.ps1'

# ---------------------------------------------------------------------------
# Logic (kept separate from the GUI so it can be exercised without a window)
# ---------------------------------------------------------------------------
function Test-IsAdmin {
    $id = [Security.Principal.WindowsIdentity]::GetCurrent()
    (New-Object Security.Principal.WindowsPrincipal($id)).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
}

function Get-ViveDrivers {
    if (-not (Test-Path -LiteralPath $VrPathReg)) { return @() }
    & $VrPathReg show 2>$null | ForEach-Object {
        if ($_ -match '^\s*viveVR\s*:\s*(.+?)\s*$') { $Matches[1] }
    }
}

function Get-ServiceState {
    try {
        $svc = Get-Service -Name $ServiceName -ErrorAction Stop
        [pscustomobject]@{ Exists = $true; Status = [string]$svc.Status; StartType = [string]$svc.StartType }
    } catch {
        [pscustomobject]@{ Exists = $false; Status = $null; StartType = $null }
    }
}

function Test-SteamVrRunning {
    @(Get-Process -Name 'vrserver', 'vrcompositor', 'vrstartup' -ErrorAction SilentlyContinue).Count -gt 0
}

function Stop-SteamVr {
    $procs = Get-Process -Name 'vrserver', 'vrcompositor', 'vrstartup' -ErrorAction SilentlyContinue
    foreach ($p in $procs) {
        try { Stop-Process -Id $p.Id -Force -ErrorAction Stop } catch { }
    }
}

# Removes every registered viveVR driver, then registers $path. Returns log lines.
function Set-ActiveDriver {
    param([Parameter(Mandatory)] [string]$Path, [Parameter(Mandatory)] [string]$Want)
    $log = New-Object System.Collections.Generic.List[string]
    if (-not (Test-Path -LiteralPath $VrPathReg)) { throw "vrpathreg.exe not found at $VrPathReg" }

    foreach ($d in @(Get-ViveDrivers)) {
        & $VrPathReg removedriver $d
        if ($LASTEXITCODE -ne 0) { throw "vrpathreg removedriver failed (exit $LASTEXITCODE) for: $d" }
        $log.Add("unregistered viveVR: $d")
    }
    & $VrPathReg adddriver $Path
    if ($LASTEXITCODE -ne 0) { throw "vrpathreg adddriver failed (exit $LASTEXITCODE) for: $Path" }
    $log.Add("registered viveVR: $Path")

    # Verify
    $active = @(Get-ViveDrivers)
    if ($active.Count -eq 0) { throw 'no viveVR driver is registered after the swap' }
    $log.Add("active viveVR now: $($active -join ', ')")
    return $log
}

# Toggles the HTC VIVE Runtime Service by reusing vive-runtime.ps1.
function Set-HtcService {
    param([bool]$Enable)
    $log = New-Object System.Collections.Generic.List[string]
    if (-not (Test-Path -LiteralPath $RuntimeScript)) {
        $log.Add("vive-runtime.ps1 not found next to the GUI; skipping service change.")
        return $log
    }
    try {
        if ($Enable) { & $RuntimeScript -Enable } else { & $RuntimeScript }
        $log.Add("VIVE Runtime Service $(if ($Enable) { 'enabled (Automatic + started)' } else { 'disabled' }).")
    } catch {
        $log.Add("service change failed: $($_.Exception.Message)")
    }
    return $log
}

function Invoke-Switch {
    param([Parameter(Mandatory)] [ValidateSet('vivepro2', 'htc')] [string]$To)
    $log = New-Object System.Collections.Generic.List[string]
    $stamp = { param($m) "{0:HH:mm:ss}  {1}" -f (Get-Date), $m }

    if ($To -eq 'vivepro2') {
        if (-not (Test-Path -LiteralPath (Join-Path $Target 'driver.vrdrivermanifest'))) {
            throw "Vive Pro 2 driver is not installed at $Target. Run install.ps1 (or the installer) first."
        }
    } else {
        if (-not (Test-Path -LiteralPath $HtcDriver)) {
            throw "HTC viveVR driver not found at $HtcDriver. Cannot switch to HTC."
        }
    }

    if (Test-SteamVrRunning) {
        $log.Add('stopping SteamVR...')
        Stop-SteamVr
        Start-Sleep -Milliseconds 800
    }

    $want = if ($To -eq 'vivepro2') { $Target } else { $HtcDriver }
    $log.Add("switching to $($To.ToUpper())...")
    foreach ($line in (Set-ActiveDriver -Path $want -Want $To)) { $log.Add((& $stamp $line)) }

    # Toggle the HTC service: disable when on Vive Pro 2, enable when on HTC.
    foreach ($line in (Set-HtcService -Enable ($To -eq 'htc'))) { $log.Add((& $stamp $line)) }

    $log.Add((& $stamp 'done. start SteamVR to use the new driver.'))
    return $log
}

# ---------------------------------------------------------------------------
# Elevation: relaunch elevated if not already admin
# ---------------------------------------------------------------------------
if (-not (Test-IsAdmin)) {
    try {
        Start-Process powershell -Verb RunAs -ErrorAction Stop -ArgumentList @(
            '-NoProfile', '-ExecutionPolicy', 'Bypass', '-STA', '-File', "`"$PSCommandPath`""
        )
    } catch {
        # UAC declined: this instance cannot switch drivers; inform and stop.
        Add-Type -AssemblyName System.Windows.Forms
        [System.Windows.Forms.MessageBox]::Show(
            'Administrator rights are required to switch SteamVR drivers.',
            'Vive Pro 2 Driver Switcher', 'OK', 'Warning') | Out-Null
    }
    # The elevated relaunch (if any) runs independently; this instance steps aside.
    exit
}

# ---------------------------------------------------------------------------
# GUI
# ---------------------------------------------------------------------------
Add-Type -AssemblyName System.Windows.Forms
Add-Type -AssemblyName System.Drawing
[System.Windows.Forms.Application]::EnableVisualStyles()

$elevated = Test-IsAdmin

$form = New-Object System.Windows.Forms.Form
$form.Text = 'Vive Pro 2 Driver Switcher'
$form.StartPosition = 'CenterScreen'
$form.FormBorderStyle = 'FixedSingle'
$form.MaximizeBox = $false
$form.MinimizeBox = $false
$form.ClientSize = New-Object System.Drawing.Size(560, 470)
$form.Font = New-Object System.Drawing.Font('Segoe UI', 9)

$lblTitle = New-Object System.Windows.Forms.Label
$lblTitle.Text = 'Active SteamVR headset driver'
$lblTitle.AutoSize = $true
$lblTitle.Font = New-Object System.Drawing.Font('Segoe UI', 11, [System.Drawing.FontStyle]::Bold)
$lblTitle.Location = New-Object System.Drawing.Point(12, 12)
$form.Controls.Add($lblTitle)

$txtStatus = New-Object System.Windows.Forms.TextBox
$txtStatus.ReadOnly = $true
$txtStatus.Multiline = $true
$txtStatus.ScrollBars = 'Vertical'
$txtStatus.Location = New-Object System.Drawing.Point(12, 40)
$txtStatus.Size = New-Object System.Drawing.Size(536, 96)
$txtStatus.BackColor = [System.Drawing.SystemColors]::Window
$form.Controls.Add($txtStatus)

$grpLog = New-Object System.Windows.Forms.GroupBox
$grpLog.Text = 'Log'
$grpLog.Location = New-Object System.Drawing.Point(12, 144)
$grpLog.Size = New-Object System.Drawing.Size(536, 232)
$form.Controls.Add($grpLog)

$txtLog = New-Object System.Windows.Forms.TextBox
$txtLog.ReadOnly = $true
$txtLog.Multiline = $true
$txtLog.ScrollBars = 'Vertical'
$txtLog.Dock = 'Fill'
$grpLog.Controls.Add($txtLog)

$btnVive = New-Object System.Windows.Forms.Button
$btnVive.Text = 'Switch to Vive Pro 2'
$btnVive.Location = New-Object System.Drawing.Point(12, 388)
$btnVive.Size = New-Object System.Drawing.Size(170, 34)
$form.Controls.Add($btnVive)

$btnHtc = New-Object System.Windows.Forms.Button
$btnHtc.Text = 'Switch to HTC'
$btnHtc.Location = New-Object System.Drawing.Point(192, 388)
$btnHtc.Size = New-Object System.Drawing.Size(170, 34)
$form.Controls.Add($btnHtc)

$btnRefresh = New-Object System.Windows.Forms.Button
$btnRefresh.Text = 'Refresh'
$btnRefresh.Location = New-Object System.Drawing.Point(372, 388)
$btnRefresh.Size = New-Object System.Drawing.Size(90, 34)
$form.Controls.Add($btnRefresh)

$chkAdmin = New-Object System.Windows.Forms.CheckBox
$chkAdmin.Text = 'Running with administrator rights'
$chkAdmin.AutoSize = $true
$chkAdmin.Enabled = $false
$chkAdmin.Checked = $elevated
$chkAdmin.Location = New-Object System.Drawing.Point(472, 396)
$form.Controls.Add($chkAdmin)

$script:LogLines = New-Object System.Collections.Generic.List[string]

function Write-Log {
    param([string]$Message)
    $script:LogLines.Add(('{0:HH:mm:ss}  {1}' -f (Get-Date), $Message))
    $txtLog.Text = ($script:LogLines -join "`r`n")
    $txtLog.SelectionStart = $txtLog.Text.Length
    $txtLog.ScrollToCaret()
}

function Update-Status {
    $drivers = @(Get-ViveDrivers)
    $lines = New-Object System.Collections.Generic.List[string]
    if ($drivers.Count -eq 0) {
        $lines.Add('viveVR: (none registered)')
    } else {
        foreach ($d in $drivers) {
            if ([IO.Path]::GetFullPath($d) -ieq [IO.Path]::GetFullPath($Target)) {
                $lines.Add("viveVR: Vive Pro 2 driver  ($d)")
            } elseif ([IO.Path]::GetFullPath($d) -ieq [IO.Path]::GetFullPath($HtcDriver)) {
                $lines.Add("viveVR: HTC viveVR  ($d)")
            } else {
                $lines.Add("viveVR: $d")
            }
        }
    }
    $svc = Get-ServiceState
    if ($svc.Exists) {
        $lines.Add("VIVE Runtime Service: $($svc.Status) / startup $($svc.StartType)")
    } else {
        $lines.Add('VIVE Runtime Service: not installed')
    }
    $lines.Add("Vive Pro 2 installed: $(Test-Path -LiteralPath (Join-Path $Target 'driver.vrdrivermanifest'))")
    $lines.Add("HTC driver found: $(Test-Path -LiteralPath $HtcDriver)")
    $txtStatus.Text = ($lines -join "`r`n")
}

function Invoke-SwitchGui {
    param([Parameter(Mandatory)] [string]$To)
    if (-not $elevated) {
        [System.Windows.Forms.MessageBox]::Show(
            'Not running as administrator. Switching requires admin rights (it toggles the HTC service). Close and relaunch from an elevated prompt, or use Switch.bat which self-elevates.',
            'Administrator required', 'OK', 'Warning') | Out-Null
        return
    }
    $confirm = [System.Windows.Forms.MessageBox]::Show(
        "Switch the active SteamVR driver to $($To.ToUpper())?`n`nSteamVR will be stopped if running.",
        'Confirm switch', 'Yes', 'No', 'Question')
    if ($confirm -ne [System.Windows.Forms.DialogResult]::Yes) { return }

    $btnVive.Enabled = $false
    $btnHtc.Enabled = $false
    $btnRefresh.Enabled = $false
    try {
        foreach ($line in (Invoke-Switch -To $To)) { Write-Log $line }
    } catch {
        Write-Log "ERROR: $($_.Exception.Message)"
    } finally {
        $btnVive.Enabled = $true
        $btnHtc.Enabled = $true
        $btnRefresh.Enabled = $true
        Update-Status
    }
}

$btnVive.Add_Click({ Invoke-SwitchGui -To 'vivepro2' })
$btnHtc.Add_Click({ Invoke-SwitchGui -To 'htc' })
$btnRefresh.Add_Click({ $script:LogLines.Clear(); $txtLog.Text = ''; Update-Status })

Update-Status
[void][System.Windows.Forms.Application]::Run($form)
