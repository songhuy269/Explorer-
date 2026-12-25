param([string] $Old, [string] $New)
$ErrorActionPreference = 'Continue'; "=================== rename"
$script:bad = 0
function Check($ok, $what) { if ($ok) { "ok    $what" } else { "FAIL  $what"; $script:bad++ } }
function Open-Exe($exe, $more) { $p = if ($more) { Start-Process $exe -ArgumentList $more -PassThru } else { Start-Process $exe -PassThru }; if (-not $p.WaitForExit(60000)) { "   still there after 60 s: '$($p.MainWindowTitle)'" } }
$h = "$env:LOCALAPPDATA\Programs\SH\SH.exe"; $sid = [Security.Principal.WindowsIdentity]::GetCurrent().User.Value
$from = "$env:APPDATA\Arke"; New-Item -ItemType Directory -Force $from | Out-Null
$settings = @{ start_location = 'last_session'; onboarding_done = $true; onboarding_offered = $true; whats_new_auto = $false; update_auto = $false; welcome_seen = $true; confirm_close_tabs = $false; autostart = $true; global_search = $true; start_menu = $true; double_click_closes_tab = $true; open_folders_in_arke = $true }
$session = @{ session_windows = @(@{ active = 1; place = @{ x = 40; y = 30; width = 940; height = 600; maximized = $false }; tabs = @(@{ panes = @('C:\Windows'); active_pane = 0; ratio = 0.5 }, @{ panes = @('C:\Users'); active_pane = 0; ratio = 0.5 }) }) }
[IO.File]::WriteAllText("$from\settings.json", ($settings | ConvertTo-Json -Depth 8)); [IO.File]::WriteAllText("$from\session.json", ($session | ConvertTo-Json -Depth 8))
New-Item -ItemType Directory -Force "$env:LOCALAPPDATA\SH\ClaudeAccount2" | Out-Null; Set-Content "$env:LOCALAPPDATA\SH\ClaudeAccount2\keep.txt" 'mine'
cmdkey '/generic:Arke:sftp://bob@nas.local:22' /user:bob /pass:secret | Out-Null
"--- before: v40"
Open-Exe $Old; Start-Sleep 20
Start-Process $h -ArgumentList '--indexd', 'install', '--user', $sid -Wait; Start-Process $h -ArgumentList '--quit' -Wait; Start-Sleep 3; Start-Process $h; Start-Sleep 20; Get-Service ArkeIndex | Format-Table Name, DisplayName, Status -HideTableHeaders | Out-String | ForEach-Object Trim
Get-ChildItem $env:APPDATA\Arke, $env:LOCALAPPDATA\Arke | ForEach-Object { "   $($_.FullName)" }
$links = "$env:APPDATA\Microsoft\Windows\Start Menu\Programs"
Get-ChildItem $links -Recurse -Include Arke.lnk, SH.lnk | ForEach-Object { "   $($_.FullName)" }
"--- the new one opened while v40 runs"
Open-Exe $New; Start-Sleep 25
$run = @(Get-CimInstance Win32_Process -Filter "Name like 'SH%.exe' or Name like 'arke%'"); $run | ForEach-Object { "   $($_.Name) $($_.CommandLine)" }
Check ((Get-FileHash $h).Hash -eq (Get-FileHash $New).Hash) 'the new build is in place'
Check (-not (Test-Path $env:APPDATA\Arke)) 'the settings folder by the old name is gone'
$s = Get-Content "$env:APPDATA\SH\settings.json" -Raw | ConvertFrom-Json
Check ($s.double_click_closes_tab -and $s.autostart -and $s.start_menu) 'the settings came along'
$tabs = (Get-Content "$env:APPDATA\SH\session.json" -Raw); Check ($tabs -match 'Users' -and $tabs -match 'Windows') 'the tabs too'
"   title: $((Get-Process SH -ErrorAction SilentlyContinue | Where-Object MainWindowTitle | Select-Object -First 1).MainWindowTitle)"
Check (-not (Test-Path $env:LOCALAPPDATA\Arke)) "the data folder by the old name is gone ($((Get-ChildItem $env:LOCALAPPDATA\Arke -ErrorAction SilentlyContinue).Name -join ', '))"
Check (Test-Path "$env:LOCALAPPDATA\SH\ClaudeAccount2\keep.txt") "Claude 2's profile is untouched"
Get-ChildItem $env:LOCALAPPDATA\SH, $env:APPDATA\SH | ForEach-Object { "   $($_.FullName)" }
$l = @(Get-ChildItem $links -Recurse -Include Arke.lnk, SH.lnk); $l | ForEach-Object { "   $($_.FullName)" }; Check ($l.Count -eq 2 -and @($l | Where-Object Name -eq 'Arke.lnk').Count -eq 0) 'the shortcuts are SH.lnk'
$c = (cmdkey /list) -join "`n"; Check ($c -match 'SH:sftp://bob@nas' -and $c -notmatch 'Arke:') 'the saved password goes by SH'
"--- service"
"   log: $((Select-String "$env:LOCALAPPDATA\SH\sh.log" -Pattern 'index service|search service|journal|taken over|saved passwords|shortcut' | Select-Object -Last 10 | ForEach-Object Line) -join "`n        ")"
Check ((Get-Service ArkeIndex).Status -eq 'Running') "the new SH uses the service by the old name until it is replaced ($((Get-Service ArkeIndex).Status))"
Start-Process $h -ArgumentList '--indexd', 'install', '--user', $sid -Wait
Check (-not (Get-Service ArkeIndex -ErrorAction SilentlyContinue)) 'the service by the old name is gone'
Check ([bool](Get-Service SHIndex -ErrorAction SilentlyContinue)) 'SHIndex is there'; Get-Service SHIndex -ErrorAction SilentlyContinue | ForEach-Object { "   $($_.Name) '$($_.DisplayName)'" }
Check (-not (Test-Path "$env:ProgramFiles\Arke")) 'Program Files\Arke is gone'; Get-ChildItem "$env:ProgramFiles\SH" | ForEach-Object { "   $($_.FullName)" }
"--- started again"
Start-Process $h -ArgumentList '--quit' -Wait; Start-Sleep 4; Start-Process $h; Start-Sleep 25
$svc = Get-Service SHIndex; Check ($svc.Status -eq 'Running') "SH uses SHIndex ($($svc.Status))"
Get-Process sh-indexd, arke* -ErrorAction SilentlyContinue | ForEach-Object { "   process $($_.Name) $($_.Path)" }
Check (-not (Test-Path $env:APPDATA\Arke) -and -not (Test-Path $env:LOCALAPPDATA\Arke)) 'no folder by the old name comes back'
Check (-not (Select-String "$env:LOCALAPPDATA\SH\sh.log" -Pattern 'ServicePlaceholder|panic|\[crash\]| ERROR ')) 'nothing wrong in the log'
"--- what Windows still knows by the old name"
Add-Type @'
using System; using System.Text; using System.Runtime.InteropServices; using System.Collections.Generic;
public static class C { delegate bool E(IntPtr h, IntPtr l); [DllImport("user32.dll")] static extern bool EnumWindows(E f, IntPtr l); [DllImport("user32.dll", CharSet=CharSet.Unicode)] static extern int GetClassName(IntPtr h, StringBuilder s, int n); [DllImport("user32.dll", CharSet=CharSet.Unicode)] static extern IntPtr FindWindowEx(IntPtr p, IntPtr a, string c, string t);
public static string All() { var l = new List<string>(); E f = (h, p) => { var s = new StringBuilder(200); GetClassName(h, s, 200); var n = s.ToString(); if (n.StartsWith("Arke") || n.StartsWith("SH")) l.Add(n); return true; }; EnumWindows(f, IntPtr.Zero); var m = IntPtr.Zero; while ((m = FindWindowEx((IntPtr)(-3), m, null, null)) != IntPtr.Zero) f(m, IntPtr.Zero); return string.Join(", ", l); } }
'@
"   window classes: $([C]::All())"
"   pipes: $(([IO.Directory]::GetFiles('\\.\pipe\') | Where-Object { $_ -match 'arke|\\sh[.-]' }) -join ', ')"
foreach ($k in 'HKCU\Software', 'HKLM\Software\Classes', 'HKLM\SYSTEM\CurrentControlSet\Services', 'HKLM\Software\Microsoft\Windows\CurrentVersion') { reg query $k /s /f Arke 2>$null | Where-Object { $_ -match 'arke' } | Select-Object -First 12 | ForEach-Object { "   $_" } }
Get-ChildItem $env:USERPROFILE, $env:ProgramData, $env:ProgramFiles -Recurse -Force -Filter '*arke*' -ErrorAction SilentlyContinue | Where-Object { $_.FullName -notmatch 'market|Marke|\\a\\|actions-runner' } | Select-Object -First 15 | ForEach-Object { "   $($_.FullName)" }
"failed: $script:bad"
