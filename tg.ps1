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


function Tg { @(Get-Process telegram_air -ErrorAction SilentlyContinue) }
"--- the program itself"
[Net.ServicePointManager]::SecurityProtocol = 'Tls12'
$as = @(foreach ($r in 'Ajaxy/telegram-tt', 'Ajaxy/telegram-air') { try { (Invoke-RestMethod "https://api.github.com/repos/$r/releases?per_page=15" -Headers @{ Authorization = "Bearer $env:GH_TOKEN" }) | ForEach-Object { $_.assets } } catch { "   $r $($_.Exception.Message)" | Out-Host } })
$as | Select-Object -First 12 | ForEach-Object { "   $($_.name) $($_.updated_at)" }
$u = ($as | Where-Object { $_.name -match '\.exe$' -and $_.name -notmatch 'arm64|aarch64' } | Select-Object -First 1).browser_download_url; "   $u"
Invoke-WebRequest $u -OutFile tg.exe -UseBasicParsing; Start-Process .\tg.exe -ArgumentList '/S' -Wait; Start-Sleep 5
Get-ChildItem "$env:LOCALAPPDATA\Telegram Air", "$env:LOCALAPPDATA\Programs\Telegram Air" -Filter *.exe -ErrorAction SilentlyContinue | ForEach-Object FullName
Get-StartApps | Where-Object Name -match 'Telegram' | ForEach-Object { "$($_.Name) = $($_.AppID)" }
Tg | Stop-Process -Force -ErrorAction SilentlyContinue; Start-Sleep 2
$session.session_windows[0].tabs += @{ page = 'telegram_air'; panes = @('C:\pics'); active_pane = 0; ratio = 0.5 }; $session.session_windows[0].active = 1
[IO.File]::WriteAllText("$dir\session.json", ($session | ConvertTo-Json -Depth 8))
Start-Process $Exe; Start-Sleep 60
Check (@(Tg).Count -ge 1) 'Telegram Air was started for its tab'; $w = [T]::Tg(); "   window $([T]::Rect($w)) visible $([T]::IsWindowVisible($w)) owner $([T]::GetWindow($w, 4)) SH $([T]::ShMain())"
Check ([T]::GetWindow($w, 4) -eq [T]::ShMain() -and [T]::IsWindowVisible($w)) 'it sits in the tab'; Shot 'docked' 0 0 1024 768 55
"--- switched back and forth"
for ($i = 0; $i -lt 21; $i++) { Api '{"v":1,"cmd":"run","id":"next_tab"}' | Out-Null; Start-Sleep -m 500 }; Start-Sleep 1; Shot 'folder' 0 0 1024 768 55
Api '{"v":1,"cmd":"run","id":"next_tab"}' | Out-Null; Start-Sleep -m 400; Shot 'back' 0 0 1024 768 55
"   now $([T]::Rect([T]::Tg()))"; Check ([T]::GetWindow([T]::Tg(), 4) -eq [T]::ShMain()) 'still in the tab'
"--- hidden by its own close"
[T]::PostMessage([T]::Tg(), 0x10, [IntPtr]::Zero, [IntPtr]::Zero) | Out-Null; Start-Sleep 5
Check ([T]::IsWindowVisible([T]::Tg()) -and [T]::GetWindow([T]::Tg(), 4) -eq [T]::ShMain()) 'comes back into the tab'
"--- its tab closed"
Api '{"v":1,"cmd":"run","id":"close_tab"}' | Out-Null; Start-Sleep 8; Check (@(Tg).Count -eq 0) 'it quits with the tab'
Tg | Stop-Process -Force -ErrorAction SilentlyContinue; Start-Sleep 2
"--- hidden in the notification area before"
$x = "$env:LOCALAPPDATA\Telegram Air\telegram_air.exe"; Start-Process $x; Start-Sleep 12; $w = [T]::Tg(); Shot 'alone' 0 0 1024 768 55
[T]::PostMessage($w, 0x10, [IntPtr]::Zero, [IntPtr]::Zero) | Out-Null; Start-Sleep 3; "   hidden: $(-not [T]::IsWindowVisible($w))"
[T]::SetForegroundWindow([T]::ShMain()) | Out-Null; [T]::Go(588, 98); [T]::Click($false); Start-Sleep 2; Shot 'apps' 0 0 1024 768 60
[T]::Go(671, 237); [T]::Click($false); Start-Sleep 5; $w = [T]::Tg(); "   $([T]::Rect($w)) visible $([T]::IsWindowVisible($w))"
Check ([T]::IsWindowVisible($w) -and [T]::GetWindow($w, 4) -eq [T]::ShMain()) 'the hidden window is taken into the tab'
Shot 'taken' 0 0 1024 768 55
Api '{"v":1,"cmd":"run","id":"close_tab"}' | Out-Null; Start-Sleep 8; Check (@(Tg).Count -eq 0) 'it quits with the tab again'
[T]::Go(588, 98); [T]::Click($false); Start-Sleep 2; [T]::Go(671, 237); [T]::Click($false); Start-Sleep 12
Check ([T]::IsWindowVisible([T]::Tg()) -and [T]::GetWindow([T]::Tg(), 4) -eq [T]::ShMain()) 'opened from the menu while it is not running'
[T]::Go(600, 640); [T]::Click($false); Start-Sleep 1; Shot 'fresh' 0 0 1024 768 55
Start-Process $h -ArgumentList '--quit' -Wait; Start-Sleep 8; Check (@(Get-Process SH -ErrorAction SilentlyContinue).Count -eq 0) 'SH quit'; Check (@(Tg).Count -eq 0) 'and Telegram Air with it'
Select-String "$env:LOCALAPPDATA\SH\sh.log" -Pattern 'panic|\[crash\]|did not start' | ForEach-Object Line
"failed: $script:bad"
