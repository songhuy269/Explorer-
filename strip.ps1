param([string] $Exe, [string] $Name)
$ErrorActionPreference = 'Continue'
"=================== $Name"
Add-Type -AssemblyName System.Drawing
if (-not ('T' -as [type])) { Add-Type -ReferencedAssemblies System.Drawing @'
using System; using System.Collections.Generic; using System.Drawing; using System.Runtime.InteropServices; using System.Text;
public static class T {
  [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
  [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
  [DllImport("user32.dll")] static extern void mouse_event(uint f, int x, int y, uint d, UIntPtr e);
  [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
  [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
  [DllImport("user32.dll")] public static extern bool IsIconic(IntPtr h);
  [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
  [DllImport("user32.dll")] public static extern bool MoveWindow(IntPtr h, int x, int y, int w, int t, bool r);
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr FindWindow(string c, string t);
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetClassName(IntPtr h, StringBuilder s, int n);
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetWindowText(IntPtr h, StringBuilder s, int n);
  [DllImport("ntdll.dll")] public static extern int NtSuspendProcess(IntPtr p);
  [DllImport("ntdll.dll")] public static extern int NtResumeProcess(IntPtr p);
  delegate bool Each(IntPtr h, IntPtr l);
  [DllImport("user32.dll")] static extern bool EnumWindows(Each f, IntPtr l);
  public static string Name(IntPtr h) { var a = new StringBuilder(128); GetClassName(h, a, 128); var b = new StringBuilder(128); GetWindowText(h, b, 128); return a + " '" + b + "'"; }
  public static List<string> Visible() { var l = new List<string>(); EnumWindows((h, p) => { if (IsWindowVisible(h)) l.Add(Name(h)); return true; }, IntPtr.Zero); return l; }
  public static void Go(int x, int y) { for (int i = 6; i >= 0; i--) { SetCursorPos(x - i, y); System.Threading.Thread.Sleep(25); } }
  public static void Press(bool right, bool down) { mouse_event(right ? (down ? 8u : 16u) : (down ? 2u : 4u), 0, 0, 0, UIntPtr.Zero); }
  public static void Click(bool right) { Press(right, true); System.Threading.Thread.Sleep(60); Press(right, false); System.Threading.Thread.Sleep(60); }
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern IntPtr FindWindowEx(IntPtr p, IntPtr a, string c, string t);
  [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr h, int c);
  [DllImport("user32.dll")] static extern bool PostMessage(IntPtr h, uint m, IntPtr w, IntPtr l);
  [DllImport("user32.dll")] static extern void keybd_event(byte k, byte s, uint f, UIntPtr e);
  [DllImport("dwmapi.dll")] static extern int DwmGetWindowAttribute(IntPtr h, int a, out int v, int n);
  [StructLayout(LayoutKind.Sequential)] public struct Abd { public int cb; public IntPtr h; public uint m, e; public int l, t, r, b; public IntPtr p; }
  [DllImport("shell32.dll")] static extern IntPtr SHAppBarMessage(uint m, ref Abd d);
  [DllImport("user32.dll")] static extern bool GetWindowRect(IntPtr h, out RECT r);
  [StructLayout(LayoutKind.Sequential)] public struct RECT { public int l, t, r, b; }
  public static string Rect(IntPtr h) { RECT r; GetWindowRect(h, out r); return r.l + "," + r.t + "-" + r.r + "," + r.b; }
  public static IntPtr Bar { get { return FindWindow("Shell_TrayWnd", null); } }
  public static void AutoHide(bool on) { var d = new Abd(); d.cb = Marshal.SizeOf(d); d.h = Bar; d.p = (IntPtr)(on ? 1 : 2); SHAppBarMessage(10, ref d); }
  public static string Core() { var l = new List<string>(); var h = IntPtr.Zero; while ((h = FindWindowEx(IntPtr.Zero, h, "Windows.UI.Core.CoreWindow", null)) != IntPtr.Zero) { int c = 0; DwmGetWindowAttribute(h, 14, out c, 4); if (IsWindowVisible(h) && c == 0) l.Add(Name(h)); } return string.Join(" | ", l); }
  public static void Clock() { var c = FindWindowEx(FindWindowEx(Bar, IntPtr.Zero, "TrayNotifyWnd", null), IntPtr.Zero, "TrayClockWClass", null); PostMessage(c, 0x201, (IntPtr)1, (IntPtr)((8 << 16) | 8)); PostMessage(c, 0x202, IntPtr.Zero, (IntPtr)((8 << 16) | 8)); }
  public static void Keys(params byte[] k) { foreach (var x in k) keybd_event(x, 0, 0, UIntPtr.Zero); System.Threading.Thread.Sleep(50); for (int i = k.Length - 1; i >= 0; i--) keybd_event(k[i], 0, 2, UIntPtr.Zero); }
  public static Bitmap Shot() { var b = new Bitmap(1024, 768); using (var g = Graphics.FromImage(b)) g.CopyFromScreen(0, 0, 0, 0, b.Size); return b; }
  static int D(Color a, Color b) { return Math.Abs(a.R - b.R) + Math.Abs(a.G - b.G) + Math.Abs(a.B - b.B); }
  // The strip's separator: a one pixel wide line, 16 high, nothing beside it.
  public static int Separator(int y, int from, int to) {
    using (var b = Shot()) for (int x = from; x < to; x++) {
      var c = b.GetPixel(x, y); bool ok = D(c, b.GetPixel(x - 1, y)) > 20;
      for (int d = -6; ok && d <= 6; d++) ok = D(b.GetPixel(x, y + d), c) < 12;
      for (int s = 1; ok && s <= 5; s++) for (int d = -6; ok && d <= 6; d += 3) ok = D(b.GetPixel(x - s, y + d), b.GetPixel(x + s, y + d)) < 12 && D(b.GetPixel(x - s, y + d), c) > 20;
      if (ok) return x;
    }
    return -1;
  }
  public static Point Magenta(int y0, int y1) {
    using (var b = Shot()) for (int y = y0; y < y1; y++) for (int x = 0; x < 1024; x++) { var c = b.GetPixel(x, y); if (c.R > 240 && c.G < 20 && c.B > 240) return new Point(x + 7, y + 7); }
    return new Point(-1, -1);
  }
}
'@ }
[T]::SetProcessDPIAware() | Out-Null
$script:bad = 0
function Check($ok, $what) { if ($ok) { "ok    $what" } else { "FAIL  $what"; $script:bad++ } }
$jpeg = [Drawing.Imaging.ImageCodecInfo]::GetImageEncoders() | Where-Object MimeType -eq 'image/jpeg'
function Shot($name, $x, $y, $w, $h, $q = 70) {
  $b = [T]::Shot(); $c = $b.Clone((New-Object Drawing.Rectangle $x, $y, $w, $h), $b.PixelFormat); $b.Dispose()
  $p = New-Object Drawing.Imaging.EncoderParameters 1; $p.Param[0] = New-Object Drawing.Imaging.EncoderParameter ([Drawing.Imaging.Encoder]::Quality), ([long]$q)
  $m = New-Object IO.MemoryStream; $c.Save($m, $jpeg, $p); $t = [Convert]::ToBase64String($m.ToArray())
  for ($i = 0; $i -lt $t.Length; $i += 4000) { "shot:$Name-${name}:$($t.Substring($i, [Math]::Min(4000, $t.Length - $i)))" }
}

$h = "$env:LOCALAPPDATA\Programs\SH\SH.exe"
Get-Process SH*, mspaint, SystemSettings -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue; Start-Sleep 2
Remove-Item $h -Force -ErrorAction SilentlyContinue
$dir = "$env:APPDATA\Arke"; New-Item -ItemType Directory -Force $dir | Out-Null
$settings = @{ start_location = 'last_session'; onboarding_done = $true; onboarding_offered = $true; whats_new_auto = $false; update_auto = $false; open_folders_in_arke = $false; welcome_seen = $true; confirm_close_tabs = $false }
$session = @{ session_windows = @(@{ active = 0; place = @{ x = 40; y = 30; width = 940; height = 340; maximized = $false }; tabs = @(@{ panes = @('C:\Windows'); active_pane = 0; ratio = 0.5 }) }) }
[IO.File]::WriteAllText("$dir\settings.json", ($settings | ConvertTo-Json -Depth 8)); [IO.File]::WriteAllText("$dir\session.json", ($session | ConvertTo-Json -Depth 8))
$np = Start-Process powershell -ArgumentList '-NoProfile', '-WindowStyle', 'Hidden', '-File', "$PSScriptRoot\notify.ps1" -PassThru; Start-Sleep 5
Start-Process $Exe; Start-Sleep 12
Start-Process mspaint; Start-Sleep 5
$paint = (Get-Process mspaint).MainWindowHandle; [T]::MoveWindow($paint, 60, 420, 600, 290, $true) | Out-Null
[T]::SetForegroundWindow($paint) | Out-Null; Start-Sleep 4
Shot 'start' 0 0 1024 768 45
$y = 50; $sep = [T]::Separator($y, 420, 960); "separator at $sep"
$bx = $sep - 22
# A program's button: in front, a click minimizes; another brings it back.
[T]::SetForegroundWindow($paint) | Out-Null; Start-Sleep 1
"front before: $([T]::Name([T]::GetForegroundWindow()))"
[T]::Go($bx, $y); [T]::Click($false); Start-Sleep 2
Check ([T]::IsIconic($paint)) "a click on the program in front minimizes it"
[T]::Click($false); Start-Sleep 2
Check (-not [T]::IsIconic($paint) -and [T]::GetForegroundWindow() -eq $paint) "another click, pointer not moved, brings it back to the front ($([T]::Name([T]::GetForegroundWindow())))"
[T]::Click($false); Start-Sleep 2
Check ([T]::IsIconic($paint)) "and a third minimizes it again"
[T]::Go($bx, $y); [T]::Click($false); Start-Sleep 2
$sh = (Get-Process SH | Where-Object MainWindowHandle -ne 0 | Select-Object -First 1).MainWindowHandle
[T]::Go(500, 300); [T]::Click($false); Start-Sleep 1
"front before: $([T]::Name([T]::GetForegroundWindow()))"
[T]::Go($bx, $y); [T]::Click($false); Start-Sleep 2
Check ([T]::GetForegroundWindow() -eq $paint -and -not [T]::IsIconic($paint)) "a click while SH is in front brings the program forward"
# The notification icon.
$at = [T]::Magenta(30, 72); "magenta icon at $($at.X),$($at.Y)"
$log = "$PSScriptRoot\notify.log"
function Heard($do) { Set-Content $log '-'; & $do; Start-Sleep 2; (Get-Content $log | Select-Object -Skip 1) -join ', ' }
if ($at.X -gt 0) {
  [T]::Go($at.X, $at.Y)
  $one = Heard { [T]::Click($false) }; "one click: $one"
  Check ($one -eq 'down Left, up Left') 'one click is one click'
  $two = Heard { [T]::Click($false); [T]::Click($false) }; "double click: $two"
  Check (([regex]::Matches($two, 'down Left')).Count -le 2 -and ([regex]::Matches($two, 'double Left')).Count -eq 1 -and ([regex]::Matches($two, 'up Left')).Count -eq 2) 'a double click is two presses, no more'
  $held = Heard { [T]::Press($true, $true); Start-Sleep 1 }; "right button held: $held"
  Check (-not $held) 'nothing while the right button is held'
  $let = Heard { [T]::Press($true, $false) }; "and let go: $let"
  Check ($let -match 'up Right') 'its menu when it is let go'
} else { Check $false 'the notification icon shows' }
# A Store app: its own icon.
Start-Process ms-settings:; Start-Sleep 8
Get-Process ApplicationFrameHost -ErrorAction SilentlyContinue | ForEach-Object { "store window: $($_.MainWindowTitle)" }
[T]::SetForegroundWindow($sh) | Out-Null; Start-Sleep 3
Shot 'store' 460 26 540 50 90
Get-Process SystemSettings -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue
# A narrow window.
[T]::MoveWindow($sh, 40, 30, 560, 340, $true) | Out-Null; Start-Sleep 3
Shot 'narrow' 0 0 1024 120 85; "narrow: $([T]::Rect($sh))"
[T]::MoveWindow($sh, 40, 30, 940, 340, $true) | Out-Null; Start-Sleep 3
# The calendar, with the taskbar showing and hidden.
$R = 988
[T]::Go($R - 152, $y); [T]::Click($false); Start-Sleep 3; Check ([T]::Core() -match 'Date and Time') "the clock opens the calendar ($([T]::Core()))"
[T]::Go(500, 300); [T]::Click($false); Start-Sleep 2
[T]::Go($R - 217, $y); [T]::Click($false); Start-Sleep 4
$bar = [T]::FindWindow('Shell_TrayWnd', $null); Check (-not [T]::IsWindowVisible($bar)) 'the taskbar button hides the taskbar'
[T]::Go($R - 152, $y); [T]::Click($false); Start-Sleep 3; Check ([T]::Core() -match 'Date and Time') "and with the taskbar hidden ($([T]::Core()))"; Shot 'cal2' 0 0 1024 768 40
[T]::Go(500, 300); [T]::Click($false); Start-Sleep 2
[T]::Go($R - 152, $y); [T]::Click($true); Start-Sleep 3; Check ([T]::Core() -match 'Action center') "a right click opens the notifications ($([T]::Core()))"
[T]::Go(500, 300); [T]::Click($false); Start-Sleep 2
$at = [T]::Magenta(30, 72); [T]::Go($at.X, $at.Y); $one = Heard { [T]::Click($false) }; Check ($one -eq 'down Left, up Left') "taskbar hidden, a notification icon hears its click ($one)"
[T]::Go($at.X + 27, $y); [T]::Click($false); Start-Sleep 3; Check ([T]::Core() -match 'Network') "taskbar hidden, the network icon opens its panel ($([T]::Core()))"; Shot 'net' 0 0 1024 768 40
[T]::Go(500, 300); [T]::Click($false); Start-Sleep 2
[T]::Go($R - 217, $y); [T]::Click($false); Start-Sleep 4
Check ([T]::IsWindowVisible($bar)) 'and shows it again'
# Explorer hangs: the clock goes on.
$ex = Get-Process explorer | Sort-Object WorkingSet64 -Descending | Select-Object -First 1
while ((Get-Date).Second -lt 20 -or (Get-Date).Second -gt 40) { Start-Sleep 1 }
[T]::NtSuspendProcess($ex.Handle) | Out-Null; "explorer held at $(Get-Date -Format HH:mm:ss)"; Start-Sleep 60
"now $(Get-Date -Format HH:mm:ss)"; Shot 'hung' 460 26 540 50 90
[T]::NtResumeProcess($ex.Handle) | Out-Null; Start-Sleep 5
Shot 'resumed' 460 26 540 50 90
Start-Process $h -ArgumentList '--quit' -Wait; Start-Sleep 2
Stop-Process -Id $np.Id -Force -ErrorAction SilentlyContinue
Get-Process mspaint -ErrorAction SilentlyContinue | Stop-Process -Force
"failed: $script:bad"
