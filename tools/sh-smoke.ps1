# SH: runs a built SH.exe on a real Windows desktop with programs docked in its tabs (Notepad++,
# Brave, PowerShell in a split tab), as a restored session opens them, and checks what the type
# checker can't: that each program's window is taken in, shown in its place with its tab, out of
# sight without it, that it stays SH's through switching tabs and minimizing, and that quitting SH
# closes them and leaves the taskbar. Takes screenshots, and measures what SH costs while idle.
# Used by the `smoke` job of build-exe.yml. `-Baseline`: only measure (an older build to compare).
param(
  [Parameter(Mandatory)] [string] $Exe,
  [string] $Out = 'smoke',
  [switch] $Baseline
)
$ErrorActionPreference = 'Stop'
New-Item -ItemType Directory -Force $Out | Out-Null
$Out = (Resolve-Path $Out).Path
$script:failed = 0
function Log($m) { Write-Host $m; Add-Content "$Out\log.txt" $m }
function Check($ok, $what) {
  if ($ok) { Log "ok    $what" }
  elseif ($Baseline) { Log "(old) $what" }
  else { Log "FAIL  $what"; $script:failed++ }
}
Log "OS build $((Get-ItemProperty 'HKLM:\SOFTWARE\Microsoft\Windows NT\CurrentVersion').CurrentBuild)"

