<#
.SYNOPSIS
    Repository-owned Windows native E2E adapter. Stable command surface over the external
    Microsoft `winapp` CLI (`winapp ui ...`) plus a minimal Win32 helper for process/window
    lifecycle, foreground verification, bounds/DPI/monitor metadata, and move/resize.

.DESCRIPTION
    See docs/design/tools/windows_ui_driver_design.md for the architecture this implements and
    docs/agents/winui3-e2e.md for the operational tester procedure. tools/windows-ui-driver/README.md
    documents the command surface for humans.

    This script does not perform generic Win32 input injection (SendInput/mouse_event/keybd_event/
    PostMessage as a click or keystroke substitute) and never vendors or auto-installs `winapp`.
    All UIA inspection/actions, real mouse/keyboard input, and screenshot capture are delegated to
    `winapp ui`, except for three bounded exceptions: the `touch-cancel` Windows touch-injection
    command, the `capture-sequence` timed click/capture, and `point-click --button middle` (one
    SendInput MIDDLEDOWN/MIDDLEUP pair, because winapp has no middle-button verb).
    This script owns stable command names/JSON shape, process/window lifecycle, HWND enumeration,
    foreground request+verification, bounds/DPI/monitor metadata, native move/resize, the bounded
    cancellation-only touch stimulus, and normalization of failures into one fixed error taxonomy.

.NOTES
    Every command prints exactly one JSON object to stdout and sets the process exit code (0 success,
    1 failure). stderr is reserved for this script's own diagnostics and never mixed into the stdout
    JSON. Set ELWINDUI_WINAPP_PATH to override the external backend executable/script: the
    contract tests point it at tests/fake-winapp.ps1, and native E2E may point it only at the
    approved puchinya/winappCli fork build (recording its commit, SHA-256, and version).
#>

param(
    [Parameter(Position = 0, Mandatory = $true)]
    [ValidateSet(
        'doctor', 'launch', 'list-windows', 'focus-window',
        'inspect', 'search', 'invoke', 'get-value', 'set-value', 'get-property', 'set-focus', 'wait-for',
        'capture-window', 'point-click', 'hover', 'drag', 'touch-cancel', 'send-keys',
        'move-window', 'resize-window', 'terminate', 'capture-sequence'
    )]
    [string]$Command,

    [Parameter(Position = 1, ValueFromRemainingArguments = $true)]
    [string[]]$RestArgs
)

$ErrorActionPreference = 'Stop'

# ---------------------------------------------------------------------------
# Win32 interop (process/window lifecycle plus the bounded touch-cancel input exception).
# ---------------------------------------------------------------------------

if (-not ("ElwindUI.Win32Driver" -as [type])) {
    Add-Type -Namespace ElwindUI -Name Win32Driver -MemberDefinition @"
[DllImport("user32.dll")]
public static extern bool EnumWindows(EnumWindowsProc lpEnumFunc, IntPtr lParam);
public delegate bool EnumWindowsProc(IntPtr hWnd, IntPtr lParam);

// Enumerates entirely in compiled code -- the EnumWindows native callback is a C# lambda here,
// never a PowerShell scriptblock marshaled as a delegate. Calling *into* native code (ordinary
// P/Invoke) is safe; native code calling *back into* a PowerShell scriptblock mid-enumeration was
// suspected of occasional unreliability and is avoided entirely by keeping the whole callback loop
// in .NET.
public static System.Collections.Generic.List<IntPtr> EnumWindowsForProcess(int targetPid) {
    var results = new System.Collections.Generic.List<IntPtr>();
    EnumWindows(delegate(IntPtr hWnd, IntPtr lParam) {
        int pid;
        GetWindowThreadProcessId(hWnd, out pid);
        if (pid == targetPid) {
            results.Add(hWnd);
        }
        return true;
    }, IntPtr.Zero);
    return results;
}

[DllImport("user32.dll")]
public static extern int GetWindowThreadProcessId(IntPtr hWnd, out int lpdwProcessId);

[DllImport("user32.dll")]
[return: MarshalAs(UnmanagedType.Bool)]
public static extern bool IsWindowVisible(IntPtr hWnd);

[DllImport("user32.dll")]
[return: MarshalAs(UnmanagedType.Bool)]
public static extern bool IsWindow(IntPtr hWnd);

[DllImport("user32.dll")]
public static extern int GetSystemMetrics(int nIndex);

[DllImport("user32.dll")]
[return: MarshalAs(UnmanagedType.Bool)]
public static extern bool IsWindowEnabled(IntPtr hWnd);

[DllImport("user32.dll")]
[return: MarshalAs(UnmanagedType.Bool)]
public static extern bool IsIconic(IntPtr hWnd);

[DllImport("user32.dll", CharSet = CharSet.Unicode)]
public static extern int GetWindowTextW(IntPtr hWnd, System.Text.StringBuilder lpString, int nMaxCount);

[DllImport("user32.dll")]
[return: MarshalAs(UnmanagedType.Bool)]
public static extern bool GetWindowRect(IntPtr hWnd, out RECT lpRect);

[DllImport("user32.dll")]
public static extern IntPtr GetForegroundWindow();

[DllImport("user32.dll")]
[return: MarshalAs(UnmanagedType.Bool)]
public static extern bool ShowWindowAsync(IntPtr hWnd, int nCmdShow);

[DllImport("user32.dll")]
[return: MarshalAs(UnmanagedType.Bool)]
public static extern bool SetForegroundWindow(IntPtr hWnd);

[DllImport("user32.dll")]
[return: MarshalAs(UnmanagedType.Bool)]
public static extern bool SetWindowPos(IntPtr hWnd, IntPtr hWndInsertAfter, int X, int Y, int cx, int cy, uint uFlags);

[DllImport("user32.dll")]
public static extern uint GetDpiForWindow(IntPtr hWnd);

[DllImport("user32.dll")]
public static extern IntPtr MonitorFromWindow(IntPtr hWnd, uint dwFlags);

[DllImport("user32.dll", CharSet = CharSet.Unicode)]
[return: MarshalAs(UnmanagedType.Bool)]
public static extern bool GetMonitorInfoW(IntPtr hMonitor, ref MONITORINFOEX lpmi);

// The repository-owned touch-cancel command is the one documented direct-injection exception.
// It owns one complete, bounded contact and never exposes a retained pointer handle.
[DllImport("user32.dll", SetLastError = true)]
[return: MarshalAs(UnmanagedType.Bool)]
public static extern bool InitializeTouchInjection(uint maxCount, uint dwMode);

[DllImport("user32.dll", SetLastError = true)]
[return: MarshalAs(UnmanagedType.Bool)]
public static extern bool InjectTouchInput(uint count, ref POINTER_TOUCH_INFO contacts);

// Windows 10 1809+ synthetic pointer API. The legacy InjectTouchInput declarations above remain
// only as the documented fallback when this entry point is unavailable or explicitly unsupported.
[DllImport("user32.dll", EntryPoint = "CreateSyntheticPointerDevice", SetLastError = true)]
public static extern IntPtr CreateSyntheticPointerDevice(uint pointerType, uint maxCount, uint feedbackMode);

[DllImport("user32.dll", EntryPoint = "InjectSyntheticPointerInput", SetLastError = true)]
[return: MarshalAs(UnmanagedType.Bool)]
public static extern bool InjectSyntheticPointerInput(IntPtr device, ref POINTER_TYPE_INFO pointerInfo, uint count);

[DllImport("user32.dll", EntryPoint = "DestroySyntheticPointerDevice")]
public static extern void DestroySyntheticPointerDevice(IntPtr device);

// Shared interactive-desktop probe used by doctor and the bounded touch-cancel command.
[DllImport("user32.dll", CharSet = CharSet.Unicode)]
public static extern IntPtr OpenInputDesktop(uint dwFlags, bool fInherit, uint dwDesiredAccess);

[DllImport("user32.dll")]
[return: MarshalAs(UnmanagedType.Bool)]
public static extern bool CloseDesktop(IntPtr hDesktop);

// Windows' CreateProcess inherits *every* inheritable handle this process currently holds into
// any child started with handle inheritance enabled (which redirecting a child's stdio requires),
// not just the three handles explicitly passed as that child's own stdin/stdout/stderr. When this
// script's own stdout/stderr/stdin were themselves inherited from *its* parent (e.g. a caller that
// redirected this script's output to read it), a child this script launches with its own
// redirection would otherwise also inherit those same handles as an unrelated side effect --
// keeping a long-lived child's duplicate write-end of the parent's own stdout pipe open forever,
// so the parent's own caller never sees EOF even after this script has already exited. Clearing
// the inherit flag on this process's own standard handles at startup (once) prevents that.
[DllImport("kernel32.dll", SetLastError = true)]
public static extern IntPtr GetStdHandle(int nStdHandle);

[DllImport("kernel32.dll", SetLastError = true)]
[return: MarshalAs(UnmanagedType.Bool)]
public static extern bool SetHandleInformation(IntPtr hObject, uint dwMask, uint dwFlags);

public const int STD_INPUT_HANDLE = -10;
public const int STD_OUTPUT_HANDLE = -11;
public const int STD_ERROR_HANDLE = -12;
public const uint HANDLE_FLAG_INHERIT = 0x00000001;

public static void MakeOwnStdHandlesNonInheritable() {
    foreach (int which in new[] { STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, STD_ERROR_HANDLE }) {
        IntPtr h = GetStdHandle(which);
        if (h != IntPtr.Zero && h != new IntPtr(-1)) {
            SetHandleInformation(h, HANDLE_FLAG_INHERIT, 0);
        }
    }
}

[StructLayout(LayoutKind.Sequential)]
public struct RECT { public int Left; public int Top; public int Right; public int Bottom; }

[StructLayout(LayoutKind.Sequential)]
public struct POINT { public int X; public int Y; }

[StructLayout(LayoutKind.Sequential)]
public struct POINTER_INFO {
    public uint pointerType;
    public uint pointerId;
    public uint frameId;
    public uint pointerFlags;
    public IntPtr sourceDevice;
    public IntPtr hwndTarget;
    public POINT ptPixelLocation;
    public POINT ptHimetricLocation;
    public POINT ptPixelLocationRaw;
    public POINT ptHimetricLocationRaw;
    public uint dwTime;
    public uint historyCount;
    public int inputData;
    public uint dwKeyStates;
    public ulong PerformanceCount;
    public int ButtonChangeType;
}

[StructLayout(LayoutKind.Sequential)]
public struct POINTER_TOUCH_INFO {
    public POINTER_INFO pointerInfo;
    public uint touchFlags;
    public uint touchMask;
    public RECT rcContact;
    public RECT rcContactRaw;
    public uint orientation;
    public uint pressure;
}

[StructLayout(LayoutKind.Sequential)]
public struct POINTER_PEN_INFO {
    public POINTER_INFO pointerInfo;
    public uint penFlags;
    public uint penMask;
    public uint pressure;
    public uint rotation;
    public int tiltX;
    public int tiltY;
}

// POINTER_TYPE_INFO contains a native union. Keep the pointer, touch, and pen members at the
// same aligned offset so the touch-only payload does not accidentally shrink the ABI-sized union.
[StructLayout(LayoutKind.Explicit)]
public struct POINTER_TYPE_INFO {
    [FieldOffset(0)] public uint type;
    [FieldOffset(8)] public POINTER_INFO pointerInfo;
    [FieldOffset(8)] public POINTER_TOUCH_INFO touchInfo;
    [FieldOffset(8)] public POINTER_PEN_INFO penInfo;
}

[StructLayout(LayoutKind.Sequential)]
public struct RECTM { public int Left; public int Top; public int Right; public int Bottom; }

[StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
public struct MONITORINFOEX {
    public uint cbSize;
    public RECTM rcMonitor;
    public RECTM rcWork;
    public uint dwFlags;
    [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 32)]
    public string szDevice;
}
"@
}

# See MakeOwnStdHandlesNonInheritable's own comment: must run once, early, before this script
# might launch any child with its own redirection.
[ElwindUI.Win32Driver]::MakeOwnStdHandlesNonInheritable()

$SWP_NOZORDER = 0x0004
$SWP_NOACTIVATE = 0x0010
$SW_RESTORE = 9
$MONITOR_DEFAULTTONEAREST = 2

# ---------------------------------------------------------------------------
# JSON envelope helpers. Defined before argument parsing (below) because
# ConvertTo-ArgMap itself is invoked immediately, at script top level, and
# must be able to fail closed (Emit-UsageError) on malformed input rather
# than silently accepting it -- a function's own *definition* may reference
# another function defined later in the script, but a top-level *call* may
# not, since PowerShell does not hoist top-level function definitions ahead
# of top-level statement execution.
# ---------------------------------------------------------------------------

function Emit-Result {
    param([hashtable]$Obj)
    $json = $Obj | ConvertTo-Json -Depth 16 -Compress
    Write-Output $json
    if ($Obj.ContainsKey('success') -and $Obj['success']) { exit 0 } else { exit 1 }
}

function Emit-UsageError {
    param([string]$Message)
    Emit-Result @{ success = $false; category = 'usage_error'; error = $Message }
}

# ---------------------------------------------------------------------------
# Argument parsing: manual "--key value" / "--flag" parser (semantics are
# fixed by the owning Issue's contract; exact flag spelling is a repository
# convention, not a winapp passthrough).
# ---------------------------------------------------------------------------

function ConvertTo-ArgMap {
    param([string[]]$Tokens)
    $map = @{}
    $i = 0
    while ($i -lt $Tokens.Count) {
        $tok = $Tokens[$i]
        if ($tok -like '--*') {
            $name = $tok.Substring(2)
            $next = if ($i + 1 -lt $Tokens.Count) { $Tokens[$i + 1] } else { $null }
            if ($name -eq 'arg') {
                # `--arg <value>` is launch's repeated application-argument syntax, mirroring the
                # AppKit driver's own repeated `--arg <a>` form (tools/macos-ui-driver). Unlike
                # every other flag, the immediately following token is always consumed verbatim as
                # this occurrence's value -- including one that itself begins with "--" -- so a
                # launched application argument such as --some-app-option is never misread as a
                # driver flag. Every occurrence accumulates, in order, into a list so repeated
                # `--arg one --arg two` is never collapsed to only the last value (the generic
                # single-value-per-key map below cannot represent that). A trailing `--arg` with
                # no following token at all is malformed input, not a silently-dropped no-op.
                if ($null -eq $next) {
                    Emit-UsageError '--arg requires a value'
                }
                if (-not $map.ContainsKey($name)) { $map[$name] = New-Object System.Collections.Generic.List[string] }
                $map[$name].Add($next)
                $i += 2
                continue
            }
            if ($null -ne $next -and $next -notlike '--*') {
                $map[$name] = $next
                $i += 2
            }
            else {
                $map[$name] = $true
                $i += 1
            }
        }
        else {
            $i += 1
        }
    }
    return $map
}

$Args2 = ConvertTo-ArgMap -Tokens $RestArgs

function Get-Arg {
    param([string]$Name, $Default = $null)
    if ($Args2.ContainsKey($Name)) { return $Args2[$Name] }
    return $Default
}

