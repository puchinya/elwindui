<#
.SYNOPSIS
    Native fixture window for tools/windows-ui-driver/tests/live-middle-click.ps1. Not used by the
    deterministic contract suite.

.DESCRIPTION
    -Role target: an ordinary activatable window that appends every middle-button down/up it
    receives to -Log (one line per event, client coordinates).
    -Role overlay: a topmost window that is shown without activation and never takes activation
    (WS_EX_NOACTIVATE | WS_EX_TOPMOST | WS_EX_TOOLWINDOW), used to cover part of the target while
    the target stays the foreground window.
#>
param(
    [Parameter(Mandatory = $true)][ValidateSet('target', 'overlay')][string]$Role,
    [Parameter(Mandatory = $true)][int]$Left,
    [Parameter(Mandatory = $true)][int]$Top,
    [Parameter(Mandatory = $true)][int]$Width,
    [Parameter(Mandatory = $true)][int]$Height,
    [string]$Log,
    [int]$LifetimeSeconds = 120
)

$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Windows.Forms, System.Drawing
[System.Windows.Forms.Application]::SetHighDpiMode([System.Windows.Forms.HighDpiMode]::PerMonitorV2) | Out-Null

if (-not ('ElwindUI.NoActivateForm' -as [type])) {
    $refs = @(
        [System.Windows.Forms.Form].Assembly.Location,
        [System.ComponentModel.Component].Assembly.Location,
        [System.Drawing.Color].Assembly.Location,
        [System.Drawing.Point].Assembly.Location
    ) | Select-Object -Unique
    Add-Type -ReferencedAssemblies $refs -TypeDefinition @"
namespace ElwindUI {
    public class NoActivateForm : System.Windows.Forms.Form {
        protected override bool ShowWithoutActivation { get { return true; } }
        protected override System.Windows.Forms.CreateParams CreateParams {
            get {
                var cp = base.CreateParams;
                cp.ExStyle |= 0x08000000 | 0x00000008 | 0x00000080; // NOACTIVATE | TOPMOST | TOOLWINDOW
                return cp;
            }
        }
    }
}
"@
}

if ($Role -eq 'overlay') {
    $form = New-Object ElwindUI.NoActivateForm
    $form.FormBorderStyle = 'None'
    $form.BackColor = [System.Drawing.Color]::DarkOrange
    $form.Text = 'elwindui-driver-live-overlay'
}
else {
    $form = New-Object System.Windows.Forms.Form
    $form.Text = 'elwindui-driver-live-target'
    $form.BackColor = [System.Drawing.Color]::SteelBlue
    $logPath = $Log
    $form.Add_MouseDown({ param($s, $e) if ($e.Button -eq 'Middle') { Add-Content -LiteralPath $logPath -Value "middle-down $($e.X) $($e.Y)" } })
    $form.Add_MouseUp({ param($s, $e) if ($e.Button -eq 'Middle') { Add-Content -LiteralPath $logPath -Value "middle-up $($e.X) $($e.Y)" } })
}
$form.StartPosition = 'Manual'
$form.Bounds = New-Object System.Drawing.Rectangle($Left, $Top, $Width, $Height)
$timer = New-Object System.Windows.Forms.Timer
$timer.Interval = [Math]::Max(1, $LifetimeSeconds) * 1000
$timer.Add_Tick({ $form.Close() })
$timer.Start()
[System.Windows.Forms.Application]::Run($form)