Add-Type -AssemblyName System.Drawing
Add-Type @'
using System; using System.Collections.Generic; using System.Runtime.InteropServices; using System.Text;
public class Win { public IntPtr H; public uint Pid; public IntPtr Owner; public bool Visible; public bool Iconic; public string Class; public string Title; public int L, T, R, B; }
public static class W {
  [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
  [StructLayout(LayoutKind.Sequential)] public struct Rc { public int l, t, r, b; }
  [DllImport("user32.dll")] static extern bool GetWindowRect(IntPtr h, out Rc r);
  [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
  [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr h, int c);
  [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
  [DllImport("user32.dll")] public static extern bool IsIconic(IntPtr h);
  [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
  [DllImport("user32.dll")] public static extern int GetSystemMetrics(int i);
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr FindWindow(string c, string t);
  [DllImport("user32.dll")] static extern IntPtr GetWindow(IntPtr h, uint c);
  [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetClassName(IntPtr h, StringBuilder s, int n);
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetWindowText(IntPtr h, StringBuilder s, int n);
  delegate bool Each(IntPtr h, IntPtr l);
  [DllImport("user32.dll")] static extern bool EnumWindows(Each f, IntPtr l);
  public static Win Of(IntPtr h) {
    var w = new Win { H = h, Owner = GetWindow(h, 4), Visible = IsWindowVisible(h), Iconic = IsIconic(h) };
    GetWindowThreadProcessId(h, out w.Pid);
    var s = new StringBuilder(256); GetClassName(h, s, 256); w.Class = s.ToString();
    s = new StringBuilder(256); GetWindowText(h, s, 256); w.Title = s.ToString();
    Rc r; GetWindowRect(h, out r); w.L = r.l; w.T = r.t; w.R = r.r; w.B = r.b;
    return w;
  }
  public static List<Win> All() { var all = new List<Win>(); EnumWindows((h, l) => { all.Add(Of(h)); return true; }, IntPtr.Zero); return all; }
  // Moves the pointer in circles for `ms`, as a hand would.
  public static void Circle(int ms) {
    var t = System.Diagnostics.Stopwatch.StartNew(); double a = 0;
    while (t.ElapsedMilliseconds < ms) { a += 0.05; SetCursorPos(500 + (int)(200 * Math.Cos(a)), 400 + (int)(150 * Math.Sin(a))); System.Threading.Thread.Sleep(2); }
  }
}
'@
[W]::SetProcessDPIAware() | Out-Null

function Shot($name) {
  $w = [W]::GetSystemMetrics(0); $h = [W]::GetSystemMetrics(1)
  $bmp = New-Object Drawing.Bitmap $w, $h; $g = [Drawing.Graphics]::FromImage($bmp)
  $g.CopyFromScreen(0, 0, 0, 0, $bmp.Size); $bmp.Save("$Out\$name.png"); $g.Dispose(); $bmp.Dispose()
}
function Api($json) { ($json | & $Exe --api - 2>&1) -join '' }

# The session SH restores: a folder, Notepad++, Brave, and a folder beside PowerShell.
$dir = "$env:APPDATA\Arke"; New-Item -ItemType Directory -Force $dir | Out-Null
$settings = @{ start_location = 'last_session'; onboarding_done = $true; onboarding_offered = $true; whats_new_auto = $false
  update_auto = $false; keep_running = $false; confirm_close_tabs = $false; open_folders_in_arke = $false; welcome_seen = $true }
$tab = { param($panes, $more) @{ panes = $panes; active_pane = 0; ratio = 0.5 } + $more }
$session = @{ session_windows = @(@{ active = 0; place = @{ x = 40; y = 30; width = 940; height = 660; maximized = $false }
    tabs = @((& $tab @('C:\Windows') @{}), (& $tab @('C:\Windows') @{ page = 'notepadpp' }), (& $tab @('C:\Windows') @{ page = 'brave' }),
      (& $tab @('C:\Windows', 'C:\Users') @{ sh_apps = @($null, 'powershell') })) }) }
[IO.File]::WriteAllText("$dir\settings.json", ($settings | ConvertTo-Json -Depth 8))
[IO.File]::WriteAllText("$dir\session.json", ($session | ConvertTo-Json -Depth 8))

Start-Process $Exe
$sh = $null
for ($i = 0; $i -lt 120 -and -not $sh; $i++) {
  Start-Sleep -Milliseconds 500
  $pids = @(Get-Process SH -ErrorAction SilentlyContinue | ForEach-Object Id)
  $sh = [W]::All() | Where-Object { $_.Visible -and $pids -contains [int]$_.Pid -and ($_.R - $_.L) -gt 400 } | Select-Object -First 1
}
if (-not $sh) { Log 'FAIL  no SH window'; Shot 'no-window'; exit 1 }
Log "SH's window: $($sh.Title) $($sh.L),$($sh.T)-$($sh.R),$($sh.B)"
# The console windows of the runner's own programs, out of the way.
[W]::All() | Where-Object { $_.Visible -and $_.Class -eq 'ConsoleWindowClass' } | ForEach-Object { [W]::ShowWindow($_.H, 6) | Out-Null }

# The programs' windows docked now: owned by SH's window, of another process.
function Docked { @([W]::All() | Where-Object { $_.Owner -eq $sh.H -and $_.Pid -ne $sh.Pid -and $_.Class -in 'Notepad++', 'Chrome_WidgetWin_1', 'ConsoleWindowClass' -and $_.Title }) }
$want = if ($Baseline) { 2 } else { 3 }
for ($i = 0; $i -lt 90 -and (Docked).Count -lt $want; $i++) { Start-Sleep 1 }
Start-Sleep 3
$docked = Docked
$docked | ForEach-Object { Log "docked: $($_.Class) '$($_.Title)'" }
Check ($docked.Count -eq $want) "$want programs docked ($($docked.Count))"
Shot 'tab1-folder'

$classes = @{ 1 = 'Notepad++'; 2 = 'Chrome_WidgetWin_1'; 3 = 'ConsoleWindowClass' }
function Placed($ix, $when) {
  $me = [W]::Of($sh.H)
  $seen = @(Docked | Where-Object { $_.Visible -and -not $_.Iconic -and $_.L -lt [W]::GetSystemMetrics(78) + [W]::GetSystemMetrics(76) })
  $wanted = $classes[$ix]
  if (-not $wanted) { Check ($seen.Count -eq 0) "${when}: no program over the folder ($($seen.Class))"; return }
  $one = $seen | Where-Object Class -eq $wanted
  Check ($seen.Count -eq 1 -and $one) "${when}: only $wanted shows ($($seen.Class))"
  if ($one) {
    Check ($one.L -ge $me.L -and $one.T -gt $me.T -and $one.R -le $me.R + 4 -and $one.B -le $me.B + 4) "${when}: inside SH ($($one.L),$($one.T)-$($one.R),$($one.B) in $($me.L),$($me.T)-$($me.R),$($me.B))"
  }
}
function Cost($label, $act) {
  $p = Get-Process -Id $sh.Pid; $cpu = $p.TotalProcessorTime; $t = [Diagnostics.Stopwatch]::StartNew()
  & $act
  $p.Refresh(); $used = ($p.TotalProcessorTime - $cpu).TotalMilliseconds
  Log ('{0}: {1:N2} % of one processor, {2:N0} MB private' -f $label, (100 * $used / $t.ElapsedMilliseconds), ($p.PrivateMemorySize64 / 1MB))
}

[W]::SetForegroundWindow($sh.H) | Out-Null
$next = '{"v":1,"cmd":"run","id":"next_tab"}'
$tabs = if ($Baseline) { 0..2 } else { 0..3 }
foreach ($ix in $tabs) {
  if ($ix) { Api $next | Out-Null; Start-Sleep 3 }
  Placed $ix "tab $($ix + 1)"
  Shot "tab$($ix + 1)"
}
# Back to the first tab, then through all of them quickly, many times.
Api $next | Out-Null
if ($Baseline) { Api $next | Out-Null }
foreach ($n in 1..(8 * 4)) { Api $next | Out-Null }
Start-Sleep 3
Check ((Docked).Count -eq $want) "all still SH's after switching tabs 32 times"
Placed 0 'back on the first tab'
Shot 'first-again'
Cost 'pointer moving over the folder, 15 s' { [W]::Circle(15000) }

# Minimized and restored on a program's tab: the program goes and comes back with SH.
Api $next | Out-Null; Start-Sleep 2
foreach ($n in 1..4) {
  [W]::ShowWindow($sh.H, 6) | Out-Null; Start-Sleep 1
  $left = @(Docked | Where-Object { $_.Visible -and -not $_.Iconic -and $_.L -gt -30000 -and $_.L -lt [W]::GetSystemMetrics(78) })
  Check ($left.Count -eq 0) "minimized ${n}: nothing left on the desktop ($($left.Class))"
  [W]::ShowWindow($sh.H, 9) | Out-Null; Start-Sleep 2
}
Check ((Docked).Count -eq $want) "all still SH's after minimizing"
Placed 1 'restored'
Shot 'restored'

Cost 'idle on a program tab, 30 s' { Start-Sleep 30 }
Cost 'pointer moving over a program, 15 s' { [W]::Circle(15000) }
[W]::ShowWindow($sh.H, 6) | Out-Null; Start-Sleep 2
Cost 'minimized, 30 s' { Start-Sleep 30 }
[W]::ShowWindow($sh.H, 9) | Out-Null; Start-Sleep 2

if (-not $Baseline) {
  # A link handed to SH as the browser goes to the Brave tab.
  $before = @([W]::All() | Where-Object { $_.Visible -and $_.Class -eq 'Chrome_WidgetWin_1' -and $_.Owner -eq [IntPtr]::Zero -and $_.Title -match 'Brave' }).Count
  Start-Process $Exe -ArgumentList '--url', 'https://example.com/'; Start-Sleep 8
  Placed 2 'a link opened'
  $after = @([W]::All() | Where-Object { $_.Visible -and $_.Class -eq 'Chrome_WidgetWin_1' -and $_.Owner -eq [IntPtr]::Zero -and $_.Title -match 'Brave' }).Count
  Check ($after -le $before) "no Brave window outside SH ($after)"
  Shot 'link'
}

# Something SH draws over the program (Ctrl+T's box) has it step aside, and back.
if (-not $Baseline) {
  Api '{"v":1,"cmd":"run","id":"command_palette"}' | Out-Null; Start-Sleep 2
  Placed 0 "SH's own box over the program"
  Shot 'palette'
  [W]::SetForegroundWindow($sh.H) | Out-Null
  (New-Object -ComObject WScript.Shell).SendKeys('{ESC}'); Start-Sleep 2
  Placed 2 'the box closed'
}

# Quit: the programs close with SH, the taskbar shows. Asked of the copy that runs (SH settles in
# one place, and `--quit` is for its own exe).
$home_exe = "$env:LOCALAPPDATA\Programs\SH\SH.exe"
Start-Process $home_exe -ArgumentList '--quit' -Wait
for ($i = 0; $i -lt 20 -and (Get-Process SH -ErrorAction SilentlyContinue); $i++) { Start-Sleep 1 }
Start-Sleep 5
Check (-not (Get-Process SH -ErrorAction SilentlyContinue)) 'SH has quit'
$left = @([W]::All() | Where-Object { $h = $_.H; $docked | Where-Object { $_.H -eq $h } })
# Brave with several tabs asks first ("Close all tabs?"): then it stands on the desktop to answer.
$stuck = @($left | Where-Object { -not ($_.Class -eq 'Chrome_WidgetWin_1' -and $_.Visible -and -not $_.Iconic -and $_.Owner -eq [IntPtr]::Zero) })
Check ($stuck.Count -eq 0) "its programs closed with it, or ask on the desktop ($($left | ForEach-Object { "$($_.Class) visible=$($_.Visible) $($_.L),$($_.T)-$($_.R),$($_.B)" }))"
Check ([W]::IsWindowVisible([W]::FindWindow('Shell_TrayWnd', $null))) 'the taskbar shows'
Shot 'after-quit'
Copy-Item "$env:LOCALAPPDATA\Arke\arke.log" $Out -ErrorAction SilentlyContinue
$problems = @(Select-String -Path "$Out\arke.log" -Pattern 'panic|\[crash\]| ERROR ' -ErrorAction SilentlyContinue)
Check ($problems.Count -eq 0) "no error in SH's log ($($problems | Select-Object -First 5 | ForEach-Object Line))"
# So the next run starts afresh.
Get-Process SH, brave, 'notepad++' -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue
Remove-Item "$env:LOCALAPPDATA\Programs\SH\SH.exe", "$env:LOCALAPPDATA\Arke\arke.log" -Force -ErrorAction SilentlyContinue
# Small copies in the log, for where the files can't be fetched.
if ($env:SH_SMOKE_INLINE) {
  $codec = [Drawing.Imaging.ImageCodecInfo]::GetImageEncoders() | Where-Object MimeType -eq 'image/jpeg'
  $quality = New-Object Drawing.Imaging.EncoderParameters 1
  $quality.Param[0] = New-Object Drawing.Imaging.EncoderParameter ([Drawing.Imaging.Encoder]::Quality), ([long]45)
  foreach ($name in $env:SH_SMOKE_INLINE -split ',') {
    if (-not (Test-Path "$Out\$name.png")) { continue }
    $full = [Drawing.Image]::FromFile("$Out\$name.png")
    $small = New-Object Drawing.Bitmap $full, 900, ([int](900 * $full.Height / $full.Width)); $full.Dispose()
    $mem = New-Object IO.MemoryStream; $small.Save($mem, $codec, $quality)
    $text = [Convert]::ToBase64String($mem.ToArray())
    for ($i = 0; $i -lt $text.Length; $i += 4000) { Write-Host "shot:${name}:$($text.Substring($i, [Math]::Min(4000, $text.Length - $i)))" }
  }
}
Log "failed: $script:failed"
if ($script:failed) { exit 1 }