function Require-Arg {
    param([string]$Name)
    if (-not $Args2.ContainsKey($Name)) {
        Emit-UsageError "missing required argument --$Name"
    }
    $value = $Args2[$Name]
    if ($value -is [bool]) {
        # Every Require-Arg caller wants a string/numeric value, never a bare boolean flag. This
        # single check catches both a genuinely missing value (--path with nothing after it) and
        # the following-token-looked-like-a-flag case (--path --wait-window-timeout 10, where the
        # generic parser above could not tell that --wait-window-timeout was never meant as
        # --path's own value) -- both must fail closed as usage_error, never silently launch a
        # process whose path is the literal string "True".
        Emit-UsageError "--$Name requires a value"
    }
    return $value
}

# ---------------------------------------------------------------------------
# External backend resolver + invocation wrapper.
# ---------------------------------------------------------------------------

function Get-WinAppPath {
    if ($env:ELWINDUI_WINAPP_PATH) { return $env:ELWINDUI_WINAPP_PATH }
    return 'winapp'
}

# Known winapp failure-category tokens (see docs/design/tools/windows_ui_driver_design.md and
# the winapp-cli UI Automation reference). Order matters: more specific tokens are checked first.
$script:EnvironmentBlockerTokens = @('no_interactive_desktop', 'foreground_not_target', 'access_denied', 'AccessDenied', 'access is denied')
$script:TargetErrorTokens = @('target_moved', 'no_target', 'element_not_found', 'ambiguous_selector', 'No running app found', 'No UIA window found', 'Multiple windows match')
$script:UsageErrorTokens = @('invalid_arguments')

function Get-BackendErrorCategory {
    param([string]$CombinedText)
    foreach ($t in $script:EnvironmentBlockerTokens) {
        if ($CombinedText -like "*$t*") { return 'environment_blocker' }
    }
    foreach ($t in $script:TargetErrorTokens) {
        if ($CombinedText -like "*$t*") { return 'target_error' }
    }
    foreach ($t in $script:UsageErrorTokens) {
        if ($CombinedText -like "*$t*") { return 'usage_error' }
    }
    # Unrecognized backend failure: do not silently claim it is a product failure or a specific
    # environment/tool condition we did not actually detect. Default to target_error so an E2E
    # case still investigates the specific action/target rather than assuming a host-wide block.
    return 'target_error'
}

function Invoke-WinApp {
    param([string[]]$BackendArgs)
    $backend = Get-WinAppPath
    $psi = New-Object System.Diagnostics.ProcessStartInfo
    if ($backend -like '*.ps1') {
        # Test-only path (ELWINDUI_WINAPP_PATH pointed at tests/fake-winapp.ps1): a .ps1 file has
        # no direct Windows file association safe to rely on, so route it through pwsh explicitly.
        $psi.FileName = (Get-Process -Id $PID).Path
        $psi.ArgumentList.Add('-NoProfile')
        $psi.ArgumentList.Add('-File')
        $psi.ArgumentList.Add($backend)
    }
    else {
        $psi.FileName = $backend
    }
    foreach ($a in $BackendArgs) { $psi.ArgumentList.Add($a) }
    $psi.RedirectStandardOutput = $true
    $psi.RedirectStandardError = $true
    $psi.RedirectStandardInput = $true
    $psi.UseShellExecute = $false
    try {
        $proc = [System.Diagnostics.Process]::Start($psi)
        $proc.StandardInput.Close()
    }
    catch {
        return @{
            Launched = $false
            ExitCode = -1
            StdOut   = ''
            StdErr   = $_.Exception.Message
            Json     = $null
        }
    }
    # stdout/stderr must be drained concurrently because either backend stream may exceed pipe
    # capacity; sequential ReadToEnd can deadlock while waiting for process exit/EOF (this backend
    # process is short-lived, unlike Cmd-Launch's target application, which this driver never
    # redirects at all -- see Cmd-Launch's own comment for that separate ownership model).
    $stdoutTask = $proc.StandardOutput.ReadToEndAsync()
    $stderrTask = $proc.StandardError.ReadToEndAsync()
    $proc.WaitForExit()
    $stdout = $stdoutTask.GetAwaiter().GetResult()
    $stderr = $stderrTask.GetAwaiter().GetResult()
    $parsed = $null
    if ($stdout -and $stdout.Trim().StartsWith('{')) {
        try { $parsed = $stdout | ConvertFrom-Json -ErrorAction Stop } catch { $parsed = $null }
    }
    return @{
        Launched = $true
        ExitCode = $proc.ExitCode
        StdOut   = $stdout
        StdErr   = $stderr
        Json     = $parsed
    }
}

function Test-WinAppMissing {
    param($InvokeResult)
    if (-not $InvokeResult.Launched) { return $true }
    return $false
}

# ---------------------------------------------------------------------------
# Window discovery (driver-owned; deterministic HWND metadata).
# ---------------------------------------------------------------------------

function Get-WindowInfo {
    param([IntPtr]$Hwnd)
    $rect = New-Object ElwindUI.Win32Driver+RECT
    [void][ElwindUI.Win32Driver]::GetWindowRect($Hwnd, [ref]$rect)
    $sb = New-Object System.Text.StringBuilder 512
    [void][ElwindUI.Win32Driver]::GetWindowTextW($Hwnd, $sb, 512)
    $pidOut = 0
    [void][ElwindUI.Win32Driver]::GetWindowThreadProcessId($Hwnd, [ref]$pidOut)
    $dpi = 96
    try { $dpi = [ElwindUI.Win32Driver]::GetDpiForWindow($Hwnd) } catch { $dpi = 96 }
    $monitor = $null
    $monitorBounds = $null
    $workArea = $null
    $monitorHandle = [ElwindUI.Win32Driver]::MonitorFromWindow($Hwnd, $MONITOR_DEFAULTTONEAREST)
    if ($monitorHandle -ne [IntPtr]::Zero) {
        $mi = New-Object ElwindUI.Win32Driver+MONITORINFOEX
        $mi.cbSize = [System.Runtime.InteropServices.Marshal]::SizeOf([type][ElwindUI.Win32Driver+MONITORINFOEX])
        if ([ElwindUI.Win32Driver]::GetMonitorInfoW($monitorHandle, [ref]$mi)) {
            $monitor = $mi.szDevice
            $monitorBounds = @{ left = $mi.rcMonitor.Left; top = $mi.rcMonitor.Top; right = $mi.rcMonitor.Right; bottom = $mi.rcMonitor.Bottom }
            $workArea = @{ left = $mi.rcWork.Left; top = $mi.rcWork.Top; right = $mi.rcWork.Right; bottom = $mi.rcWork.Bottom }
        }
    }
    return @{
        hwnd           = ('0x{0:X}' -f [int64]$Hwnd)
        hwnd_decimal   = [int64]$Hwnd
        pid            = $pidOut
        title          = $sb.ToString()
        visible        = [ElwindUI.Win32Driver]::IsWindowVisible($Hwnd)
        enabled        = [ElwindUI.Win32Driver]::IsWindowEnabled($Hwnd)
        left           = $rect.Left
        top            = $rect.Top
        width          = ($rect.Right - $rect.Left)
        height         = ($rect.Bottom - $rect.Top)
        dpi            = $dpi
        monitor        = $monitor
        monitor_bounds = $monitorBounds
        work_area      = $workArea
    }
}

function Get-WindowsForPid {
    param([int]$TargetPid, [bool]$ShowHidden = $false)
    $hwnds = [ElwindUI.Win32Driver]::EnumWindowsForProcess($TargetPid)
    $results = New-Object System.Collections.Generic.List[object]
    foreach ($h in $hwnds) {
        $info = Get-WindowInfo -Hwnd $h
        if ($ShowHidden -or ($info.visible -and ($info.width -gt 0) -and ($info.height -gt 0))) {
            $results.Add($info)
        }
    }
    # The unary comma prevents PowerShell's pipeline output from flattening a 0- or 1-element
    # List[object] back into a bare scalar/hashtable, which would otherwise make a caller's
    # `.Count` silently count the single window's own hashtable keys instead of the window count.
    return , $results
}

function ConvertTo-Hwnd {
    param($HwndArg)
    if ($null -eq $HwndArg) { return [IntPtr]::Zero }
    $s = [string]$HwndArg
    if ($s.StartsWith('0x') -or $s.StartsWith('0X')) {
        return [IntPtr]([Convert]::ToInt64($s.Substring(2), 16))
    }
    return [IntPtr]([Convert]::ToInt64($s, 10))
}

function ConvertTo-Int32Argument {
    param([string]$Name, $Value)
    if ($Value -is [bool]) {
        Emit-UsageError "--$Name requires an integer value"
    }
    $parsed = 0
    $style = [Globalization.NumberStyles]::Integer
    $culture = [Globalization.CultureInfo]::InvariantCulture
    if (-not [int]::TryParse([string]$Value, $style, $culture, [ref]$parsed)) {
        Emit-UsageError "--$Name must be a signed 32-bit integer"
    }
    return $parsed
}

function Get-Win32ErrorDescription {
    param([int]$ErrorCode)
    $message = ''
    try { $message = [System.ComponentModel.Win32Exception]::new($ErrorCode).Message } catch { $message = 'unknown Win32 error' }
    return "Win32 error $ErrorCode`: $message"
}

function Get-TouchInjectionFailureCategory {
    param([int]$ErrorCode)
    # ERROR_INVALID_PARAMETER is deliberately a tool_error. It can identify malformed native
    # structures/flags and cannot be inferred from RDP state or physical touch hardware metrics.
    if ($ErrorCode -in @(1, 5, 21, 50, 120, 5023, 1223)) { return 'environment_blocker' }
    return 'tool_error'
}

function Test-RemoteSession {
    try { return ([ElwindUI.Win32Driver]::GetSystemMetrics(0x1000) -ne 0) } catch { return $false }
}

function Test-ModernPointerApiUnavailable {
    param([int]$ErrorCode)
    # 50/120 are documented unsupported/not-implemented results. 127 is the loader's
    # ERROR_PROC_NOT_FOUND result when the user32 entry point is absent on an older OS.
    return $ErrorCode -in @(50, 120, 127)
}

function Get-BackendContractProbe {
    param([string]$ModernResult)
    switch ($ModernResult) {
        'available' { return 'synthetic-pointer' }
        'entry-point-unavailable' { return 'legacy-touch' }
        'unsupported' { return 'legacy-touch' }
        'invalid-parameter' { return 'tool_error' }
        default { return 'tool_error' }
    }
}

function Test-InteractiveInputDesktop {
    $DESKTOP_READOBJECTS = 0x0001
    try {
        $desktop = [ElwindUI.Win32Driver]::OpenInputDesktop(0, $false, $DESKTOP_READOBJECTS)
        if ($desktop -eq [IntPtr]::Zero) { return $false }
        [void][ElwindUI.Win32Driver]::CloseDesktop($desktop)
        return $true
    }
    catch {
        return $false
    }
}

function New-TouchContact {
    param(
        [int]$X,
        [int]$Y,
        [uint32]$PointerFlags,
        [uint32]$PointerId = 1
    )
    $point = New-Object ElwindUI.Win32Driver+POINT
    $point.X = $X
    $point.Y = $Y
    $rect = New-Object ElwindUI.Win32Driver+RECT
    $rect.Left = $X - 2
    $rect.Top = $Y - 2
    $rect.Right = $X + 2
    $rect.Bottom = $Y + 2

    $pointer = New-Object ElwindUI.Win32Driver+POINTER_INFO
    $pointer.pointerType = 2 # PT_TOUCH
    $pointer.pointerId = $PointerId
    $pointer.pointerFlags = $PointerFlags
    # InjectTouchInput routes by desktop coordinates. hwndTarget is populated by the system and
    # must remain zero for a caller-supplied target; foreground verification above is the target
    # ownership guard for this bounded command.
    $pointer.ptPixelLocation = $point

    $contact = New-Object ElwindUI.Win32Driver+POINTER_TOUCH_INFO
    $contact.pointerInfo = $pointer
    $contact.touchFlags = 0
    $contact.touchMask = 0x00000007 # CONTACTAREA | ORIENTATION | PRESSURE
    $contact.rcContact = $rect
    $contact.rcContactRaw = $rect
    $contact.orientation = 0
    $contact.pressure = 512
    return $contact
}

function Invoke-TouchFrame {
    param(
        [IntPtr]$Hwnd,
        [int]$X,
        [int]$Y,
        [uint32]$PointerFlags
    )
    $contact = New-TouchContact -X $X -Y $Y -PointerFlags $PointerFlags
    $accepted = [ElwindUI.Win32Driver]::InjectTouchInput(1, [ref]$contact)
    if ($accepted) { return @{ success = $true } }
    $errorCode = [Runtime.InteropServices.Marshal]::GetLastWin32Error()
    return @{
        success     = $false
        error_code  = $errorCode
        category    = Get-TouchInjectionFailureCategory $errorCode
        error       = Get-Win32ErrorDescription $errorCode
    }
}

function New-SyntheticTouchContact {
    param(
        [int]$X,
        [int]$Y,
        [uint32]$PointerFlags,
        [uint32]$PointerId = 1
    )
    $touch = New-TouchContact -X $X -Y $Y -PointerFlags $PointerFlags -PointerId $PointerId
    $typeInfo = New-Object ElwindUI.Win32Driver+POINTER_TYPE_INFO
    $typeInfo.type = 2 # PT_TOUCH
    $typeInfo.touchInfo = $touch
    return $typeInfo
}

function Invoke-SyntheticPointerFrame {
    param(
        [IntPtr]$Device,
        [int]$X,
        [int]$Y,
        [uint32]$PointerFlags
    )
    $contact = New-SyntheticTouchContact -X $X -Y $Y -PointerFlags $PointerFlags
    try {
        $accepted = [ElwindUI.Win32Driver]::InjectSyntheticPointerInput($Device, [ref]$contact, 1)
    }
    catch [EntryPointNotFoundException] {
        return @{ success = $false; unavailable = $true; error_code = 127; category = 'environment_blocker'; error = 'InjectSyntheticPointerInput entry point is unavailable' }
    }
    catch {
        return @{ success = $false; error_code = -1; category = 'tool_error'; error = $_.Exception.Message }
    }
    if ($accepted) { return @{ success = $true } }
    $errorCode = [Runtime.InteropServices.Marshal]::GetLastWin32Error()
    return @{
        success    = $false
        error_code = $errorCode
        category   = Get-TouchInjectionFailureCategory $errorCode
        error      = Get-Win32ErrorDescription $errorCode
    }
}

function Apply-SyntheticPointerDestroyOutcome {
    param(
        [hashtable]$Result,
        [AllowNull()]
        [object]$ManagedExceptionText
    )
    if ($null -eq $ManagedExceptionText) {
        $Result.cleanup_device_destroy_success = $true
        return $Result
    }

    $Result.cleanup_device_destroy_success = $false
    $Result.cleanup_device_destroy_error = $ManagedExceptionText
    if ($Result.success) {
        $Result.success = $false
        $Result.category = 'tool_error'
        $Result.error = 'synthetic pointer device destruction failed'
    }
    return $Result
}

