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
  [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h, uint m, IntPtr w, IntPtr l);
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
  [DllImport("user32.dll")] public static extern IntPtr GetWindow(IntPtr h, uint c);
  public static IntPtr Tg() { return FindWindow("Tauri Window", null); }
  public static string Wins() { var s = new StringBuilder(); EnumWindows((h, p) => { if (IsWindowVisible(h) && Name(h).StartsWith("Chrome_WidgetWin_1")) s.AppendLine("   " + Name(h) + " " + Rect(h) + " owner " + GetWindow(h, 4)); return true; }, IntPtr.Zero); return s.ToString(); }
  [DllImport("user32.dll")] static extern IntPtr WindowFromPoint(Point p);
  [DllImport("user32.dll")] static extern bool GetCursorPos(out Point p);
  public static string Under() { Point p; GetCursorPos(out p); var h = WindowFromPoint(p); return p + " " + Name(h) + " " + Rect(h); }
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



function BraveMain { @(Get-CimInstance Win32_Process -Filter "Name='brave.exe'" | Where-Object { $_.CommandLine -notmatch '--type=' }) }
function Titles { [T]::Wins() }
"--- a stand-in for the site, on this machine alone"
$cert = New-SelfSignedCertificate -DnsName 'claude.ai', 'github.com', 'accounts.google.com' -CertStoreLocation Cert:\LocalMachine\My
Export-Certificate -Cert $cert -FilePath c.cer | Out-Null; Import-Certificate c.cer -CertStoreLocation Cert:\LocalMachine\Root | Out-Null
Export-PfxCertificate -Cert $cert -FilePath c.pfx -Password (ConvertTo-SecureString 'x' -AsPlainText -Force) | Out-Null
Add-Content "$env:WINDIR\System32\drivers\etc\hosts" "`n127.0.0.1 claude.ai`n127.0.0.1 github.com`n127.0.0.1 accounts.google.com"
Start-Process node -ArgumentList 'site.js' -WindowStyle Hidden; Start-Sleep 3
$session.session_windows[0].tabs += @{ page = 'claude2'; panes = @('C:\pics'); active_pane = 0; ratio = 0.5 }; $session.session_windows[0].active = 1
[IO.File]::WriteAllText("$dir\session.json", ($session | ConvertTo-Json -Depth 8))
Start-Process $Exe; Start-Sleep 70; Shot 'claude2' 0 0 1024 768 60; Titles
Get-ChildItem "$env:LOCALAPPDATA\SH" | ForEach-Object Name
(BraveMain).CommandLine
function Back { Api '{"v":1,"cmd":"run","id":"prev_tab"}' | Out-Null; Start-Sleep 3 }
Back; Back; Shot 'again' 0 0 1024 768 60; Titles
"--- a plain link"
[T]::Go(500, 260); [T]::Click($false); Start-Sleep 25; Shot 'plain' 0 0 1024 768 60; Titles
function Back { Api '{"v":1,"cmd":"run","id":"prev_tab"}' | Out-Null; Start-Sleep 3 }
Get-Content seen.txt; (BraveMain).CommandLine
Back
"--- a link opened by script"
[T]::Go(500, 340); [T]::Click($false); Start-Sleep 8; Shot 'script' 0 0 1024 768 60; Titles
Back
"--- opened empty, then sent on"
function Nudge { foreach ($q in 1..8) { [T]::SetCursorPos(560 - $q * 6, 300) | Out-Null; Start-Sleep -m 60 } }
function Log { (Get-Content seen.txt | Select-Object -Last 4) -join ' |' }
[T]::Go(500, 420); "   under the mouse: $([T]::Under()) front $([T]::Name([T]::GetForegroundWindow()))"; [T]::Click($false); Start-Sleep 2; "   1: $(Log)"
if ((Log) -notmatch 'late') { [T]::Go(480, 415); [T]::Click($false); Start-Sleep 2; "   2: $(Log)" }
foreach ($i in 1..10) { Start-Sleep -m 700; Titles }; Start-Sleep 4; Shot 'late' 0 0 1024 768 60
Get-Content seen.txt; Back; Titles
foreach ($k in 1..10) { if (-not ([T]::Wins() -match 'stand-in')) { [T]::Go(418, 98); [T]::Click($false); Start-Sleep 2 }
  $y = @(340, 260)[$k % 2]; $c = @(Get-Content seen.txt).Count; Nudge; [T]::Go(500, $y); [T]::Click($false); Start-Sleep 6; "   round $k at $y  : $(@(Get-Content seen.txt).Count - $c) new, on $([T]::Name([T]::GetForegroundWindow())), $(Log)" }
if (-not ([T]::Wins() -match 'stand-in')) { Api '{"v":1,"cmd":"run","id":"prev_tab"}' | Out-Null; Start-Sleep 3 }
Shot 'tabs' 0 0 1024 768 60
"--- a sign-in pop-up stays"
if (-not ([T]::Wins() -match 'stand-in')) { Api '{"v":1,"cmd":"run","id":"next_tab"}' | Out-Null; Start-Sleep 3 }
[T]::Go(500, 500); [T]::Click($false); foreach ($i in 1..4) { Start-Sleep 1; Titles }; Start-Sleep 3; Shot 'popup' 0 0 1024 768 60
Get-Content seen.txt
Select-String "$env:LOCALAPPDATA\SH\sh.log" -Pattern 'panic|\[crash\]|second Claude' | ForEach-Object Line
"failed: $script:bad"
