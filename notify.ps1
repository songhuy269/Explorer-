# A program with a magenta notification icon that writes down what it hears.
Add-Type -AssemblyName System.Windows.Forms, System.Drawing
$bmp = New-Object Drawing.Bitmap 16, 16; $g = [Drawing.Graphics]::FromImage($bmp); $g.Clear([Drawing.Color]::Magenta); $g.Dispose()
$n = New-Object Windows.Forms.NotifyIcon; $n.Icon = [Drawing.Icon]::FromHandle($bmp.GetHicon()); $n.Text = 'magenta'; $n.Visible = $true
$log = "$PSScriptRoot\notify.log"; Set-Content $log 'start'
$w = { param($what, $e) Add-Content $log "$what $($e.Button)" }
$n.Add_MouseDown({ param($s, $e) & $w 'down' $e }); $n.Add_MouseUp({ param($s, $e) & $w 'up' $e }); $n.Add_MouseDoubleClick({ param($s, $e) & $w 'double' $e })
[Windows.Forms.Application]::Run()