function Invoke-LegacyTouchCancel {
    param(
        [IntPtr]$Hwnd,
        [string]$HwndArg,
        [int]$FromX,
        [int]$FromY,
        [int]$ToX,
        [int]$ToY,
        [int]$HoldMs
    )
    $remoteSession = Test-RemoteSession
    $pointerFlagsDown = 0x00010000 -bor 0x00000002 -bor 0x00000004 # DOWN | INRANGE | INCONTACT
    $pointerFlagsUpdate = 0x00020000 -bor 0x00000002 -bor 0x00000004 # UPDATE | INRANGE | INCONTACT
    $pointerFlagsCanceledUp = 0x00008000 -bor 0x00040000 # CANCELED | UP
    $latestX = $FromX
    $latestY = $FromY
    $downAccepted = $false

    $initializeOk = [ElwindUI.Win32Driver]::InitializeTouchInjection(1, 1) # TOUCH_FEEDBACK_DEFAULT
    if (-not $initializeOk) {
        $errorCode = [Runtime.InteropServices.Marshal]::GetLastWin32Error()
        return @{
            success = $false; category = Get-TouchInjectionFailureCategory $errorCode
            error = Get-Win32ErrorDescription $errorCode; error_code = $errorCode
            hwnd = $HwndArg; remote_session = $remoteSession; injection_backend = 'legacy-touch'
        }
    }

    $failure = $null
    $cleanup = $null
    $down = Invoke-TouchFrame -Hwnd $Hwnd -X $FromX -Y $FromY -PointerFlags $pointerFlagsDown
    if (-not $down.success) {
        $failure = $down
    }
    else {
        $downAccepted = $true
        if ($ToX -ne $FromX -or $ToY -ne $FromY) {
            $latestX = $ToX
            $latestY = $ToY
            $failure = Invoke-TouchFrame -Hwnd $Hwnd -X $latestX -Y $latestY -PointerFlags $pointerFlagsUpdate
            if ($failure.success) { $failure = $null }
        }
        if ($null -eq $failure -and $HoldMs -gt 0) {
            $clock = [Diagnostics.Stopwatch]::StartNew()
            while ($clock.ElapsedMilliseconds -lt $HoldMs -and $null -eq $failure) {
                $remaining = $HoldMs - [int]$clock.ElapsedMilliseconds
                Start-Sleep -Milliseconds ([Math]::Min(50, [Math]::Max(1, $remaining)))
                $keepAlive = Invoke-TouchFrame -Hwnd $Hwnd -X $latestX -Y $latestY -PointerFlags $pointerFlagsUpdate
                if (-not $keepAlive.success) { $failure = $keepAlive }
            }
        }
        if ($null -eq $failure) {
            $final = Invoke-TouchFrame -Hwnd $Hwnd -X $latestX -Y $latestY -PointerFlags $pointerFlagsCanceledUp
            if (-not $final.success) { $failure = $final }
        }
    }

    if ($null -ne $failure) {
        if ($downAccepted) {
            $cleanup = Invoke-TouchFrame -Hwnd $Hwnd -X $latestX -Y $latestY -PointerFlags $pointerFlagsCanceledUp
        }
        $result = @{
            success = $false; category = $failure.category; error = $failure.error
            error_code = $failure.error_code; hwnd = $HwndArg; remote_session = $remoteSession
            injection_backend = 'legacy-touch'
        }
        if ($downAccepted) {
            $result.cleanup_attempted = $true
            $result.cleanup_success = [bool]$cleanup.success
            if (-not $cleanup.success) { $result.cleanup_error_code = $cleanup.error_code }
        }
        return $result
    }

    return @{
        success = $true; hwnd = $HwndArg; from = @{ x = $FromX; y = $FromY }
        latest = @{ x = $latestX; y = $latestY }; hold_ms = $HoldMs
        sequence = 'down-update-canceled'; injection = 'windows-touch'
        injection_backend = 'legacy-touch'; remote_session = $remoteSession
    }
}

function Invoke-SyntheticPointerTouchCancel {
    param(
        [string]$HwndArg,
        [int]$FromX,
        [int]$FromY,
        [int]$ToX,
        [int]$ToY,
        [int]$HoldMs
    )
    $remoteSession = Test-RemoteSession
    $pointerFlagsDown = 0x00010000 -bor 0x00000002 -bor 0x00000004 # DOWN | INRANGE | INCONTACT
    $pointerFlagsUpdate = 0x00020000 -bor 0x00000002 -bor 0x00000004 # UPDATE | INRANGE | INCONTACT
    $pointerFlagsCanceledUp = 0x00008000 -bor 0x00040000 # CANCELED | UP
    $latestX = $FromX
    $latestY = $FromY
    $device = [IntPtr]::Zero
    $downAccepted = $false
    $result = $null

    try {
        try {
            $device = [ElwindUI.Win32Driver]::CreateSyntheticPointerDevice(2, 1, 3) # PT_TOUCH, POINTER_FEEDBACK_NONE
        }
        catch [EntryPointNotFoundException] {
            $result = @{ fallback = $true; fallback_reason = 'entry-point-unavailable'; remote_session = $remoteSession }
        }
        catch {
            $result = @{ success = $false; category = 'tool_error'; error = $_.Exception.Message; remote_session = $remoteSession; injection_backend = 'synthetic-pointer' }
        }

        if ($null -eq $result -and $device -eq [IntPtr]::Zero) {
            $errorCode = [Runtime.InteropServices.Marshal]::GetLastWin32Error()
            if (Test-ModernPointerApiUnavailable $errorCode) {
                $result = @{ fallback = $true; fallback_reason = "unsupported-$errorCode"; error_code = $errorCode; remote_session = $remoteSession }
            }
            else {
                $result = @{ success = $false; category = Get-TouchInjectionFailureCategory $errorCode; error = Get-Win32ErrorDescription $errorCode; error_code = $errorCode; remote_session = $remoteSession; injection_backend = 'synthetic-pointer' }
            }
        }

        if ($null -eq $result) {
            $failure = $null
            $down = Invoke-SyntheticPointerFrame -Device $device -X $FromX -Y $FromY -PointerFlags $pointerFlagsDown
            if (-not $down.success) {
                $failure = $down
            }
            else {
                $downAccepted = $true
                if ($ToX -ne $FromX -or $ToY -ne $FromY) {
                    $latestX = $ToX
                    $latestY = $ToY
                    $update = Invoke-SyntheticPointerFrame -Device $device -X $latestX -Y $latestY -PointerFlags $pointerFlagsUpdate
                    if (-not $update.success) { $failure = $update }
                }
                if ($null -eq $failure -and $HoldMs -gt 0) {
                    $clock = [Diagnostics.Stopwatch]::StartNew()
                    while ($clock.ElapsedMilliseconds -lt $HoldMs -and $null -eq $failure) {
                        $remaining = $HoldMs - [int]$clock.ElapsedMilliseconds
                        Start-Sleep -Milliseconds ([Math]::Min(50, [Math]::Max(1, $remaining)))
                        $keepAlive = Invoke-SyntheticPointerFrame -Device $device -X $latestX -Y $latestY -PointerFlags $pointerFlagsUpdate
                        if (-not $keepAlive.success) { $failure = $keepAlive }
                    }
                }
                if ($null -eq $failure) {
                    $final = Invoke-SyntheticPointerFrame -Device $device -X $latestX -Y $latestY -PointerFlags $pointerFlagsCanceledUp
                    if (-not $final.success) { $failure = $final }
                }
            }

            if ($null -ne $failure) {
                $result = @{
                    success = $false; category = $failure.category; error = $failure.error
                    error_code = $failure.error_code; hwnd = $HwndArg; remote_session = $remoteSession
                    injection_backend = 'synthetic-pointer'
                }
                if ($downAccepted) {
                    $cleanup = Invoke-SyntheticPointerFrame -Device $device -X $latestX -Y $latestY -PointerFlags $pointerFlagsCanceledUp
                    $result.cleanup_attempted = $true
                    $result.cleanup_success = [bool]$cleanup.success
                    if (-not $cleanup.success) { $result.cleanup_error_code = $cleanup.error_code }
                }
            }
            else {
                $result = @{
                    success = $true; hwnd = $HwndArg; from = @{ x = $FromX; y = $FromY }
                    latest = @{ x = $latestX; y = $latestY }; hold_ms = $HoldMs
                    sequence = 'down-update-canceled'; injection = 'windows-touch'
                    injection_backend = 'synthetic-pointer'; remote_session = $remoteSession
                }
            }
        }
    }
    finally {
        if ($device -ne [IntPtr]::Zero) {
            $destroyExceptionText = $null
            try {
                [ElwindUI.Win32Driver]::DestroySyntheticPointerDevice($device)
            }
            catch {
                $exception = $_.Exception
                $destroyExceptionText = "{0}: {1}" -f $exception.GetType().FullName, $exception.Message
            }
            if ($null -ne $result) {
                $result = Apply-SyntheticPointerDestroyOutcome -Result $result -ManagedExceptionText $destroyExceptionText
            }
        }
    }
    return $result
}

function Cmd-ContractProbe {
    switch ($env:ELWINDUI_DRIVER_CONTRACT_PROBE) {
        'classification' {
            Emit-Result @{
                success = $true
                error_87 = Get-TouchInjectionFailureCategory 87
                error_50 = Get-TouchInjectionFailureCategory 50
                error_120 = Get-TouchInjectionFailureCategory 120
                remote_session = Test-RemoteSession
            }
        }
        'backend-selection' {
            Emit-Result @{
                success = $true
                modern_available = Get-BackendContractProbe 'available'
                modern_entry_point_unavailable = Get-BackendContractProbe 'entry-point-unavailable'
                modern_unsupported = Get-BackendContractProbe 'unsupported'
                modern_invalid_parameter = Get-BackendContractProbe 'invalid-parameter'
            }
        }
        'cleanup' {
            $normal = Apply-SyntheticPointerDestroyOutcome -Result @{
                success = $true
            } -ManagedExceptionText $null
            $successException = Apply-SyntheticPointerDestroyOutcome -Result @{
                success = $true
            } -ManagedExceptionText 'System.InvalidOperationException: destroy invocation failed'
            $failureException = Apply-SyntheticPointerDestroyOutcome -Result @{
                success = $false
                category = 'environment_blocker'
                error = 'injection failed'
                error_code = 50
            } -ManagedExceptionText 'System.InvalidOperationException: destroy invocation failed'
            Emit-Result @{
                success = $true
                normal_success = $normal.success
                normal_cleanup_device_destroy_success = $normal.cleanup_device_destroy_success
                success_exception_success = $successException.success
                success_exception_category = $successException.category
                success_exception_cleanup_device_destroy_success = $successException.cleanup_device_destroy_success
                success_exception_has_error_code = $successException.ContainsKey('error_code')
                success_exception_has_cleanup_error = $successException.ContainsKey('cleanup_device_destroy_error')
                failure_exception_category = $failureException.category
                failure_exception_error = $failureException.error
                failure_exception_error_code = $failureException.error_code
                failure_exception_cleanup_device_destroy_success = $failureException.cleanup_device_destroy_success
                failure_exception_has_cleanup_error = $failureException.ContainsKey('cleanup_device_destroy_error')
                failure_exception_has_cleanup_error_code = $failureException.ContainsKey('cleanup_device_destroy_error_code')
            }
        }
        'middle-click' { Invoke-MiddleClickPathProbe }
        'sequence-fault' { Invoke-SequenceFaultProbe }
        'sequence-names' { Invoke-SequenceNamesProbe }
        'sequence-init-fault' { Invoke-SequenceInitFaultProbe }
        default { Emit-Result @{ success = $false; category = 'usage_error'; error = 'unknown driver contract probe' } }
    }
}

function Cmd-TouchCancel {
    $hwndArg = Require-Arg 'hwnd'
    $fromX = ConvertTo-Int32Argument 'from-x' (Require-Arg 'from-x')
    $fromY = ConvertTo-Int32Argument 'from-y' (Require-Arg 'from-y')

    $hasToX = $Args2.ContainsKey('to-x')
    $hasToY = $Args2.ContainsKey('to-y')
    if ($hasToX -xor $hasToY) { Emit-UsageError '--to-x and --to-y must be supplied together' }
    $toX = $fromX
    $toY = $fromY
    if ($hasToX) {
        $toX = ConvertTo-Int32Argument 'to-x' (Get-Arg 'to-x')
        $toY = ConvertTo-Int32Argument 'to-y' (Get-Arg 'to-y')
    }

    $holdMs = 0
    if ($Args2.ContainsKey('hold-ms')) { $holdMs = ConvertTo-Int32Argument 'hold-ms' (Get-Arg 'hold-ms') }
    if ($holdMs -lt 0 -or $holdMs -gt 2000) { Emit-UsageError '--hold-ms must be between 0 and 2000 milliseconds' }

    $hwnd = Resolve-VisibleTargetHwnd -HwndArg $hwndArg
    if (-not (Test-InteractiveInputDesktop)) { Emit-Result @{ success = $false; category = 'environment_blocker'; error = 'interactive input desktop is unavailable' } }
    Set-VerifiedForeground -Hwnd $hwnd

    $modern = Invoke-SyntheticPointerTouchCancel -HwndArg $hwndArg -FromX $fromX -FromY $fromY -ToX $toX -ToY $toY -HoldMs $holdMs
    if ($modern.fallback) {
        $legacy = Invoke-LegacyTouchCancel -Hwnd $hwnd -HwndArg $hwndArg -FromX $fromX -FromY $fromY -ToX $toX -ToY $toY -HoldMs $holdMs
        Emit-Result $legacy
    }
    Emit-Result $modern
}

# Shared by the bounded direct-input exceptions (touch-cancel, middle point-click): the target
# must be an existing, visible, non-empty top-level window, else target_error.
function Resolve-VisibleTargetHwnd {
    param([string]$HwndArg)
    $hwnd = [IntPtr]::Zero
    try { $hwnd = ConvertTo-Hwnd $HwndArg } catch { Emit-Result @{ success = $false; category = 'target_error'; error = 'invalid HWND' } }
    if ($hwnd -eq [IntPtr]::Zero -or -not [ElwindUI.Win32Driver]::IsWindow($hwnd)) {
        Emit-Result @{ success = $false; category = 'target_error'; error = 'target HWND is invalid or no longer exists' }
    }
    $targetInfo = $null
    try { $targetInfo = Get-WindowInfo -Hwnd $hwnd } catch { Emit-Result @{ success = $false; category = 'target_error'; error = 'target HWND could not be inspected' } }
    if (-not $targetInfo.visible -or $targetInfo.width -le 0 -or $targetInfo.height -le 0) {
        Emit-Result @{ success = $false; category = 'target_error'; error = 'target HWND is not a visible non-empty window' }
    }
    return $hwnd
}

# Makes the HWND the actual foreground window, verified by GetForegroundWindow (never by the
# request's own return value). Returns @{ ok; error; foreground_before; foreground_after }.
function Request-VerifiedForeground {
    param([IntPtr]$Hwnd)
    $before = [ElwindUI.Win32Driver]::GetForegroundWindow()
    try {
        if ([ElwindUI.Win32Driver]::IsIconic($Hwnd)) { [void][ElwindUI.Win32Driver]::ShowWindowAsync($Hwnd, $SW_RESTORE) }
        [void][ElwindUI.Win32Driver]::SetForegroundWindow($Hwnd)
    }
    catch { return @{ ok = $false; error = "foreground request failed: $($_.Exception.Message)" } }
    $deadline = [DateTime]::UtcNow.AddSeconds(3)
    $after = [ElwindUI.Win32Driver]::GetForegroundWindow()
    while (($after -ne $Hwnd) -and ([DateTime]::UtcNow -lt $deadline)) {
        Start-Sleep -Milliseconds 25
        [void][ElwindUI.Win32Driver]::SetForegroundWindow($Hwnd)
        $after = [ElwindUI.Win32Driver]::GetForegroundWindow()
    }
    if ($after -ne $Hwnd) {
        return @{
            ok = $false
            error = 'target window did not become the actual foreground window before injection'
            foreground_before = ('0x{0:X}' -f [int64]$before)
            foreground_after = ('0x{0:X}' -f [int64]$after)
        }
    }
    return @{ ok = $true }
}

