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
Remove-Item $h -Force -ErrorAction SilentlyContinue
$dir = "$env:APPDATA\SH"; New-Item -ItemType Directory -Force $dir | Out-Null
New-Item -ItemType Directory -Force C:\pics | Out-Null
$b = New-Object Drawing.Bitmap 400, 300; $g = [Drawing.Graphics]::FromImage($b); $g.Clear([Drawing.Color]::Magenta); $g.Dispose(); $b.Save('C:\pics\hong.png'); $b.Dispose()
$settings = @{ start_location = 'last_session'; onboarding_done = $true; onboarding_offered = $true; whats_new_auto = $false; update_auto = $false; open_folders_in_arke = $false; welcome_seen = $true; confirm_close_tabs = $false; tab_layout = 'horizontal'; language = 'vi' }
$session = @{ session_windows = @(@{ active = 0; place = @{ x = 40; y = 30; width = 940; height = 690; maximized = $false }; tabs = @(@{ panes = @('C:\pics'); active_pane = 0; ratio = 0.5 }) }) }
[IO.File]::WriteAllText("$dir\settings.json", ($settings | ConvertTo-Json -Depth 8)); [IO.File]::WriteAllText("$dir\session.json", ($session | ConvertTo-Json -Depth 8))

function Server { @(Get-CimInstance Win32_Process -Filter "Name='KhoAnh.exe'") }
function Page { @(Get-CimInstance Win32_Process -Filter "Name='brave.exe'" | Where-Object { $_.CommandLine -match 'KhoAnhTab' -and $_.CommandLine -notmatch '--type=' }) }
function Api($json) { ($json | & $h --api - 2>&1) -join '' }
function Got { @(Get-ChildItem "$env:TEMP\ka\*.txt" -ErrorAction SilentlyContinue) }
function Last { $x = @(Got); if ($x.Count) { [IO.File]::ReadAllText($x[-1].FullName) } }
function Set1 { Get-Content "$dir\settings.json" -Raw | ConvertFrom-Json }
function Drag($from, $to, $shot) {
  [T]::Go($from.X, $from.Y); [T]::Press($false, $true); Start-Sleep -m 150
  for ($i = 1; $i -le 30; $i++) { [T]::SetCursorPos($from.X + ($to.X - $from.X) * $i / 30, $from.Y + ($to.Y - $from.Y) * $i / 30) | Out-Null; Start-Sleep -m 40 }
  for ($i = 0; $i -lt 8; $i++) { [T]::SetCursorPos($to.X + $i % 2, $to.Y) | Out-Null; Start-Sleep -m 100 }
  if ($shot) { Shot $shot 0 0 1024 768 50 }
  [T]::Press($false, $false); Start-Sleep 1
}
Remove-Item "$env:TEMP\ka" -Recurse -Force -ErrorAction SilentlyContinue
New-Item -ItemType Directory -Force D:\Downloads\KhoAnh | Out-Null; Copy-Item standin\KhoAnh.exe D:\Downloads\KhoAnh\KhoAnh.exe
Start-Process $Exe; Start-Sleep 45
$box = [T]::Box; Check ($box -ne [IntPtr]::Zero -and [T]::IsWindowVisible($box)) "the box is there: $([T]::Rect($box))"
Check (@(Server).Count -eq 0) 'no server runs yet'
Shot 'folder' 0 0 1024 768 55

"--- a file from the folder tab"
$at = New-Object Drawing.Point 372, 212
Drag $at ([T]::Mid($box)) 'over'; Start-Sleep 8; Shot 'saved' 0 0 1024 768 50
"   $(Last)"; Check ((Last) -match 'hong.png.*400x300 ok=true') 'the file reached the library'; Check (@(Server).Count -eq 1) 'SH started the server for it'
"   main window handle is the box: $((Get-Process SH | Select-Object -First 1).MainWindowHandle -eq $box)"; Check (Test-Path C:\pics\hong.png) 'the file stays in its folder'
Start-Sleep 4; "   box: $([T]::Rect($box))"

