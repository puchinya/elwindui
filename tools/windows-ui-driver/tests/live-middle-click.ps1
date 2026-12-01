<#
.SYNOPSIS
    Host-context native self-test for `point-click --button middle` (Issue #353). Requires an
    unlocked interactive desktop, a normal non-elevated user, and no agent sandbox; it is NOT part
    of the deterministic contract suite (tests/driver-contract.ps1).

.DESCRIPTION
    1. normal:  a middle click at the centre of a fixture target window must succeed and the
                target itself must log exactly one middle-down and one middle-up.
    2. covered: a non-activating topmost overlay covers that point while the target stays the
                foreground window. The driver must refuse with environment_blocker before
                injection, and the target must log nothing new.

    Prints one JSON summary and exits 0 only when both scenarios pass. This proves the driver's
    hit-test guard on this host; it does not claim the OS input routing is guaranteed everywhere.
#>
param([string]$EvidenceDir)

$ErrorActionPreference = 'Stop'
$Driver = Join-Path $PSScriptRoot '..\windows-ui-driver.ps1'
$Fixture = Join-Path $PSScriptRoot 'live-fixture-window.ps1'
$pwshPath = (Get-Process -Id $PID).Path
if (-not $EvidenceDir) { $EvidenceDir = Join-Path $env:TEMP ("elwindui-live-middle-{0}" -f [guid]::NewGuid()) }
New-Item -ItemType Directory -Force -Path $EvidenceDir | Out-Null
$log = Join-Path $EvidenceDir 'target-events.log'
Set-Content -LiteralPath $log -Value $null

function Invoke-DriverJson {
    param([string[]]$DriverArgs)
    $out = & $pwshPath -NoProfile -File $Driver @DriverArgs 2>$null
    return ($out -join "`n") | ConvertFrom-Json
}

function Wait-FixtureWindow {
    param([System.Diagnostics.Process]$Process)
    $deadline = [DateTime]::UtcNow.AddSeconds(20)
    while ([DateTime]::UtcNow -lt $deadline) {
        $w = Invoke-DriverJson @('list-windows', '--pid', [string]$Process.Id)
        $win = @($w.windows) | Where-Object { $_.visible -and $_.width -gt 0 } | Select-Object -First 1
        if ($win) { return $win }
        Start-Sleep -Milliseconds 250
    }
    throw "fixture window for pid $($Process.Id) did not appear"
}

# No console window, and no SW_HIDE either: -WindowStyle Hidden would also hide the form's first show.
function Start-Fixture {
    param([string[]]$FixtureArgs)
    $psi = New-Object System.Diagnostics.ProcessStartInfo
    $psi.FileName = $pwshPath
    foreach ($a in @('-NoProfile', '-File', $Fixture) + $FixtureArgs) { $psi.ArgumentList.Add($a) }
    $psi.UseShellExecute = $false
    $psi.CreateNoWindow = $true
    return [System.Diagnostics.Process]::Start($psi)
}

function Get-EventLines { @(Get-Content -LiteralPath $log -ErrorAction SilentlyContinue | Where-Object { $_ }) }

$procs = @()
$summary = [ordered]@{ success = $false; evidence_dir = $EvidenceDir }
try {
    $target = Start-Fixture @(
        '-Role', 'target', '-Left', '200', '-Top', '200', '-Width', '600', '-Height', '400', '-Log', $log)
    $procs += $target
    $tw = Wait-FixtureWindow $target
    $x = [int]($tw.left + [math]::Floor($tw.width / 2))
    $y = [int]($tw.top + [math]::Floor($tw.height / 2))
    $summary.target = @{ hwnd = $tw.hwnd; left = $tw.left; top = $tw.top; width = $tw.width; height = $tw.height; point = @{ x = $x; y = $y } }

    $normal = Invoke-DriverJson @('point-click', '--hwnd', $tw.hwnd, '--x', [string]$x, '--y', [string]$y, '--button', 'middle')
    Start-Sleep -Milliseconds 800
    $afterNormal = Get-EventLines
    $normalPass = ($normal.success -eq $true) -and ($normal.sequence -eq 'down-up') -and
        (@($afterNormal | Where-Object { $_ -like 'middle-down *' }).Count -eq 1) -and
        (@($afterNormal | Where-Object { $_ -like 'middle-up *' }).Count -eq 1)
    $summary.normal = @{ pass = $normalPass; driver = $normal; target_events = $afterNormal }

    $overlay = Start-Fixture @(
        '-Role', 'overlay', '-Left', [string]($x - 60), '-Top', [string]($y - 60), '-Width', '120', '-Height', '120')
    $procs += $overlay
    $ow = Wait-FixtureWindow $overlay
    $summary.overlay = @{ hwnd = $ow.hwnd; left = $ow.left; top = $ow.top; width = $ow.width; height = $ow.height }

    $covered = Invoke-DriverJson @('point-click', '--hwnd', $tw.hwnd, '--x', [string]$x, '--y', [string]$y, '--button', 'middle')
    Start-Sleep -Milliseconds 800
    $afterCovered = Get-EventLines
    $coveredPass = ($covered.success -eq $false) -and ($covered.category -eq 'environment_blocker') -and
        ($covered.hit_root -eq $ow.hwnd) -and ($afterCovered.Count -eq $afterNormal.Count)
    $summary.covered = @{ pass = $coveredPass; driver = $covered; target_events = $afterCovered }

    $summary.success = $normalPass -and $coveredPass
}
catch {
    $summary.error = $_.Exception.Message
}
finally {
    foreach ($p in $procs) { try { if (-not $p.HasExited) { $p.Kill() } } catch {} }
}
$json = $summary | ConvertTo-Json -Depth 8 -Compress
Set-Content -LiteralPath (Join-Path $EvidenceDir 'live-middle-click.json') -Value $json
Write-Output $json
if ($summary.success) { exit 0 } else { exit 1 }