# Emitting wrapper used by touch-cancel: environment_blocker before any input is injected.
function Set-VerifiedForeground {
    param([IntPtr]$Hwnd)
    $fg = Request-VerifiedForeground -Hwnd $Hwnd
    if (-not $fg.ok) {
        $r = @{ success = $false; category = 'environment_blocker'; error = $fg.error }
        if ($fg.ContainsKey('foreground_before')) { $r['foreground_before'] = $fg.foreground_before; $r['foreground_after'] = $fg.foreground_after }
        Emit-Result $r
    }
}

function Get-TargetArgs {
    param($TargetPid, $Hwnd)
    if ($Hwnd) {
        $h = ConvertTo-Hwnd $Hwnd
        return @('-w', ([int64]$h).ToString())
    }
    if ($TargetPid) { return @('-a', [string]$TargetPid) }
    Emit-UsageError 'one of --pid or --hwnd is required'
}

# ---------------------------------------------------------------------------
# Commands
# ---------------------------------------------------------------------------

function Cmd-Doctor {
    $winappPath = Get-WinAppPath
    $result = Invoke-WinApp -BackendArgs @('--version')
    # winapp prints a one-time welcome/telemetry banner before the version on a machine's very
    # first invocation ever; the version itself is always the last non-empty stdout line.
    $versionLines = @($result.StdOut -split "`r?`n" | Where-Object { $_.Trim() -ne '' })
    $winappVersion = if ($versionLines.Count -gt 0) { $versionLines[-1].Trim() } else { $result.StdOut.Trim() }
    $sessionId = 0
    try { $sessionId = [System.Diagnostics.Process]::GetCurrentProcess().SessionId } catch { $sessionId = -1 }
    $fgHwnd = [ElwindUI.Win32Driver]::GetForegroundWindow()
    $inputDesktopProbe = 'unknown'
    try {
        $DESKTOP_READOBJECTS = 0x0001
        $h = [ElwindUI.Win32Driver]::OpenInputDesktop(0, $false, $DESKTOP_READOBJECTS)
        if ($h -ne [IntPtr]::Zero) {
            $inputDesktopProbe = 'available'
            [void][ElwindUI.Win32Driver]::CloseDesktop($h)
        }
        else {
            $inputDesktopProbe = 'unavailable'
        }
    }
    catch {
        $inputDesktopProbe = 'unknown'
    }

    if (Test-WinAppMissing $result) {
        Emit-Result @{
            success              = $false
            category             = 'tool_error'
            platform             = 'windows'
            winapp_available     = $false
            install_command      = 'winget install Microsoft.winappcli --source winget'
            error                = "winapp was not found on PATH (or ELWINDUI_WINAPP_PATH is invalid): $winappPath"
            session_id           = $sessionId
            foreground_hwnd      = ('0x{0:X}' -f [int64]$fgHwnd)
            input_desktop_probe  = $inputDesktopProbe
            notes                = @('winapp is an external dependency; this driver never auto-installs it.')
        }
    }

    # A successfully *started* `winapp --version` process is not the same as a *healthy* one --
    # a broken install can still launch and then exit non-zero, or print nothing. Both are
    # tool_error, not success:true; doctor must never claim a healthy backend from process launch
    # alone.
    if (($result.ExitCode -ne 0) -or (-not $winappVersion)) {
        Emit-Result @{
            success              = $false
            category             = 'tool_error'
            platform             = 'windows'
            winapp_available     = $false
            install_command      = 'winget install Microsoft.winappcli --source winget'
            error                = "winapp --version exited with code $($result.ExitCode) or produced no version output"
            backend_exit_code    = $result.ExitCode
            backend_stdout       = $result.StdOut
            backend_stderr       = $result.StdErr
            session_id           = $sessionId
            foreground_hwnd      = ('0x{0:X}' -f [int64]$fgHwnd)
            input_desktop_probe  = $inputDesktopProbe
            notes                = @('winapp launched but did not report a healthy version -- treat this the same as a missing/broken install.')
        }
    }

    $resolvedPath = Resolve-WinAppExecutablePath $winappPath
    $sha256 = $null
    if ($resolvedPath) {
        try { $sha256 = (Get-FileHash -LiteralPath $resolvedPath -Algorithm SHA256).Hash.ToLowerInvariant() } catch { $sha256 = $null }
    }
    $dragHelp = Invoke-WinApp -BackendArgs @('ui', 'drag', '--help')
    $dragDuration = Get-DragDurationCapability -ExitCode $dragHelp.ExitCode -HelpText "$($dragHelp.StdOut)`n$($dragHelp.StdErr)"

    $notes = @('real_mouse_input_available is not reported here; it is proven only by a live case whose application postcondition changed.')
    if ($dragDuration -ne $true) {
        $notes += 'drag --duration-ms is not supported by this winapp (upstream v0.6.1 lacks it). For timed drags, build the approved puchinya/winappCli fork (feature/mouse-drag-duration) and point ELWINDUI_WINAPP_PATH at its winapp.exe; record fork commit, winapp_sha256, and winapp_version with the evidence.'
    }

    Emit-Result @{
        success              = $true
        platform             = 'windows'
        winapp_available     = $true
        winapp_version       = $winappVersion
        winapp_path          = $(if ($resolvedPath) { $resolvedPath } else { $winappPath })
        winapp_sha256        = $sha256
        capabilities         = [ordered]@{
            drag_duration_ms = $dragDuration
            middle_click     = 'driver-exception'
        }
        uia_probe_available  = $true
        session_id           = $sessionId
        foreground_hwnd      = ('0x{0:X}' -f [int64]$fgHwnd)
        input_desktop_probe  = $inputDesktopProbe
        notes                = $notes
    }
}

function Resolve-WinAppExecutablePath {
    param([string]$Path)
    if (Test-Path -LiteralPath $Path -PathType Leaf) { return (Resolve-Path -LiteralPath $Path).Path }
    $cmd = Get-Command $Path -CommandType Application -ErrorAction SilentlyContinue | Select-Object -First 1
    if ($cmd) { return $cmd.Source }
    return $null
}

# true/false when `winapp ui drag --help` answered; "unknown" when the help probe itself failed.
function Get-DragDurationCapability {
    param([int]$ExitCode, [string]$HelpText)
    if ($ExitCode -ne 0 -or -not $HelpText.Trim()) { return 'unknown' }
    return [bool]($HelpText -match '(^|\s)--duration-ms(\s|<|$)')
}

function Cmd-Launch {
    $path = Require-Arg 'path'
    $cwd = Get-Arg 'cwd'
    $timeout = [double](Get-Arg 'wait-window-timeout' 0)
    # Each `--arg <value>` occurrence is collected in order by ConvertTo-ArgMap (see its own
    # comment); read it back as a plain array here regardless of whether zero, one, or many
    # occurrences were given.
    $launchArgs = @()
    if ($Args2.ContainsKey('arg')) { $launchArgs = @($Args2['arg']) }
    # This driver never connects the launched product process's own stdin/stdout/stderr to a
    # driver-owned pipe. Two invariants together make that safe for a caller capturing *this
    # script's own* stdout (as an E2E case driving this script through a nested pwsh invocation
    # does):
    #   1. MakeOwnStdHandlesNonInheritable() (called once, at script startup, before any child is
    #      launched) clears the inherit flag on this process's own standard handles, so the
    #      launched (long-lived) child cannot inherit this script's own stdout pipe and hold its
    #      write end open past this script's own exit -- that inherited-handle propagation was the
    #      original cause of a caller's read never reaching EOF even though this script itself had
    #      already exited.
    #   2. Simply not setting RedirectStandardOutput/Error/Input here means there is no
    #      driver-owned pipe for the child to fill in the first place -- a redirected-but-unread
    #      pipe backpressures the child once the OS buffer fills, which is a *different* deadlock
    #      class than (1) and was rejected as a design (see docs/design/tools/windows_ui_driver_design.md).
    #      A launched process's stdout/stderr is therefore not part of this driver's JSON protocol
    #      and is never captured -- application log capture is out of scope for `launch`.
    # CreateNoWindow additionally suppresses the console-host window Windows would otherwise
    # allocate for this workspace's examples (default console subsystem, no
    # `#![windows_subsystem = "windows"]`), which was separately observed to appear as an extra,
    # nearly-full-screen top-level window for the same PID and get misidentified as the main window.
    $psi = New-Object System.Diagnostics.ProcessStartInfo
    $psi.FileName = $path
    foreach ($a in $launchArgs) { $psi.ArgumentList.Add($a) }
    if ($cwd) { $psi.WorkingDirectory = $cwd }
    $psi.UseShellExecute = $false
    $psi.CreateNoWindow = $true
    try {
        $proc = [System.Diagnostics.Process]::Start($psi)
    }
    catch {
        Emit-Result @{ success = $false; category = 'target_error'; error = "failed to start process: $($_.Exception.Message)" }
    }
    $result = @{ success = $true; pid = $proc.Id; process_path = $path }
    if ($timeout -gt 0) {
        # Poll a cheap, plain .NET Process property -- not Get-WindowsForPid's EnumWindows
        # P/Invoke callback -- so the hot polling loop never repeatedly marshals a fresh PowerShell
        # scriptblock delegate into unmanaged code. That full enumeration (for complete metadata:
        # DPI, monitor, every candidate window) runs exactly once, after a main window exists.
        $deadline = [DateTime]::UtcNow.AddSeconds($timeout)
        $windows = @()
        while ([DateTime]::UtcNow -lt $deadline) {
            $proc.Refresh()
            if ($proc.MainWindowHandle -ne [IntPtr]::Zero) { break }
            Start-Sleep -Milliseconds 100
        }
        if ($proc.MainWindowHandle -ne [IntPtr]::Zero) {
            $windows = Get-WindowsForPid -TargetPid $proc.Id
        }
        if ($windows.Count -eq 1) {
            $result['window'] = $windows[0]
        }
        elseif ($windows.Count -gt 1) {
            $result['windows'] = $windows
            $result['notes'] = @('multiple candidate windows; caller must select by title/geometry')
        }
        else {
            $result['success'] = $false
            $result['category'] = 'target_error'
            $result['error'] = 'no window appeared for the launched process within the timeout'
        }
    }
    Emit-Result $result
}

function Cmd-ListWindows {
    $pid_ = [int](Require-Arg 'pid')
    $showHidden = [bool](Get-Arg 'show-hidden' $false)
    $windows = Get-WindowsForPid -TargetPid $pid_ -ShowHidden $showHidden
    Emit-Result @{ success = $true; pid = $pid_; windows = $windows }
}

function Cmd-FocusWindow {
    $hwndArg = Require-Arg 'hwnd'
    $timeout = [double](Get-Arg 'timeout' 3)
    $hwnd = ConvertTo-Hwnd $hwndArg
    $before = [ElwindUI.Win32Driver]::GetForegroundWindow()
    if ([ElwindUI.Win32Driver]::IsIconic($hwnd)) {
        [void][ElwindUI.Win32Driver]::ShowWindowAsync($hwnd, $SW_RESTORE)
    }
    [void][ElwindUI.Win32Driver]::SetForegroundWindow($hwnd)
    $deadline = [DateTime]::UtcNow.AddSeconds($timeout)
    $after = [ElwindUI.Win32Driver]::GetForegroundWindow()
    while (($after -ne $hwnd) -and ([DateTime]::UtcNow -lt $deadline)) {
        Start-Sleep -Milliseconds 50
        [void][ElwindUI.Win32Driver]::SetForegroundWindow($hwnd)
        $after = [ElwindUI.Win32Driver]::GetForegroundWindow()
    }
    $success = ($after -eq $hwnd)
    $result = @{
        success          = $success
        hwnd             = $hwndArg
        foreground_before = ('0x{0:X}' -f [int64]$before)
        foreground_after  = ('0x{0:X}' -f [int64]$after)
    }
    if (-not $success) {
        $result['category'] = 'environment_blocker'
        $result['error'] = 'target window did not become the actual foreground window within the timeout'
    }
    Emit-Result $result
}

function Invoke-UiaCommand {
    param([string[]]$BaseArgs, [bool]$RequireSuccessTrue = $true)
    $backendArgs = $BaseArgs + @('--json')
    $r = Invoke-WinApp -BackendArgs $backendArgs
    if (Test-WinAppMissing $r) {
        Emit-Result @{
            success          = $false
            category         = 'tool_error'
            error            = 'winapp was not found on PATH (or ELWINDUI_WINAPP_PATH is invalid)'
            install_command  = 'winget install Microsoft.winappcli --source winget'
        }
    }
    $combined = "$($r.StdOut)`n$($r.StdErr)"
    $success = ($r.ExitCode -eq 0)
    $result = @{
        success           = $success
        backend           = $r.Json
        backend_exit_code = $r.ExitCode
    }
    # Only carry the raw streams when they add information beyond the already-parsed `backend`
    # JSON -- an actionable failure, or a stdout that didn't parse as JSON at all.
    if ((-not $success) -or ($null -eq $r.Json)) {
        $result['backend_stdout'] = $r.StdOut
        $result['backend_stderr'] = $r.StdErr
    }
    if (-not $success) {
        $result['category'] = Get-BackendErrorCategory -CombinedText $combined
    }
    Emit-Result $result
}

function Cmd-Inspect {
    $target = Get-TargetArgs -TargetPid (Get-Arg 'pid') -Hwnd (Get-Arg 'hwnd')
    $selector = Get-Arg 'selector'
    $baseArgs = @('ui', 'inspect')
    if ($selector) { $baseArgs += $selector }
    $baseArgs += $target
    if (Get-Arg 'depth') { $baseArgs += @('--depth', (Get-Arg 'depth')) }
    if (Get-Arg 'interactive') { $baseArgs += '--interactive' }
    Invoke-UiaCommand -BaseArgs $baseArgs
}

function Cmd-Search {
    $target = Get-TargetArgs -TargetPid (Get-Arg 'pid') -Hwnd (Get-Arg 'hwnd')
    $query = Require-Arg 'query'
    $baseArgs = @('ui', 'search', $query) + $target
    if (Get-Arg 'max') { $baseArgs += @('--max', (Get-Arg 'max')) }
    Invoke-UiaCommand -BaseArgs $baseArgs
}

function Cmd-Invoke {
    $target = Get-TargetArgs -TargetPid (Get-Arg 'pid') -Hwnd (Get-Arg 'hwnd')
    $selector = Require-Arg 'selector'
    Invoke-UiaCommand -BaseArgs (@('ui', 'invoke', $selector) + $target)
}

function Cmd-GetValue {
    $target = Get-TargetArgs -TargetPid (Get-Arg 'pid') -Hwnd (Get-Arg 'hwnd')
    $selector = Require-Arg 'selector'
    Invoke-UiaCommand -BaseArgs (@('ui', 'get-value', $selector) + $target)
}

function Cmd-SetValue {
    $target = Get-TargetArgs -TargetPid (Get-Arg 'pid') -Hwnd (Get-Arg 'hwnd')
    $selector = Require-Arg 'selector'
    $value = Require-Arg 'value'
    Invoke-UiaCommand -BaseArgs (@('ui', 'set-value', $selector, $value) + $target)
}