"--- a picture from a page in the Brave tab"
Start-Process $h -ArgumentList '--url', 'http://127.0.0.1:47831/pic'; Start-Sleep 25
$at = [T]::Magenta(120, 700); "   the picture at $at"; $n = @(Got).Count; Check ([T]::IsWindowVisible($box)) 'the box is over the Brave tab'
Drag (New-Object Drawing.Point ($at.X + 60), ($at.Y + 60)) ([T]::Mid($box)) 'brave'; Start-Sleep 5; Shot 'bravesaved' 0 0 1024 768 50
"   $(Last)"; Check (@(Got).Count -eq $n + 1 -and (Last) -match 'Hoa sen.*pic.png.*320x200 ok=true') 'the page picture reached the library'
Start-Sleep 5

"--- a copied picture"
$n = @(Got).Count; Add-Type -AssemblyName System.Windows.Forms; $b = New-Object Drawing.Bitmap 123, 77; [Windows.Forms.Clipboard]::SetImage($b); Start-Sleep 1
$m = [T]::Mid($box); [T]::Go($m.X, $m.Y); [T]::Click($true); Start-Sleep 1; Shot 'menu' 0 0 1024 768 50
[T]::Keys(0x28); Start-Sleep -m 300; [T]::Keys(0x0D); Start-Sleep 5; "   $(Last)"; Check (@(Got).Count -eq $n + 1 -and (Last) -match '123x77 ok=true') 'the copied picture reached the library'
Start-Sleep 5

"--- moved, pressed, put away"
$m = [T]::Mid($box); Drag $m (New-Object Drawing.Point 500, 500); Start-Sleep 3
"   at $([T]::Rect($box)), remembered $((Set1).photo_box_at)"; Check ([Math]::Abs([T]::Mid($box).X - 500) -lt 4) 'it moves'; Check (@((Set1).photo_box_at).Count -eq 2) 'and its place is remembered'
$main = [T]::ShMain(); [T]::ShowWindow($main, 6) | Out-Null; Start-Sleep 3; Check (-not [T]::IsWindowVisible($box)) 'with SH minimized it is away'
[T]::ShowWindow($main, 9) | Out-Null; Start-Sleep 3; Check ([T]::IsWindowVisible($box)) 'and back with it'
$m = [T]::Mid($box); [T]::Go($m.X, $m.Y); [T]::Click($false); Start-Sleep 20; Check (@(Page).Count -eq 1) 'a press opens the photo tab'; Shot 'tab' 0 0 1024 768 50
"   drop with the tab open"; $n = @(Got).Count; [Windows.Forms.Clipboard]::SetImage((New-Object Drawing.Bitmap 50, 50)); $m = [T]::Mid($box); [T]::Go($m.X, $m.Y); [T]::Click($true); Start-Sleep 1; [T]::Keys(0x28); Start-Sleep -m 300; [T]::Keys(0x0D)
Start-Sleep 75; Check (@(Got).Count -eq $n + 1) 'taken with the tab open'; Check (@(Server).Count -eq 1) 'the server stays for the tab'
"   close: $(Api '{"v":1,"cmd":"run","id":"close_tab"}')"; Start-Sleep 12; Check (@(Server).Count -eq 0) 'and ends with it'
$m = [T]::Mid($box); [T]::Go($m.X, $m.Y); [T]::Click($true); Start-Sleep 1; [T]::Keys(0x26); Start-Sleep -m 300; [T]::Keys(0x0D); Start-Sleep 3
Check (-not [T]::IsWindowVisible($box)) 'its menu puts it away'; Check ((Set1).photo_box -eq $false) 'and the setting is off'
Start-Process $h -ArgumentList '--quit' -Wait; Start-Sleep 4; Check ([T]::Box -eq [IntPtr]::Zero) 'gone with SH'; Check (@(Get-ChildItem "$env:TEMP\SH-photo-*").Count -eq 0) 'no files left behind'
Select-String "$env:LOCALAPPDATA\SH\sh.log" -Pattern 'photo box|panic|\[crash\]' | Select-Object -First 25 | ForEach-Object Line
"failed: $script:bad"
