$ErrorActionPreference = 'Continue'
$h = "$env:LOCALAPPDATA\Programs\SH\SH.exe"
function Run-Of { Get-CimInstance Win32_Process -Filter "Name like 'SH%.exe'" | ForEach-Object { "   pid $($_.ProcessId) $($_.CommandLine) started $($_.CreationDate.ToString('HH:mm:ss'))" } }
function Same($a, $b) { (Get-FileHash $a).Hash -eq (Get-FileHash $b).Hash }
"--- times of the exe, by how the zip was taken out; zone $((Get-TimeZone).Id), now $(Get-Date)"
Expand-Archive old.zip x-old; Expand-Archive new.zip x-new
New-Item -ItemType Directory s-new | Out-Null
$sh = New-Object -ComObject Shell.Application
$sh.NameSpace("$PWD\s-new").CopyHere($sh.NameSpace("$PWD\new.zip").Items(), 20); Start-Sleep 5
mkdir t-new | Out-Null; tar -xf new.zip -C t-new
7z x new.zip -oz-new | Out-Null
Get-ChildItem x-old, x-new, s-new, t-new, z-new -Recurse -Filter *.exe | ForEach-Object { "   $($_.FullName.Substring($PWD.Path.Length)) $($_.LastWriteTime) $($_.Length)" }
$old = (Resolve-Path x-old\SH_v30.exe).Path; $new = (Resolve-Path x-new\SH_v37.exe).Path

$dir = "$env:APPDATA\Arke"; New-Item -ItemType Directory -Force $dir | Out-Null
$settings = @{ start_location = 'last_session'; onboarding_done = $true; onboarding_offered = $true; whats_new_auto = $false; update_auto = $false; open_folders_in_arke = $false; welcome_seen = $true }
$tab = { param($p, $more) @{ panes = @($p); active_pane = 0; ratio = 0.5 } + $more }
$session = @{ session_windows = @(@{ active = 0; place = @{ x = 40; y = 30; width = 940; height = 660; maximized = $false }
    tabs = @((& $tab 'C:\Windows' @{}), (& $tab 'C:\Windows' @{ page = 'notepadpp' }), (& $tab 'C:\Windows' @{ page = 'brave' })) }) }
function Fresh($what, $oldTime) {
  "=== $what"
  Get-Process SH*, brave, 'notepad++' -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue; Start-Sleep 3
  Remove-Item $h, "$env:LOCALAPPDATA\Arke\arke.log" -Force -ErrorAction SilentlyContinue
  [IO.File]::WriteAllText("$dir\settings.json", ($settings | ConvertTo-Json -Depth 8))
  [IO.File]::WriteAllText("$dir\session.json", ($session | ConvertTo-Json -Depth 8))
  (Get-Item $old).LastWriteTime = $oldTime
  Start-Process $old; Start-Sleep 25
  "   home is the old one: $(Same $h $old), $((Get-Item $h).LastWriteTime)"; Run-Of
}
function Open-And-Wait($exe) { $p = Start-Process $exe -PassThru; if (-not $p.WaitForExit(60000)) { "   still there after 60 s: '$($p.MainWindowTitle)'"; Stop-Process -Id $p.Id -Force } }
function After($secs) {
  Start-Sleep $secs
  "   home is v37: $(Same $h $new), $((Get-Item $h).LastWriteTime)"; Run-Of
  "   log:"; Get-Content "$env:LOCALAPPDATA\Arke\arke.log" -ErrorAction SilentlyContinue | Select-String 'settled|older copy|resident|quit|copy' | Select-Object -Last 12 | ForEach-Object { "     $($_.Line)" }
}
$t = (Get-Item $new).LastWriteTime
Fresh 'A: v30 a day older' $t.AddDays(-1)
$c = Get-Date; Open-And-Wait $new; "   v37's first process ended after $((Get-Date) - $c)"; After 15
Fresh 'B: v30 put there after the time v36 carries' $t.AddHours(3)
Open-And-Wait $new; After 15
Expand-Archive mid.zip x-mid; $old = (Resolve-Path x-mid\SH_v36.exe).Path
Fresh 'C: v36 in place, with a later date' $t.AddHours(3)
Open-And-Wait $new; After 15
'=== D: v36 opened again while v37 runs'
(Get-Item $old).LastWriteTime = $t.AddHours(-8); Open-And-Wait $old; After 12
Get-Process SH*, brave, 'notepad++' -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue
exit 0