function Cmd-GetProperty {
    $target = Get-TargetArgs -TargetPid (Get-Arg 'pid') -Hwnd (Get-Arg 'hwnd')
    $selector = Require-Arg 'selector'
    $baseArgs = @('ui', 'get-property', $selector) + $target
    if (Get-Arg 'property') { $baseArgs += @('-p', (Get-Arg 'property')) }
    Invoke-UiaCommand -BaseArgs $baseArgs
}

function Cmd-SetFocus {
    $target = Get-TargetArgs -TargetPid (Get-Arg 'pid') -Hwnd (Get-Arg 'hwnd')
    $selector = Require-Arg 'selector'
    Invoke-UiaCommand -BaseArgs (@('ui', 'focus', $selector) + $target)
}

function Cmd-WaitFor {
    $target = Get-TargetArgs -TargetPid (Get-Arg 'pid') -Hwnd (Get-Arg 'hwnd')
    $selector = Get-Arg 'selector'
    $baseArgs = @('ui', 'wait-for')
    if ($selector) { $baseArgs += $selector }
    $baseArgs += $target
    if (Get-Arg 'value') { $baseArgs += @('--value', (Get-Arg 'value')) }
    if (Get-Arg 'property') { $baseArgs += @('--property', (Get-Arg 'property')) }
    if (Get-Arg 'contains') { $baseArgs += '--contains' }
    if (Get-Arg 'gone') { $baseArgs += '--gone' }
    $timeoutMs = Get-Arg 'timeout-ms' 5000
    $baseArgs += @('--timeout', $timeoutMs)
    Invoke-UiaCommand -BaseArgs $baseArgs
}

function Cmd-CaptureWindow {
    $target = Get-TargetArgs -TargetPid (Get-Arg 'pid') -Hwnd (Get-Arg 'hwnd')
    $out = Require-Arg 'output'
    $captureScreen = [bool](Get-Arg 'capture-screen' $false)
    $focus = [bool](Get-Arg 'focus' $false)
    $baseArgs = @('ui', 'screenshot') + $target + @('--output', $out)
    if ($captureScreen) { $baseArgs += '--capture-screen' }
    elseif ($focus) { $baseArgs += '--focus' }
    $r = Invoke-WinApp -BackendArgs ($baseArgs + '--json')
    if (Test-WinAppMissing $r) {
        Emit-Result @{ success = $false; category = 'tool_error'; error = 'winapp was not found'; install_command = 'winget install Microsoft.winappcli --source winget' }
    }
    $success = ($r.ExitCode -eq 0)
    $mode = if ($captureScreen) { 'screen' } else { 'window' }
    $result = @{
        success           = $success
        path              = $out
        capture_mode      = $mode
        backend           = $r.Json
        backend_exit_code = $r.ExitCode
        backend_stdout    = $r.StdOut
        backend_stderr    = $r.StdErr
    }
    if ($success -and (Test-Path $out)) {
        $result['file_exists'] = $true
        $result['file_size']   = (Get-Item $out).Length
    }
    elseif ($success) {
        $result['file_exists'] = $false
    }
    if (-not $success) {
        $result['category'] = Get-BackendErrorCategory -CombinedText "$($r.StdOut)`n$($r.StdErr)"
    }
    Emit-Result $result
}

# ---------------------------------------------------------------------------
# Bounded middle point-click exception (design doc Section 4.3). winapp has no middle-button verb,
# so `point-click --button middle` injects one MIDDLEDOWN/MIDDLEUP pair at a point that hit-tests to
# the verified-foreground target window. No held-button state, no cross-command handle. All native
# steps go through a replaceable operation table so the contract suite can prove which
# preconditions stop injection without a GUI (probe `middle-click-path`).
# ---------------------------------------------------------------------------

function Initialize-MiddleClickInterop {
    if (-not ("ElwindUI.MiddleClickInput" -as [type])) {
        Add-Type -Namespace ElwindUI -Name MiddleClickInput -MemberDefinition @"
[DllImport("user32.dll", SetLastError = true)]
public static extern IntPtr SetThreadDpiAwarenessContext(IntPtr dpiContext);
[DllImport("user32.dll")]
public static extern IntPtr GetThreadDpiAwarenessContext();
[DllImport("user32.dll")]
[return: MarshalAs(UnmanagedType.Bool)]
public static extern bool AreDpiAwarenessContextsEqual(IntPtr a, IntPtr b);
[DllImport("user32.dll", SetLastError = true)]
[return: MarshalAs(UnmanagedType.Bool)]
public static extern bool GetWindowRect(IntPtr hWnd, out WINDOW_RECT lpRect);
[DllImport("user32.dll", SetLastError = true)]
[return: MarshalAs(UnmanagedType.Bool)]
public static extern bool SetCursorPos(int x, int y);
[DllImport("user32.dll", SetLastError = true)]
[return: MarshalAs(UnmanagedType.Bool)]
public static extern bool GetCursorPos(out CURSOR_POINT lpPoint);
[DllImport("user32.dll")]
public static extern IntPtr WindowFromPoint(CURSOR_POINT point);
[DllImport("user32.dll")]
public static extern IntPtr GetAncestor(IntPtr hWnd, uint gaFlags);
[DllImport("user32.dll", SetLastError = true)]
public static extern uint SendInput(uint nInputs, MOUSE_INPUT[] pInputs, int cbSize);

[StructLayout(LayoutKind.Sequential)]
public struct CURSOR_POINT { public int X; public int Y; }
[StructLayout(LayoutKind.Sequential)]
public struct WINDOW_RECT { public int Left; public int Top; public int Right; public int Bottom; }

[StructLayout(LayoutKind.Sequential)]
public struct MOUSEINPUT {
    public int dx;
    public int dy;
    public uint mouseData;
    public uint dwFlags;
    public uint time;
    public IntPtr dwExtraInfo;
}

// INPUT with the MOUSEINPUT union member, which is the largest member. Nesting it (rather than
// flattening the fields) keeps the union pointer-aligned, so Marshal.SizeOf matches sizeof(INPUT):
// 40 bytes on x64 (union at offset 8), 28 on x86. A flattened layout is 32 bytes on x64 and
// SendInput rejects it with ERROR_INVALID_PARAMETER (87).
[StructLayout(LayoutKind.Sequential)]
public struct MOUSE_INPUT {
    public uint type;
    public MOUSEINPUT mi;
}

public static int InputSize() { return Marshal.SizeOf(typeof(MOUSE_INPUT)); }

public const uint INPUT_MOUSE = 0;
public const uint GA_ROOT = 2;
public const uint MOUSEEVENTF_MIDDLEDOWN = 0x0020;
public const uint MOUSEEVENTF_MIDDLEUP = 0x0040;
public static readonly IntPtr PER_MONITOR_AWARE_V2 = new IntPtr(-4);

// One SendInput call for all flags, so DOWN and UP are inserted contiguously. Returns the number
// of events accepted and the Win32 error when fewer than all were accepted.
public static uint SendMouseFlags(uint[] flags, out int error) {
    var inputs = new MOUSE_INPUT[flags.Length];
    for (int i = 0; i < flags.Length; i++) {
        inputs[i].type = INPUT_MOUSE;
        inputs[i].mi.dwFlags = flags[i];
    }
    uint sent = SendInput((uint)inputs.Length, inputs, Marshal.SizeOf(typeof(MOUSE_INPUT)));
    error = sent == inputs.Length ? 0 : Marshal.GetLastWin32Error();
    return sent;
}

public static IntPtr RootAtPoint(int x, int y) {
    var p = new CURSOR_POINT { X = x, Y = y };
    IntPtr hit = WindowFromPoint(p);
    return hit == IntPtr.Zero ? IntPtr.Zero : GetAncestor(hit, GA_ROOT);
}
"@
    }
}

$script:MiddleDown = [uint32]0x0020
$script:MiddleUp = [uint32]0x0040

function Test-PointInWindowRect {
    param([int]$X, [int]$Y, [int]$Left, [int]$Top, [int]$Right, [int]$Bottom)
    return ($X -ge $Left) -and ($X -lt $Right) -and ($Y -ge $Top) -and ($Y -lt $Bottom)
}

# The real native operation table. Every member returns plain data; none emits or exits.
function New-MiddleClickNative {
    Initialize-MiddleClickInterop
    return @{
        EnterPmv2 = {
            $previous = [ElwindUI.MiddleClickInput]::SetThreadDpiAwarenessContext([ElwindUI.MiddleClickInput]::PER_MONITOR_AWARE_V2)
            if ($previous -eq [IntPtr]::Zero) {
                return @{ ok = $false; error_code = [Runtime.InteropServices.Marshal]::GetLastWin32Error() }
            }
            $current = [ElwindUI.MiddleClickInput]::GetThreadDpiAwarenessContext()
            $ok = [ElwindUI.MiddleClickInput]::AreDpiAwarenessContextsEqual($current, [ElwindUI.MiddleClickInput]::PER_MONITOR_AWARE_V2)
            return @{ ok = $ok; previous = $previous }
        }
        RestoreDpi = { param($Previous) [void][ElwindUI.MiddleClickInput]::SetThreadDpiAwarenessContext($Previous) }
        GetRect = {
            param([IntPtr]$Hwnd)
            $r = New-Object ElwindUI.MiddleClickInput+WINDOW_RECT
            if (-not [ElwindUI.MiddleClickInput]::GetWindowRect($Hwnd, [ref]$r)) { return @{ ok = $false } }
            return @{ ok = $true; left = $r.Left; top = $r.Top; right = $r.Right; bottom = $r.Bottom }
        }
        InteractiveDesktop = { Test-InteractiveInputDesktop }
        MakeForeground = { param([IntPtr]$Hwnd) Request-VerifiedForeground -Hwnd $Hwnd }
        Foreground = { [ElwindUI.Win32Driver]::GetForegroundWindow() }
        SetCursor = {
            param([int]$X, [int]$Y)
            $ok = [ElwindUI.MiddleClickInput]::SetCursorPos($X, $Y)
            return @{ ok = $ok; error_code = $(if ($ok) { 0 } else { [Runtime.InteropServices.Marshal]::GetLastWin32Error() }) }
        }
        GetCursor = {
            $p = New-Object ElwindUI.MiddleClickInput+CURSOR_POINT
            $ok = [ElwindUI.MiddleClickInput]::GetCursorPos([ref]$p)
            return @{ ok = $ok; x = $p.X; y = $p.Y }
        }
        RootAtPoint = { param([int]$X, [int]$Y) [ElwindUI.MiddleClickInput]::RootAtPoint($X, $Y) }
        Send = {
            param([uint32[]]$Flags)
            $err = 0
            $sent = [ElwindUI.MiddleClickInput]::SendMouseFlags($Flags, [ref]$err)
            return @{ sent = [int]$sent; error_code = $err }
        }
    }
}

function New-MiddleClickBlocker {
    param([string]$Category, [string]$Message, [hashtable]$Extra = @{})
    $r = @{ success = $false; category = $Category; error = $Message; sequence = 'none' }
    foreach ($k in $Extra.Keys) { $r[$k] = $Extra[$k] }
    return $r
}

# Runs every precondition and the injection through $Native. Returns the result hashtable; never
# emits. Any precondition failure returns before $Native.Send is called.
function Invoke-MiddleClickCore {
    param([IntPtr]$Hwnd, [int]$X, [int]$Y, [hashtable]$Native)
    $dpi = & $Native.EnterPmv2
    if (-not $dpi.ok) {
        return New-MiddleClickBlocker 'environment_blocker' 'per-monitor-v2 DPI awareness could not be established on the injecting thread' @{ error_code = $dpi.error_code }
    }
    try {
        $rect = & $Native.GetRect $Hwnd
        if (-not $rect.ok) { return New-MiddleClickBlocker 'target_error' 'target window bounds could not be read' }
        $windowRect = @{ left = $rect.left; top = $rect.top; right = $rect.right; bottom = $rect.bottom }
        if (-not (Test-PointInWindowRect -X $X -Y $Y -Left $rect.left -Top $rect.top -Right $rect.right -Bottom $rect.bottom)) {
            return New-MiddleClickBlocker 'usage_error' 'point is outside the target window rect (physical screen pixels)' @{ window_rect = $windowRect }
        }
        if (-not (& $Native.InteractiveDesktop)) { return New-MiddleClickBlocker 'environment_blocker' 'interactive input desktop is unavailable' }
        $fg = & $Native.MakeForeground $Hwnd
        if (-not $fg.ok) {
            return New-MiddleClickBlocker 'environment_blocker' $fg.error @{ foreground_before = $fg.foreground_before; foreground_after = $fg.foreground_after }
        }

        # Activation can move or resize the window: re-read the rect after the foreground change.
        $rect = & $Native.GetRect $Hwnd
        if (-not $rect.ok) { return New-MiddleClickBlocker 'target_error' 'target window bounds could not be read after activation' }
        $windowRect = @{ left = $rect.left; top = $rect.top; right = $rect.right; bottom = $rect.bottom }
        if (-not (Test-PointInWindowRect -X $X -Y $Y -Left $rect.left -Top $rect.top -Right $rect.right -Bottom $rect.bottom)) {
            return New-MiddleClickBlocker 'environment_blocker' 'target window moved during activation; the point is no longer inside it' @{ window_rect = $windowRect }
        }

        $cursorSet = & $Native.SetCursor $X $Y
        if (-not $cursorSet.ok) {
            return New-MiddleClickBlocker 'environment_blocker' "SetCursorPos failed: $(Get-Win32ErrorDescription $cursorSet.error_code)" @{ error_code = $cursorSet.error_code }
        }
        $cursor = & $Native.GetCursor
        if (-not $cursor.ok -or $cursor.x -ne $X -or $cursor.y -ne $Y) {
            return New-MiddleClickBlocker 'environment_blocker' 'cursor did not reach the requested point before injection' @{ cursor = @{ x = $cursor.x; y = $cursor.y } }
        }

        # Foreground is not the mouse destination: the point must hit-test to the target's own
        # top-level window (GA_ROOT, so an owned popup or another topmost window does not qualify).
        $hitRoot = [IntPtr](& $Native.RootAtPoint $X $Y)
        if ($hitRoot -ne $Hwnd) {
            return New-MiddleClickBlocker 'environment_blocker' 'the point is covered by another window; it does not hit-test to the target window' @{ hit_root = ('0x{0:X}' -f [int64]$hitRoot); window_rect = $windowRect }
        }
        $foreground = [IntPtr](& $Native.Foreground)
        if ($foreground -ne $Hwnd) {
            return New-MiddleClickBlocker 'environment_blocker' 'target window lost the foreground before injection' @{ foreground_after = ('0x{0:X}' -f [int64]$foreground) }
        }

        $send = & $Native.Send @($script:MiddleDown, $script:MiddleUp)
        $result = $null
        if ($send.sent -eq 2) {
            $result = @{ success = $true; sequence = 'down-up' }
        }
        elseif ($send.sent -eq 1) {
            # Partial insertion: DOWN is in the queue without its UP. Release it once.
            $cleanup = & $Native.Send @($script:MiddleUp)
            if ($cleanup.sent -eq 1) {
                $result = @{ success = $true; sequence = 'down-up'; up_cleanup = $true; first_error_code = $send.error_code }
            }
            else {
                $result = @{ success = $false; category = 'tool_error'; error = "SendInput rejected MIDDLEUP after MIDDLEDOWN: $(Get-Win32ErrorDescription $cleanup.error_code)"; error_code = $cleanup.error_code; sequence = 'down-only' }
            }
        }
        else {
            $result = @{ success = $false; category = 'tool_error'; error = "SendInput rejected the middle click: $(Get-Win32ErrorDescription $send.error_code)"; error_code = $send.error_code; sequence = 'none' }
        }
        $result['window_rect'] = $windowRect
        $result['hit_root'] = ('0x{0:X}' -f [int64]$hitRoot)
        return $result
    }
    finally {
        & $Native.RestoreDpi $dpi.previous
    }
}

