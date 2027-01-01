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
  public static void Wheel(int d) { mouse_event(0x800, 0, 0, unchecked((uint)d), UIntPtr.Zero); }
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




Remove-Item C:\pics\* -Force
$raw = 'https://raw.githubusercontent.com'
$files = @{
  'a1 mat bang.dwg' = "$raw/LibreDWG/libredwg/HEAD/test/test-data/2018/Dynblocks.dwg"
  'a2 noi hoi.dwg' = "$raw/LibreDWG/libredwg/HEAD/test/test-data/2013/gh44-error.dwg"
  'b nha mau.ifc' = "$raw/xBimTeam/XbimSamples/HEAD/CreateWexBIM/SampleHouse.ifc"
  'c robot.fbx' = "$raw/mrdoob/three.js/HEAD/examples/models/fbx/Samba%20Dancing.fbx"
  'd bulong.step' = 'bulong.step'
  'e hop.max' = "$raw/assimp/assimp/HEAD/test/models/SourceFiles/CameraRollAnimWithChildObject.max"
  'f day deo.skp' = "$raw/FreeCAD/FreeCAD-library/HEAD/Medical%20Parts/Surgical%20mask%20strap/files/surgical_mask_strap.skp"
}
foreach ($f in $files.Keys) { if ($files[$f] -like 'http*') { curl.exe -sL -o "C:\pics\$f" $files[$f] } else { Copy-Item $files[$f] "C:\pics\$f" } }
Get-ChildItem C:\pics | ForEach-Object { "$($_.Name) $($_.Length)" }
$settings.pinned = @('C:\pics'); $settings.preview_width = 460
$session.session_windows[0].place = @{ x = 0; y = 0; width = 1024; height = 720; maximized = $false }
[IO.File]::WriteAllText("$dir\settings.json", ($settings | ConvertTo-Json -Depth 8)); [IO.File]::WriteAllText("$dir\session.json", ($session | ConvertTo-Json -Depth 8))
Start-Process $Exe; Start-Sleep 20; Shot 'start' 0 0 1024 768 55

# The rows' place on screen is read off the first picture; typing a name's start selects a file.
Add-Type -AssemblyName System.Windows.Forms
[T]::Go(420, 600); [T]::Click($false); Start-Sleep 1
$n = 0
foreach ($k in 'a1', 'a2', 'b ', 'c ', 'd ', 'e ', 'f ') {
  [Windows.Forms.SendKeys]::SendWait($k); Start-Sleep 7; $n++; Shot "s$n" 0 0 1024 768 60
}
"--- by mouse, in the pane"
[Windows.Forms.SendKeys]::SendWait('b '); Start-Sleep 5
function Drag($x0, $y0, $x1, $y1) { [T]::Go($x0, $y0); [T]::Press($false, $true); foreach ($i in 1..15) { [T]::SetCursorPos($x0 + ($x1 - $x0) * $i / 15, $y0 + ($y1 - $y0) * $i / 15) | Out-Null; Start-Sleep -m 40 }; [T]::Press($false, $false) }
Drag 700 250 860 300; Start-Sleep 2; Shot 'turned' 0 0 1024 768 60
 [T]::Go(780, 250); foreach ($i in 1..4) { [T]::Wheel(120); Start-Sleep -m 150 }; Start-Sleep 2; Shot 'zoomed' 0 0 1024 768 60
"--- Quick Look"
[T]::Go(420, 600); [Windows.Forms.SendKeys]::SendWait(' '); Start-Sleep 3; Shot 'look' 0 0 1024 768 60
[Windows.Forms.SendKeys]::SendWait(' '); Start-Sleep 1
Get-Process SH* | ForEach-Object { "$($_.ProcessName) $($_.Id) $([int]($_.WorkingSet64 / 1MB)) MB" }
Select-String "$env:LOCALAPPDATA\SH\sh.log" -Pattern 'panic|\[crash\]|model' | ForEach-Object Line
"failed: $script:bad"
