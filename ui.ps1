param([string] $Exe, [string] $Old, [string] $Name)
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
  public static IntPtr ShMain() { IntPtr m = IntPtr.Zero; EnumWindows((h, p) => { if (IsWindowVisible(h) && Name(h).StartsWith("SHWindow '") && !Name(h).EndsWith("''")) { m = h; return false; } return true; }, IntPtr.Zero); return m; }
  public static IntPtr Box { get { return FindWindow("SHPhotoBox", null); } }
  public static Point Mid(IntPtr h) { RECT r; GetWindowRect(h, out r); return new Point((r.l + r.r) / 2, (r.t + r.b) / 2); }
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
$dir = "$env:APPDATA\SH"; New-Item -ItemType Directory -Force $dir, C:\pics, C:\viec | Out-Null
$b = New-Object Drawing.Bitmap 400, 300; $g = [Drawing.Graphics]::FromImage($b); $g.Clear([Drawing.Color]::Teal); $g.Dispose(); $b.Save('C:\pics\anh.png'); $b.Dispose()
'xin chao' | Set-Content C:\pics\bao-cao.txt; '<Project><A>1</A></Project>' | Set-Content C:\pics\du-an.csproj; 'dim a' | Set-Content C:\pics\ghi-chu.vbs
$settings = @{ start_location = 'last_session'; onboarding_done = $true; onboarding_offered = $true; whats_new_auto = $false; update_auto = $false; open_folders_in_arke = $false; welcome_seen = $true; confirm_close_tabs = $false; tab_layout = 'horizontal'; language = 'vi'; preview_pane = $true; pinned = @('C:\viec', 'C:\pics') }
$session = @{ session_windows = @(@{ active = 0; place = @{ x = 40; y = 30; width = 940; height = 690; maximized = $false }; tabs = @(@{ panes = @('C:\pics'); active_pane = 0; ratio = 0.5 }) }) }
[IO.File]::WriteAllText("$dir\settings.json", ($settings | ConvertTo-Json -Depth 8)); [IO.File]::WriteAllText("$dir\session.json", ($session | ConvertTo-Json -Depth 8))
function Api($json) { ($json | & $h --api - 2>&1) -join '' }
function Set1 { Get-Content "$dir\settings.json" -Raw | ConvertFrom-Json }
function Build { (Get-Item $h).VersionInfo.FilePrivatePart }

"--- the old build, then the new one over it while it runs"
Start-Process $Old; Start-Sleep 30; "   $(Build)"; $was = Build
Start-Process $Exe; Start-Sleep 40; "   $(Build)"; Check ((Build) -ne $was -and @(Get-Process SH -ErrorAction SilentlyContinue).Count -ge 1) 'the new build took its place and runs'
Check (-not (Test-Path "$env:LOCALAPPDATA\Programs\SH\SH.new") -and -not (Test-Path "$env:LOCALAPPDATA\Programs\SH\SH.old")) 'nothing left beside it'
Check (@((Set1).pinned).Count -eq 2) 'favorites kept'; Shot 'start' 0 0 1024 768 60

"--- tags, an own command, a group"
Start-Process $h -ArgumentList '--quit' -Wait; Start-Sleep 5
$s = Set1; $s | Add-Member -Force tags @(@{ id = 1; name = 'Gap'; color = 'red' }, @{ id = 2; name = 'Khach hang'; color = 'blue' })
$s | Add-Member -Force commands @(@{ id = 'ghi'; name = 'Ghi ra file'; run = 'cmd.exe /c echo {file}>C:\viec\ra.txt'; files = $true; folders = $true })
$s | Add-Member -Force favorite_groups @(@{ name = 'Cong viec'; collapsed = $false; items = @('C:\viec') })
[IO.File]::WriteAllText("$dir\settings.json", ($s | ConvertTo-Json -Depth 8)); Start-Process $h; Start-Sleep 15; Shot 'group' 0 0 1024 768 60
[T]::Go(372, 246); [T]::Click($false); Start-Sleep 2; Shot 'preview' 0 0 1024 768 60
[T]::Click($true); Start-Sleep 3; Shot 'menu' 0 0 1024 768 60; [T]::Keys(0x1B); Start-Sleep 1
[T]::Go(372, 246); [T]::Click($true); Start-Sleep 2; [T]::Go(437, 652); [T]::Click($false); Start-Sleep 4
$out = Get-Content C:\viec\ra.txt -ErrorAction SilentlyContinue; "   $out"; Check ("$out" -match 'bao-cao.txt') 'the own command ran on the file'
[T]::Go(372, 246); [T]::Click($true); Start-Sleep 2; [T]::Go(420, 493); [T]::Click($false); Start-Sleep 2; [T]::Go(693, 527); [T]::Click($false); Start-Sleep 2; Shot 'tags' 0 0 1024 768 60
 [T]::Keys(0x1B); Start-Sleep 1; [T]::Go(600, 560); [T]::Click($false); Start-Sleep 2
[T]::Go(735, 700); [T]::Click($false); Start-Sleep 2; Shot 'taglist' 0 0 1024 768 60; [T]::Keys(0x1B); Start-Sleep 1
[T]::Go(470, 50); [T]::Click($false); Start-Sleep 1; Add-Type -AssemblyName System.Windows.Forms; [Windows.Forms.SendKeys]::SendWait('tag:Gap'); Start-Sleep 4; Shot 'tagsearch' 0 0 1024 768 60; [T]::Go(1010, 560); [T]::Keys(0x1B); [T]::Keys(0x1B); Start-Sleep 1; [T]::Go(692, 700); Check ((Get-Content "$dir\tags.jsonl" -Raw) -match 'bao-cao') 'the tag is kept'; [T]::Keys(0x1B); [T]::Keys(0x1B); Start-Sleep 1
Get-ChildItem $dir | ForEach-Object Name
"--- Explorer starts again"
Stop-Process -Name explorer -Force; Start-Sleep 12; if (-not (Get-Process explorer -ErrorAction SilentlyContinue)) { Start-Process explorer; Start-Sleep 10 }
Select-String "$env:LOCALAPPDATA\SH\sh.log" -Pattern 'notification area icon' | ForEach-Object Line; Check (@(Select-String "$env:LOCALAPPDATA\SH\sh.log" -Pattern 'icon added, the taskbar').Count -ge 1) 'the tray icon is back'

"--- a Brave tab, switched back and forth"
Start-Process $h -ArgumentList '--url', 'https://example.com/'; Start-Sleep 25
$n = @(Get-Process brave).Count; for ($i = 0; $i -lt 22; $i++) { Api '{"v":1,"cmd":"run","id":"next_tab"}' | Out-Null; Start-Sleep -m 600 }; Start-Sleep 2; Shot 'brave' 0 0 1024 768 55
Check (@(Get-Process brave -ErrorAction SilentlyContinue).Count -ge 3) "Brave runs ($n)"; Check ([T]::IsWindowVisible([T]::ShMain())) 'SH is there'
Start-Process $h -ArgumentList '--quit' -Wait; Start-Sleep 6; Check (@(Get-Process SH -ErrorAction SilentlyContinue).Count -eq 0) 'SH quit'
Select-String "$env:LOCALAPPDATA\SH\sh.log" -Pattern 'panic|\[crash\]|ERROR|settled|WARN' | Select-Object -First 30 | ForEach-Object Line
"failed: $script:bad"