function Invoke-MiddlePointClick {
    param([string]$HwndArg, [int]$X, [int]$Y)
    $hwnd = Resolve-VisibleTargetHwnd -HwndArg $HwndArg
    $outcome = Invoke-MiddleClickCore -Hwnd $hwnd -X $X -Y $Y -Native (New-MiddleClickNative)
    $outcome['hwnd'] = $HwndArg
    $outcome['point'] = @{ x = $X; y = $Y }
    $outcome['button'] = 'middle'
    $outcome['injection'] = 'driver-middle-click'
    Emit-Result $outcome
}

# Deterministic fake native table for the contract probe: records every call, injects nothing.
function New-FakeMiddleClickNative {
    param([hashtable]$State)
    $s = $State
    return @{
        EnterPmv2 = { $s.calls.Add('EnterPmv2'); if ($s.dpi_fail) { return @{ ok = $false; error_code = 5 } }; return @{ ok = $true; previous = [IntPtr]7 } }.GetNewClosure()
        RestoreDpi = { param($Previous) $s.calls.Add("RestoreDpi:$Previous") }.GetNewClosure()
        GetRect = {
            param($Hwnd)
            $s.rect_reads++
            $s.calls.Add('GetRect')
            if ($s.rect_reads -ge 2 -and $s.moved) { return @{ ok = $true; left = 500; top = 500; right = 700; bottom = 700 } }
            return @{ ok = $true; left = 100; top = 100; right = 300; bottom = 300 }
        }.GetNewClosure()
        InteractiveDesktop = { $s.calls.Add('InteractiveDesktop'); return (-not $s.no_desktop) }.GetNewClosure()
        MakeForeground = { param($Hwnd) $s.calls.Add('MakeForeground'); if ($s.fg_fail) { return @{ ok = $false; error = 'target window did not become the actual foreground window before injection' } }; return @{ ok = $true } }.GetNewClosure()
        Foreground = { $s.calls.Add('Foreground'); if ($s.fg_lost) { return [IntPtr]99 }; return [IntPtr]4660 }.GetNewClosure()
        SetCursor = { param($X, $Y) $s.calls.Add('SetCursor'); return @{ ok = $true; error_code = 0 } }.GetNewClosure()
        GetCursor = { $s.calls.Add('GetCursor'); if ($s.cursor_off) { return @{ ok = $true; x = 1; y = 1 } }; return @{ ok = $true; x = 150; y = 150 } }.GetNewClosure()
        RootAtPoint = { param($X, $Y) $s.calls.Add('RootAtPoint'); if ($s.covered) { return [IntPtr]77 }; return [IntPtr]4660 }.GetNewClosure()
        Send = {
            param([uint32[]]$Flags)
            $s.sends.Add(($Flags | ForEach-Object { '0x{0:X2}' -f $_ }) -join '+')
            $answer = $s.send_results[$s.sends.Count - 1]
            return @{ sent = $answer[0]; error_code = $answer[1] }
        }.GetNewClosure()
    }
}

function Invoke-MiddleClickPathProbe {
    $scenarios = [ordered]@{
        normal          = @{ send_results = @(, @(2, 0)) }
        dpi_fail        = @{ dpi_fail = $true }
        outside         = @{ x = 400 }
        no_desktop      = @{ no_desktop = $true }
        fg_fail         = @{ fg_fail = $true }
        moved           = @{ moved = $true }
        cursor_off      = @{ cursor_off = $true }
        covered         = @{ covered = $true }
        fg_lost         = @{ fg_lost = $true }
        partial_ok      = @{ send_results = @(@(1, 5), @(1, 0)) }
        partial_fail    = @{ send_results = @(@(1, 5), @(0, 87)) }
        none_sent       = @{ send_results = @(, @(0, 87)) }
    }
    $out = [ordered]@{ success = $true }
    foreach ($name in $scenarios.Keys) {
        $state = @{ calls = [System.Collections.Generic.List[string]]::new(); sends = [System.Collections.Generic.List[string]]::new(); rect_reads = 0; send_results = @(, @(2, 0)) }
        foreach ($k in $scenarios[$name].Keys) { $state[$k] = $scenarios[$name][$k] }
        $x = if ($state.ContainsKey('x')) { $state.x } else { 150 }
        $r = Invoke-MiddleClickCore -Hwnd ([IntPtr]4660) -X $x -Y 150 -Native (New-FakeMiddleClickNative -State $state)
        $out[$name] = [ordered]@{
            success     = $r.success
            category    = $r.category
            sequence    = $r.sequence
            error_code  = $r.error_code
            up_cleanup  = $r.up_cleanup
            sends       = @($state.sends)
            restored    = ($state.calls -contains 'RestoreDpi:7')
            hit_tested  = ($state.calls -contains 'RootAtPoint')
            rect_reads  = $state.rect_reads
        }
    }
    Initialize-MiddleClickInterop
    $out['input_size'] = [ElwindUI.MiddleClickInput]::InputSize()
    $out['pointer_size'] = [IntPtr]::Size
    $out['flags'] = @(('0x{0:X2}' -f $script:MiddleDown), ('0x{0:X2}' -f $script:MiddleUp))
    $out['in_top_left'] = Test-PointInWindowRect -X 100 -Y 50 -Left 100 -Top 50 -Right 300 -Bottom 250
    $out['in_inner'] = Test-PointInWindowRect -X 299 -Y 249 -Left 100 -Top 50 -Right 300 -Bottom 250
    $out['out_right'] = Test-PointInWindowRect -X 300 -Y 100 -Left 100 -Top 50 -Right 300 -Bottom 250
    $out['out_bottom'] = Test-PointInWindowRect -X 150 -Y 250 -Left 100 -Top 50 -Right 300 -Bottom 250
    $out['out_left'] = Test-PointInWindowRect -X 99 -Y 100 -Left 100 -Top 50 -Right 300 -Bottom 250
    $out['out_negative'] = Test-PointInWindowRect -X -5 -Y 100 -Left -10 -Top 50 -Right -5 -Bottom 250
    $out['drag_duration_yes'] = Get-DragDurationCapability -ExitCode 0 -HelpText "  --duration-ms <duration-ms>  Movement time"
    $out['drag_duration_no'] = Get-DragDurationCapability -ExitCode 0 -HelpText "  --hold-ms <hold-ms>  --dwell-ms <dwell-ms>"
    $out['drag_duration_failed'] = Get-DragDurationCapability -ExitCode 1 -HelpText "boom"
    $out['drag_duration_empty'] = Get-DragDurationCapability -ExitCode 0 -HelpText "  "
    Emit-Result ([hashtable]$out)
}

function Cmd-PointClick {
    $button = Get-Arg 'button' 'left'
    if ($button -notin @('left', 'right', 'middle')) {
        Emit-UsageError '--button must be one of: left, right, middle'
    }
    if ($button -eq 'middle') {
        if (-not $Args2.ContainsKey('hwnd')) { Emit-UsageError 'point-click --button middle requires --hwnd (--pid is not accepted)' }
        $mx = ConvertTo-Int32Argument 'x' (Require-Arg 'x')
        $my = ConvertTo-Int32Argument 'y' (Require-Arg 'y')
        Invoke-MiddlePointClick -HwndArg (Get-Arg 'hwnd') -X $mx -Y $my
    }
    $target = Get-TargetArgs -TargetPid (Get-Arg 'pid') -Hwnd (Get-Arg 'hwnd')
    $x = Require-Arg 'x'
    $y = Require-Arg 'y'
    # winapp has no raw-coordinate click verb; a zero-distance real-mouse drag at the same point
    # is the documented-equivalent primitive (see design doc Section 4 / contract Section 2.11).
    $baseArgs = @('ui', 'drag', "$x,$y", "$x,$y") + $target
    if ($button -eq 'right') { $baseArgs += '--right' }
    $r = Invoke-WinApp -BackendArgs ($baseArgs + '--json')
    if (Test-WinAppMissing $r) {
        Emit-Result @{ success = $false; category = 'tool_error'; error = 'winapp was not found'; install_command = 'winget install Microsoft.winappcli --source winget' }
    }
    $success = ($r.ExitCode -eq 0)
    $result = @{
        success           = $success
        point             = @{ x = [int]$x; y = [int]$y }
        button            = $button
        backend           = $r.Json
        backend_exit_code = $r.ExitCode
        backend_stdout    = $r.StdOut
        backend_stderr    = $r.StdErr
    }
    if (-not $success) {
        $result['category'] = Get-BackendErrorCategory -CombinedText "$($r.StdOut)`n$($r.StdErr)"
    }
    Emit-Result $result
}

function Cmd-Hover {
    # Thin pass-through to external `winapp ui hover`: real SendInput pointer movement to the
    # selected element's centre, then a stationary dwell. No local mouse injection.
    $target = Get-TargetArgs -TargetPid (Get-Arg 'pid') -Hwnd (Get-Arg 'hwnd')
    $selector = Require-Arg 'selector'
    $baseArgs = @('ui', 'hover', $selector) + $target
    if ($Args2.ContainsKey('dwell-ms')) {
        $dwellMs = ConvertTo-Int32Argument 'dwell-ms' (Get-Arg 'dwell-ms')
        if ($dwellMs -lt 0 -or $dwellMs -gt 60000) {
            Emit-UsageError '--dwell-ms must be between 0 and 60000 milliseconds'
        }
        $baseArgs += @('--dwell-time', $dwellMs)
    }
    Invoke-UiaCommand -BaseArgs $baseArgs
}

function Cmd-Drag {
    $target = Get-TargetArgs -TargetPid (Get-Arg 'pid') -Hwnd (Get-Arg 'hwnd')
    $from = if (Get-Arg 'from-selector') { Get-Arg 'from-selector' } else { "$(Require-Arg 'from-x'),$(Require-Arg 'from-y')" }
    $to = if (Get-Arg 'to-selector') { Get-Arg 'to-selector' } else { "$(Require-Arg 'to-x'),$(Require-Arg 'to-y')" }
    $button = Get-Arg 'button' 'left'
    $baseArgs = @('ui', 'drag', $from, $to) + $target
    if ($button -eq 'right') { $baseArgs += '--right' }
    if (Get-Arg 'hold-ms') { $baseArgs += @('--hold-ms', (Get-Arg 'hold-ms')) }
    if ($Args2.ContainsKey('duration-ms')) {
        $durationMs = ConvertTo-Int32Argument 'duration-ms' (Get-Arg 'duration-ms')
        if ($durationMs -lt 1 -or $durationMs -gt 60000) {
            Emit-UsageError '--duration-ms must be between 1 and 60000 milliseconds'
        }
        $baseArgs += @('--duration-ms', $durationMs)
    }
    if (Get-Arg 'dwell-ms') { $baseArgs += @('--dwell-ms', (Get-Arg 'dwell-ms')) }
    Invoke-UiaCommand -BaseArgs $baseArgs
}

function Cmd-SendKeys {
    $target = Get-TargetArgs -TargetPid (Get-Arg 'pid') -Hwnd (Get-Arg 'hwnd')
    $keys = Require-Arg 'keys'
    $via = Get-Arg 'via' 'send-input'
    $baseArgs = @('ui', 'send-keys', $keys) + $target + @('--via', $via)
    if (Get-Arg 'target') { $baseArgs += @('--target', (Get-Arg 'target')) }
    if (Get-Arg 'verbatim') { $baseArgs += '--verbatim' }
    if (Get-Arg 'allow-system-keys') { $baseArgs += '--allow-system-keys' }
    Invoke-UiaCommand -BaseArgs $baseArgs
}

function Cmd-MoveWindow {
    $hwnd = ConvertTo-Hwnd (Require-Arg 'hwnd')
    $left = [int](Require-Arg 'left')
    $top = [int](Require-Arg 'top')
    $before = Get-WindowInfo -Hwnd $hwnd
    [void][ElwindUI.Win32Driver]::SetWindowPos($hwnd, [IntPtr]::Zero, $left, $top, 0, 0, ($SWP_NOZORDER -bor $SWP_NOACTIVATE -bor 0x0001))
    $after = Get-WindowInfo -Hwnd $hwnd
    Emit-Result @{ success = $true; before = $before; after = $after }
}

function Cmd-ResizeWindow {
    $hwnd = ConvertTo-Hwnd (Require-Arg 'hwnd')
    $width = [int](Require-Arg 'width')
    $height = [int](Require-Arg 'height')
    $before = Get-WindowInfo -Hwnd $hwnd
    [void][ElwindUI.Win32Driver]::SetWindowPos($hwnd, [IntPtr]::Zero, 0, 0, $width, $height, ($SWP_NOZORDER -bor $SWP_NOACTIVATE -bor 0x0002))
    $after = Get-WindowInfo -Hwnd $hwnd
    Emit-Result @{ success = $true; before = $before; after = $after }
}

function Cmd-Terminate {
    $pid_ = [int](Require-Arg 'pid')
    $timeout = [double](Get-Arg 'timeout' 5)
    try {
        $proc = Get-Process -Id $pid_ -ErrorAction Stop
    }
    catch {
        Emit-Result @{ success = $true; pid = $pid_; terminated = $true; forced = $false; notes = @('process was already gone') }
    }
    $forced = $false
    $graceful = $proc.CloseMainWindow()
    if ($graceful) {
        $exited = $proc.WaitForExit([int]($timeout * 1000))
        if (-not $exited) {
            $forced = $true
            Stop-Process -Id $pid_ -Force -ErrorAction SilentlyContinue
        }
    }
    else {
        $forced = $true
        Stop-Process -Id $pid_ -Force -ErrorAction SilentlyContinue
    }
    Start-Sleep -Milliseconds 200
    $stillAlive = $true
    try { Get-Process -Id $pid_ -ErrorAction Stop | Out-Null } catch { $stillAlive = $false }
    Emit-Result @{ success = (-not $stillAlive); pid = $pid_; terminated = (-not $stillAlive); forced = $forced }
}

# ---------------------------------------------------------------------------
# capture-sequence -- the second bounded in-process exception (after touch-cancel). Timed acceptance
# evidence needs a click, screen captures, and UIA reads a few hundred milliseconds apart, which
# per-command process startup (2-3 s each) cannot provide. One invocation executes a fixed JSON
# step list in order; waits are plain sleeps; every step is stamped with UTC and the elapsed
# milliseconds of one Stopwatch. Coordinates are resolved before the timed steps (`locate-*`), the
# click requires a verified foreground target, and captures stay in memory until the end.
# ---------------------------------------------------------------------------

function Initialize-SequenceInterop {
    if (-not ("ElwindUI.SequenceInput" -as [type])) {
        Add-Type -Namespace ElwindUI -Name SequenceInput -MemberDefinition @"
[DllImport("user32.dll")]
public static extern IntPtr SetProcessDpiAwarenessContext(IntPtr value);
[DllImport("user32.dll")]
[return: MarshalAs(UnmanagedType.Bool)]
public static extern bool SetCursorPos(int x, int y);
[DllImport("user32.dll")]
public static extern void mouse_event(uint dwFlags, uint dx, uint dy, uint dwData, UIntPtr dwExtraInfo);
public static void LeftClick(int x, int y) {
    SetCursorPos(x, y);
    mouse_event(0x0002, 0, 0, 0, UIntPtr.Zero);
    mouse_event(0x0004, 0, 0, 0, UIntPtr.Zero);
}
"@
    }
    # Per-monitor-v2 awareness so window rects, UIA bounds, cursor and capture share physical px.
    [void][ElwindUI.SequenceInput]::SetProcessDpiAwarenessContext([IntPtr](-4))
    Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes, System.Drawing.Common
}

function Get-SequenceWindowRect {
    param([IntPtr]$Handle)
    $r = New-Object ElwindUI.Win32Driver+RECT
    [void][ElwindUI.Win32Driver]::GetWindowRect($Handle, [ref]$r)
    return $r
}

# Captures a screen rect into a new Bitmap. The Graphics is always disposed; the Bitmap is disposed
# here unless it is returned, so a failed copy never leaks or hands back a half-made frame.
# `-Copy` and `-Track` are internal seams for the contract probe only (a substitute copy action and a
# list that records every allocated object so disposal can be checked); the command never sets them.
function New-SequenceCapture {
    param($Rect, [scriptblock]$Copy = $null, [System.Collections.Generic.List[object]]$Track = $null)
    $w = $Rect.Right - $Rect.Left; $h = $Rect.Bottom - $Rect.Top
    $bmp = $null; $g = $null; $handedOver = $false
    try {
        $bmp = [System.Drawing.Bitmap]::new($w, $h)
        if ($null -ne $Track) { $Track.Add($bmp) }
        $g = [System.Drawing.Graphics]::FromImage($bmp)
        if ($null -ne $Track) { $Track.Add($g) }
        if ($Copy) { & $Copy $g }
        else { $g.CopyFromScreen($Rect.Left, $Rect.Top, 0, 0, [System.Drawing.Size]::new($w, $h)) }
        $handedOver = $true
        return $bmp
    }
    finally {
        if ($null -ne $g) { $g.Dispose() }
        if (-not $handedOver -and $null -ne $bmp) { $bmp.Dispose() }
    }
}

function Get-SequenceBounds {
    param($Element)
    if ($null -eq $Element) { return $null }
    try {
        $b = $Element.Current.BoundingRectangle
        if ($b.IsEmpty) { return $null }
        return [ordered]@{ x = [int]$b.X; y = [int]$b.Y; width = [int]$b.Width; height = [int]$b.Height; name = $Element.Current.Name }
    }
    catch { return $null }
}

# Side-effect-free preflight of every capture step's name. Returns an error message or $null.
# A name is one ASCII basename: ^[A-Za-z0-9][A-Za-z0-9_-]{0,63}$, not a Windows device name, and
# unique within the invocation (OrdinalIgnoreCase, before '.png' is appended).
function Test-SequenceCaptureNames {
    param([object[]]$Steps)
    $reserved = @('CON', 'PRN', 'AUX', 'NUL') + (1..9 | ForEach-Object { "COM$_"; "LPT$_" })
    $seen = [System.Collections.Generic.HashSet[string]]::new([System.StringComparer]::OrdinalIgnoreCase)
    for ($i = 0; $i -lt $Steps.Count; $i++) {
        $s = $Steps[$i]
        if ($s.op -ne 'capture') { continue }
        $name = $s.name
        if (-not ($name -is [string])) { return "step ${i}: capture.name must be a string" }
        if ($name -cnotmatch '^[A-Za-z0-9][A-Za-z0-9_-]{0,63}$') { return "step ${i}: capture.name '$name' must match ^[A-Za-z0-9][A-Za-z0-9_-]{0,63}$" }
        if ($reserved -contains $name.ToUpperInvariant()) { return "step ${i}: capture.name '$name' is a reserved Windows device name" }
        if (-not $seen.Add($name)) { return "step ${i}: capture.name '$name' duplicates an earlier capture name (case-insensitive)" }
    }
    return $null
}

# Raises a step failure carrying its result category for Invoke-SequenceGuarded.
function New-SequenceFailure {
    param([string]$Category, [string]$Message)
    $e = [System.InvalidOperationException]::new($Message)
    $e.Data['sequence_category'] = $Category
    return $e
}

# Writes bytes through a new file only (FileMode.CreateNew): an existing file is never replaced.
function Save-SequencePngNew {
    param([System.Drawing.Bitmap]$Bitmap, [string]$Path)
    $stream = $null
    try {
        $stream = [System.IO.FileStream]::new($Path, [System.IO.FileMode]::CreateNew, [System.IO.FileAccess]::Write, [System.IO.FileShare]::None)
        $Bitmap.Save($stream, [System.Drawing.Imaging.ImageFormat]::Png)
    }
    finally {
        if ($null -ne $stream) { $stream.Dispose() }
    }
}

function Save-SequenceResultNew {
    param([hashtable]$Result, [string]$Path)
    $bytes = [System.Text.UTF8Encoding]::new($false).GetBytes(($Result | ConvertTo-Json -Depth 8))
    $stream = $null
    try {
        $stream = [System.IO.FileStream]::new($Path, [System.IO.FileMode]::CreateNew, [System.IO.FileAccess]::Write, [System.IO.FileShare]::None)
        $stream.Write($bytes, 0, $bytes.Length)
    }
    finally {
        if ($null -ne $stream) { $stream.Dispose() }
    }
}

# Runs validated steps through $StepRunner (param: step, record, frames list, state), then persists
# the captured frames and the result into the already-created, invocation-owned $OutDir. Any step
# failure stops the sequence (no later step, in particular no later click, runs). Frames are saved
# independently with CreateNew; every Bitmap is disposed in `finally`. The primary failure is never
# replaced by a later save or cleanup error. Returns the result hashtable; the caller emits it once.
function Invoke-SequenceGuarded {
    param([object[]]$Steps, [string]$OutDir, [long]$Hwnd, [scriptblock]$StepRunner, [hashtable]$State)
    $frames = [System.Collections.Generic.List[object]]::new()
    $records = [System.Collections.Generic.List[object]]::new()
    $files = [System.Collections.Generic.List[string]]::new()
    $saveErrors = [System.Collections.Generic.List[object]]::new()
    $cleanupErrors = [System.Collections.Generic.List[string]]::new()
    $fail = $null
    $sw = [System.Diagnostics.Stopwatch]::StartNew()
    try {
        for ($i = 0; $i -lt $Steps.Count; $i++) {
            $s = $Steps[$i]
            $rec = [ordered]@{ index = $i; op = $s.op; utc = (Get-Date).ToUniversalTime().ToString('yyyy-MM-ddTHH:mm:ss.fffZ'); t_start_ms = [math]::Round($sw.Elapsed.TotalMilliseconds, 1) }
            try {
                & $StepRunner $s $rec $frames $State
                $rec.status = 'ok'
            }
            catch {
                $ex = $_.Exception
                $category = if ($ex.Data.Contains('sequence_category')) { [string]$ex.Data['sequence_category'] } else { 'tool_error' }
                $rec.status = 'failed'; $rec.error = $ex.Message
                $fail = @{ category = $category; error = $ex.Message; stage = 'step'; failed_step_index = $i; failed_step_op = [string]$s.op }
            }
            $rec.t_end_ms = [math]::Round($sw.Elapsed.TotalMilliseconds, 1)
            $records.Add($rec)
            if ($fail) { break }
        }
        foreach ($f in $frames) {
            $path = Join-Path $OutDir ($f.name + '.png')
            try {
                Save-SequencePngNew -Bitmap $f.bmp -Path $path
                $files.Add($path)
            }
            catch {
                $saveErrors.Add([ordered]@{ name = $f.name; path = $path; error = $_.Exception.Message })
                if (-not $fail) { $fail = @{ category = 'tool_error'; error = "PNG save failed for '$($f.name)': $($_.Exception.Message)"; stage = 'save-png'; failed_step_index = $null; failed_step_op = $null } }
            }
        }
    }
    catch {
        if (-not $fail) { $fail = @{ category = 'tool_error'; error = "unexpected failure: $($_.Exception.Message)"; stage = 'run'; failed_step_index = $null; failed_step_op = $null } }
    }
    finally {
        $sw.Stop()
        foreach ($f in $frames) {
            try { $f.bmp.Dispose() } catch { $cleanupErrors.Add("dispose '$($f.name)': $($_.Exception.Message)") }
        }
    }
    if (-not $fail -and $cleanupErrors.Count -gt 0) {
        $fail = @{ category = 'tool_error'; error = 'cleanup failed'; stage = 'cleanup'; failed_step_index = $null; failed_step_op = $null }
    }
    $result = @{ success = ($null -eq $fail); hwnd = $Hwnd; output_dir = $OutDir; steps = @($records); files = @($files) }
    if ($fail) {
        $result['category'] = $fail.category; $result['error'] = $fail.error; $result['failure_stage'] = $fail.stage
        $result['failed_step_index'] = $fail.failed_step_index; $result['failed_step_op'] = $fail.failed_step_op
    }
    if ($saveErrors.Count -gt 0) { $result['save_errors'] = @($saveErrors) }
    if ($cleanupErrors.Count -gt 0) { $result['cleanup_errors'] = @($cleanupErrors) }
    return (Complete-SequenceResult -Result $result -OutDir $OutDir)
}

# Persists the result once as `<OutDir>/sequence-result.json` with CreateNew (never replacing a file)
# and records the outcome only in the returned (stdout) result: `result_json_persisted` and, on
# failure, `result_json_error`. A failure that already exists keeps its category, error, and stage;
# only an otherwise successful run becomes `tool_error` / `result-json`. Never emits.
function Complete-SequenceResult {
    param([hashtable]$Result, [string]$OutDir)
    $priorFailure = ($Result['success'] -eq $false)
    $resultPath = Join-Path $OutDir 'sequence-result.json'
    try {
        Save-SequenceResultNew -Result $Result -Path $resultPath
        $Result['result_json_persisted'] = $true
    }
    catch {
        $Result['result_json_persisted'] = $false
        $Result['result_json_error'] = $_.Exception.Message
        $Result['success'] = $false
        if (-not $priorFailure) { $Result['category'] = 'tool_error'; $Result['error'] = "sequence-result.json was not persisted: $($_.Exception.Message)"; $Result['failure_stage'] = 'result-json' }
    }
    return $Result
}

# Resolves the UIA root inside the guarded lifecycle (after the invocation-owned output directory
# exists). Only a non-null root proceeds to Invoke-SequenceGuarded; otherwise no step runs and an
# `initialization` failure is persisted and returned. Classification: a null root is target_error; a
# categorized failure keeps its category; any other exception re-checks the HWND (gone: target_error,
# alive or re-check failed: tool_error). `$RootResolver` exists so contract probes can inject faults;
# it is not a product setting. Never emits.
function Invoke-SequenceWithRoot {
    param([object[]]$Steps, [string]$OutDir, [IntPtr]$Hwnd, [scriptblock]$RootResolver, [scriptblock]$StepRunner)
    $category = $null; $message = $null
    $state = $null
    try {
        $root = & $RootResolver $Hwnd
        if ($null -eq $root) {
            $category = 'target_error'; $message = "UIA root not available for hwnd $([int64]$Hwnd)"
        }
        else {
            $state = @{ root = $root; hwnd = $Hwnd; points = @{}; cache = @{} }
        }
    }
    catch {
        $ex = $_.Exception
        $message = "UIA root initialization failed: $($ex.Message)"
        $tagged = if ($ex.Data.Contains('sequence_category')) { [string]$ex.Data['sequence_category'] } else { $null }
        if ($tagged -eq 'target_error' -or $tagged -eq 'tool_error') { $category = $tagged }
        else {
            try { $category = if ([ElwindUI.Win32Driver]::IsWindow($Hwnd)) { 'tool_error' } else { 'target_error' } }
            catch { $category = 'tool_error'; $message = "$message (HWND re-check failed: $($_.Exception.Message))" }
        }
    }
    if ($null -eq $state) {
        $result = @{
            success = $false; category = $category; error = $message; failure_stage = 'initialization'
            failed_step_index = $null; failed_step_op = $null
            hwnd = [int64]$Hwnd; output_dir = $OutDir; steps = @(); files = @()
        }
        return (Complete-SequenceResult -Result $result -OutDir $OutDir)
    }
    return (Invoke-SequenceGuarded -Steps $Steps -OutDir $OutDir -Hwnd ([int64]$Hwnd) -StepRunner $StepRunner -State $state)
}

# The production step runner. Failures are raised as categorized exceptions.
$SequenceStepRunner = {
    param($s, $rec, $frames, $State)
    $AE = [System.Windows.Automation.AutomationElement]
    $root = $State.root; $hwnd = $State.hwnd
    switch ($s.op) {
        'locate-button' {
            $cond = [System.Windows.Automation.AndCondition]::new(
                [System.Windows.Automation.PropertyCondition]::new($AE::ControlTypeProperty, [System.Windows.Automation.ControlType]::Button),
                [System.Windows.Automation.PropertyCondition]::new($AE::NameProperty, [string]$s.name))
            $b = Get-SequenceBounds ($root.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $cond))
            if ($null -eq $b) { throw (New-SequenceFailure 'target_error' "button not found: $($s.name)") }
            # Image confirmation: the UIA rect, mapped into a fresh capture, must show a button border
            # along its top edge and dark label pixels inside.
            $wr = Get-SequenceWindowRect $hwnd
            $bmp = New-SequenceCapture $wr
            try {
                $ix = $b.x - $wr.Left; $iy = $b.y - $wr.Top
                $edge = 0; for ($x = $ix + 4; $x -lt $ix + $b.width - 4; $x++) { $p = $bmp.GetPixel($x, $iy); if ((($p.R + $p.G + $p.B) / 3) -lt 245) { $edge++ } }
                $dark = 0; for ($y = $iy + 4; $y -lt $iy + $b.height - 4; $y++) { for ($x = $ix + 4; $x -lt $ix + $b.width - 4; $x++) { $p = $bmp.GetPixel($x, $y); if ((($p.R + $p.G + $p.B) / 3) -lt 110) { $dark++ } } }
            }
            finally { $bmp.Dispose() }
            $rec.bounds = $b; $rec.top_edge_px = $edge; $rec.label_dark_px = $dark
            if ($edge -lt [int]($b.width * 0.5) -or $dark -lt 30) { throw (New-SequenceFailure 'target_error' "image check did not confirm button '$($s.name)' at its UIA rect") }
            $State.points[[string]$s.as] = @{ x = [int]($b.x + $b.width / 2); y = [int]($b.y + $b.height / 2) }
            $rec.as = $s.as; $rec.point = $State.points[[string]$s.as]
        }
        'locate-id' {
            $b = Get-SequenceBounds ($root.FindFirst([System.Windows.Automation.TreeScope]::Descendants, [System.Windows.Automation.PropertyCondition]::new($AE::AutomationIdProperty, [string]$s.id)))
            if ($null -eq $b) { throw (New-SequenceFailure 'target_error' "element not found: $($s.id)") }
            $State.points[[string]$s.as] = @{ x = [int]($b.x + $b.width / 2); y = [int]($b.y + $b.height / 2) }
            $rec.as = $s.as; $rec.bounds = $b; $rec.point = $State.points[[string]$s.as]
        }
        'cache' {
            foreach ($id in @($s.ids)) {
                $State.cache[[string]$id] = $root.FindFirst([System.Windows.Automation.TreeScope]::Descendants, [System.Windows.Automation.PropertyCondition]::new($AE::AutomationIdProperty, [string]$id))
            }
            $rec.ids = @($s.ids); $rec.found = @(@($s.ids) | Where-Object { $null -ne $State.cache[[string]$_] })
        }
        'foreground' {
            [void][ElwindUI.Win32Driver]::SetForegroundWindow($hwnd)
            Start-Sleep -Milliseconds 200
            $rec.foreground = ([int64][ElwindUI.Win32Driver]::GetForegroundWindow() -eq [int64]$hwnd)
            if (-not $rec.foreground) { throw (New-SequenceFailure 'environment_blocker' 'foreground_not_target: the target window could not be made foreground; real input would go elsewhere') }
        }
        'click' {
            if ([int64][ElwindUI.Win32Driver]::GetForegroundWindow() -ne [int64]$hwnd) { throw (New-SequenceFailure 'environment_blocker' 'foreground_not_target at click time') }
            if ($s.at) {
                if (-not $State.points.ContainsKey([string]$s.at)) { throw (New-SequenceFailure 'usage_error' "click.at refers to an unknown point: $($s.at)") }
                $pt = $State.points[[string]$s.at]
            }
            else { $pt = @{ x = [int]$s.x; y = [int]$s.y } }
            [ElwindUI.SequenceInput]::LeftClick($pt.x, $pt.y)
            $rec.point = $pt; $rec.label = $s.label
        }
        'sleep' { Start-Sleep -Milliseconds ([int]$s.ms); $rec.ms = [int]$s.ms }
        'capture' {
            $wr = Get-SequenceWindowRect $hwnd
            $frames.Add(@{ name = [string]$s.name; bmp = (New-SequenceCapture $wr) })
            $rec.name = [string]$s.name; $rec.window = [ordered]@{ left = $wr.Left; top = $wr.Top; right = $wr.Right; bottom = $wr.Bottom }
        }
        'read' {
            $vals = [ordered]@{}
            foreach ($id in @($s.ids)) { $vals[[string]$id] = Get-SequenceBounds $State.cache[[string]$id] }
            $rec.name = [string]$s.name; $rec.values = $vals
        }
    }
}

# Shared argument and step validation. Returns the parsed steps; emits usage_error otherwise.
function Read-SequenceSteps {
    $stepsPath = Require-Arg 'steps'
    if (-not (Test-Path -LiteralPath $stepsPath)) { Emit-UsageError "--steps file not found: $stepsPath" }
    try { $steps = @(Get-Content -Raw -LiteralPath $stepsPath | ConvertFrom-Json -ErrorAction Stop) }
    catch { Emit-UsageError "--steps is not valid JSON: $($_.Exception.Message)" }
    if ($steps.Count -lt 1 -or $steps.Count -gt 200) { Emit-UsageError '--steps must contain 1..200 steps' }
    $validOps = @('locate-button', 'locate-id', 'cache', 'foreground', 'click', 'sleep', 'capture', 'read')
    foreach ($s in $steps) {
        if ($validOps -notcontains $s.op) { Emit-UsageError "unknown step op: $($s.op)" }
        if ($s.op -eq 'sleep' -and (-not ($s.ms -is [long] -or $s.ms -is [int]) -or $s.ms -lt 0 -or $s.ms -gt 60000)) { Emit-UsageError 'sleep.ms must be an integer in 0..60000' }
    }
    if ((@($steps | Where-Object { $_.op -eq 'capture' })).Count -gt 50) { Emit-UsageError 'at most 50 capture steps' }
    $nameError = Test-SequenceCaptureNames -Steps $steps
    if ($nameError) { Emit-UsageError $nameError }
    return , $steps
}

function Cmd-CaptureSequence {
    # Order: all preflight -> HWND/desktop -> new output dir -> guarded run -> one stdout JSON.
    if (-not (Get-Arg 'hwnd')) { Emit-UsageError 'missing required argument --hwnd' }
    $steps = Read-SequenceSteps
    $outDir = Require-Arg 'output-dir'
    if (Test-Path -LiteralPath $outDir) { Emit-UsageError "--output-dir already exists (evidence is never overwritten): $outDir" }

    $hwnd = ConvertTo-Hwnd (Get-Arg 'hwnd')
    if (-not [ElwindUI.Win32Driver]::IsWindow($hwnd)) {
        Emit-Result @{ success = $false; category = 'target_error'; error = "no window for hwnd $([int64]$hwnd)" }
    }
    if (-not (Test-InteractiveInputDesktop)) {
        Emit-Result @{ success = $false; category = 'environment_blocker'; error = 'no_interactive_desktop: the input desktop is not available (session locked or secure desktop)' }
    }
    try { Initialize-SequenceInterop }
    catch { Emit-Result @{ success = $false; category = 'tool_error'; error = "capture-sequence interop unavailable: $($_.Exception.Message)" } }
    try { New-Item -ItemType Directory -Path $outDir -ErrorAction Stop | Out-Null }
    catch { Emit-Result @{ success = $false; category = 'tool_error'; error = "cannot create --output-dir: $($_.Exception.Message)" } }

    $resolver = { param([IntPtr]$h) [System.Windows.Automation.AutomationElement]::FromHandle($h) }
    $result = Invoke-SequenceWithRoot -Steps $steps -OutDir $outDir -Hwnd $hwnd -RootResolver $resolver -StepRunner $SequenceStepRunner
    Emit-Result $result
}

# Contract probe (ELWINDUI_DRIVER_CONTRACT_PROBE=sequence-fault): runs the real Invoke-SequenceGuarded,
# Save-SequencePngNew, and New-SequenceCapture with an in-memory step runner, so failure, cleanup, and
# CreateNew behavior are checked without a GUI. `--fault` selects the scenario; `--output-dir` must be
# new. Collisions are created as real files in that directory before the run.
function Invoke-SequenceFaultProbe {
    $fault = Require-Arg 'fault'
    $outDir = Require-Arg 'output-dir'
    if (Test-Path -LiteralPath $outDir) { Emit-UsageError "--output-dir already exists: $outDir" }
    Add-Type -AssemblyName System.Drawing.Common
    New-Item -ItemType Directory -Path $outDir | Out-Null
    $tracked = [System.Collections.Generic.List[object]]::new()
    $executed = [System.Collections.Generic.List[string]]::new()
    $rect = [pscustomobject]@{ Left = 0; Top = 0; Right = 4; Bottom = 4 }
    $runner = {
        param($s, $rec, $frames, $State)
        $State.executed.Add("$($s.op):$($s.name)")
        switch ($s.op) {
            'capture' {
                $copy = if ($State.fault -eq 'capture-exception' -and $s.name -eq 'b') { { param($g) throw 'injected CopyFromScreen failure' } } else { { param($g) $g.Clear([System.Drawing.Color]::White) } }
                $frames.Add(@{ name = [string]$s.name; bmp = (New-SequenceCapture -Rect $State.rect -Copy $copy -Track $State.tracked) })
                $rec.name = [string]$s.name
            }
            'click' { $rec.label = 'probe click (not performed)' }
            default { }
        }
    }
    $steps = @(
        [pscustomobject]@{ op = 'capture'; name = 'a' },
        [pscustomobject]@{ op = 'capture'; name = 'b' },
        [pscustomobject]@{ op = 'click'; name = 'after-b' },
        [pscustomobject]@{ op = 'capture'; name = 'c' }
    )
    $preHashes = @{}
    switch ($fault) {
        'capture-exception' { }
        'png-collision' {
            Set-Content -LiteralPath (Join-Path $outDir 'b.png') -Value 'pre-existing evidence' -NoNewline
            $preHashes['b.png'] = (Get-FileHash -LiteralPath (Join-Path $outDir 'b.png') -Algorithm SHA256).Hash
        }
        'result-collision' {
            Set-Content -LiteralPath (Join-Path $outDir 'sequence-result.json') -Value 'pre-existing result' -NoNewline
            $preHashes['sequence-result.json'] = (Get-FileHash -LiteralPath (Join-Path $outDir 'sequence-result.json') -Algorithm SHA256).Hash
        }
        default { Emit-UsageError "unknown --fault: $fault" }
    }
    $probeState = @{ fault = $fault; tracked = $tracked; executed = $executed; rect = $rect }
    $result = Invoke-SequenceGuarded -Steps $steps -OutDir $outDir -Hwnd 0 -StepRunner $runner -State $probeState
    $disposed = @()
    foreach ($o in $tracked) {
        $isDisposed = $false
        # Property getters keep working after Dispose on this runtime; native calls do not.
        try { if ($o -is [System.Drawing.Bitmap]) { [void]$o.GetPixel(0, 0) } else { $o.Clear([System.Drawing.Color]::White) } } catch { $isDisposed = $true }
        $disposed += $isDisposed
    }
    $postHashes = @{}
    foreach ($k in $preHashes.Keys) { $postHashes[$k] = (Get-FileHash -LiteralPath (Join-Path $outDir $k) -Algorithm SHA256).Hash }
    Emit-Result @{
        success = $true
        run = $result
        executed = @($executed)
        tracked_count = $tracked.Count
        all_tracked_disposed = (@($disposed | Where-Object { -not $_ }).Count -eq 0)
        pre_hashes = $preHashes
        post_hashes = $postHashes
        files_on_disk = @(Get-ChildItem -LiteralPath $outDir -File | ForEach-Object { $_.Name } | Sort-Object)
    }
}

# Contract probe (ELWINDUI_DRIVER_CONTRACT_PROBE=sequence-init-fault): drives the real
# Invoke-SequenceWithRoot / Complete-SequenceResult / Invoke-SequenceGuarded with an injected root
# resolver and a recording step runner (its click performs no input). `--fault`: `throw` (categorized
# tool_error), `null`, `race` (plain exception with an invalid HWND), `alive` (plain exception with a
# live top-level window, when one exists), `valid` (fake root, safe steps), `throw-collision` (`throw`
# plus a pre-existing sequence-result.json). Emits the production-shaped result plus `probe_*` fields.
function Invoke-SequenceInitFaultProbe {
    $fault = Require-Arg 'fault'
    $outDir = Require-Arg 'output-dir'
    if (Test-Path -LiteralPath $outDir) { Emit-UsageError "--output-dir already exists (evidence is never overwritten): $outDir" }
    $hwnd = [IntPtr]1
    switch ($fault) {
        'throw' { $resolver = { param($h) throw (New-SequenceFailure 'tool_error' 'injected UIA root failure') } }
        'throw-collision' { $resolver = { param($h) throw (New-SequenceFailure 'tool_error' 'injected UIA root failure') } }
        'null' { $resolver = { param($h) $null } }
        'race' { $resolver = { param($h) throw [System.InvalidOperationException]::new('injected element-not-available') } }
        'alive' {
            $live = [IntPtr]::Zero
            foreach ($pr in (Get-Process -ErrorAction SilentlyContinue | Where-Object { $_.MainWindowHandle -ne [IntPtr]::Zero })) { $live = $pr.MainWindowHandle; break }
            if ($live -eq [IntPtr]::Zero) { Emit-Result @{ success = $true; probe_skipped = 'no live top-level window on this host' } }
            $hwnd = $live
            $resolver = { param($h) throw [System.InvalidOperationException]::new('injected UIA failure with a live window') }
        }
        'valid' { $resolver = { param($h) [pscustomobject]@{ fake_root = $true } } }
        default { Emit-UsageError "unknown --fault: $fault" }
    }
    New-Item -ItemType Directory -Path $outDir | Out-Null
    $preHash = $null
    if ($fault -eq 'throw-collision') {
        [System.IO.File]::WriteAllBytes((Join-Path $outDir 'sequence-result.json'), [byte[]](83, 69, 78, 84))
        $preHash = (Get-FileHash -LiteralPath (Join-Path $outDir 'sequence-result.json') -Algorithm SHA256).Hash
    }
    $script:SequenceProbeExecuted = [System.Collections.Generic.List[string]]::new()
    $runner = {
        param($s, $rec, $frames, $State)
        $script:SequenceProbeExecuted.Add([string]$s.op)
        if ($s.op -eq 'read') { $rec.name = [string]$s.name; $rec.values = [ordered]@{} }
        if ($s.op -eq 'sleep') { Start-Sleep -Milliseconds ([int]$s.ms); $rec.ms = [int]$s.ms }
        if ($s.op -eq 'click') { $rec.label = 'probe recorder (no input)' }
    }
    $steps = @(
        [pscustomobject]@{ op = 'sleep'; ms = 1 },
        [pscustomobject]@{ op = 'read'; name = 'r1'; ids = @() },
        [pscustomobject]@{ op = 'click'; x = 0; y = 0 }
    )
    $result = Invoke-SequenceWithRoot -Steps $steps -OutDir $outDir -Hwnd $hwnd -RootResolver $resolver -StepRunner $runner
    $result['probe_executed'] = @($script:SequenceProbeExecuted)
    if ($null -ne $preHash) {
        $result['probe_pre_hash'] = $preHash
        $result['probe_post_hash'] = (Get-FileHash -LiteralPath (Join-Path $outDir 'sequence-result.json') -Algorithm SHA256).Hash
    }
    Emit-Result $result
}

# Preflight-only probe (ELWINDUI_DRIVER_CONTRACT_PROBE=sequence-names): reports the shared
# Test-SequenceCaptureNames verdict for a --steps file without touching windows or the file system.
function Invoke-SequenceNamesProbe {
    $steps = @(Get-Content -Raw -LiteralPath (Require-Arg 'steps') | ConvertFrom-Json)
    $err = Test-SequenceCaptureNames -Steps $steps
    Emit-Result @{ success = $true; name_error = $err }
}

# ---------------------------------------------------------------------------
# Dispatch
# ---------------------------------------------------------------------------

if ($env:ELWINDUI_DRIVER_CONTRACT_PROBE) {
    Cmd-ContractProbe
}

switch ($Command) {
    'doctor' { Cmd-Doctor }
    'launch' { Cmd-Launch }
    'list-windows' { Cmd-ListWindows }
    'focus-window' { Cmd-FocusWindow }
    'inspect' { Cmd-Inspect }
    'search' { Cmd-Search }
    'invoke' { Cmd-Invoke }
    'get-value' { Cmd-GetValue }
    'set-value' { Cmd-SetValue }
    'get-property' { Cmd-GetProperty }
    'set-focus' { Cmd-SetFocus }
    'hover' { Cmd-Hover }
    'wait-for' { Cmd-WaitFor }
    'capture-window' { Cmd-CaptureWindow }
    'point-click' { Cmd-PointClick }
    'drag' { Cmd-Drag }
    'touch-cancel' { Cmd-TouchCancel }
    'send-keys' { Cmd-SendKeys }
    'move-window' { Cmd-MoveWindow }
    'resize-window' { Cmd-ResizeWindow }
    'terminate' { Cmd-Terminate }
    'capture-sequence' { Cmd-CaptureSequence }
    default { Emit-UsageError "unknown command: $Command" }
}
