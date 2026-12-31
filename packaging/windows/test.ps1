# Installs the setup, starts the app from where it was installed, installs once more while it and a
# portable one run, and removes it again, first without and then with all that it has kept.
# This is for a computer without a BloodLust of its own, whose list it would delete.
param([Parameter(Mandatory)][string]$Dist)

$ErrorActionPreference = 'Stop'
$Dist = (Resolve-Path $Dist).Path
# Not the folder for temporary files: Windows may give that one a short name, and processes a long one.
$work = Join-Path $env:LOCALAPPDATA "bloodlust-test-$PID"
New-Item -ItemType Directory $work | Out-Null

function Fail($why) { throw $why }

function Invoke-And-Wait($program, $arguments) {
  $process = Start-Process $program $arguments -PassThru
  if (-not $process.WaitForExit(180000)) { Fail "$program $arguments did not end" }
  if ($process.ExitCode -ne 0) { Fail "$program $arguments ended with $($process.ExitCode)" }
}

function Test-App($folder, $more = @()) {
  $app = Join-Path $folder 'bloodlust.exe'
  $process = Start-Process $app (@('--self-test') + $more) -PassThru -Wait -NoNewWindow `
    -RedirectStandardOutput "$work\out.txt" -RedirectStandardError "$work\err.txt"
  Get-Content "$work\out.txt", "$work\err.txt"
  if ($process.ExitCode -ne 0) { Fail "$app --self-test $more ended with $($process.ExitCode)" }
}

function Test-Bundled-Media($folder) {
  foreach ($tool in @('ffmpeg.exe', 'ffprobe.exe', 'yt-dlp.exe')) {
    if (-not (Test-Path (Join-Path $folder $tool))) {
      Fail "$tool was not bundled in $folder"
    }
  }
}

# The taskbar, shortcuts and the list of apps take the icon from the program.
Add-Type -Namespace Win32 -Name Shell -MemberDefinition @'
[DllImport("shell32.dll", CharSet = CharSet.Unicode)]
public static extern uint ExtractIconEx(string file, int index, IntPtr[] large, IntPtr[] small, uint count);
[DllImport("user32.dll")]
public static extern bool DestroyIcon(IntPtr icon);
'@
function Test-Icon($app) {
  # Taken out and not only counted, since a damaged one counts too.
  $icon = [IntPtr[]]::new(1)
  $taken = [Win32.Shell]::ExtractIconEx($app, 0, $icon, $null, 1)
  if ($taken -ne 1 -or $icon[0] -eq [IntPtr]::Zero) { Fail "$app has no icon" }
  [void][Win32.Shell]::DestroyIcon($icon[0])
}

# Windows gives a window program no console, so it has to find the one that it was started from.
function Test-Words($app) {
  $piped = & $app --version | Out-String
  if ($piped -notlike 'BloodLust *') { Fail "through a pipe came: $piped" }
  $probe = "$work\probe.ps1"
  Set-Content $probe @"
Start-Process '$app' '--version' -Wait -NoNewWindow
`$screen = `$Host.UI.RawUI
`$all = New-Object Management.Automation.Host.Rectangle 0, 0, (`$screen.BufferSize.Width - 1), 20
-join (`$screen.GetBufferContents(`$all) | ForEach-Object Character) | Set-Content '$work\screen.txt'
"@
  Start-Process conhost.exe "powershell.exe -NoProfile -ExecutionPolicy Bypass -File `"$probe`"" -Wait
  $seen = Get-Content "$work\screen.txt" -Raw
  if ($seen -notlike '*BloodLust [0-9]*') { Fail "on the console stood: $seen" }
}

function Get-Running($folder, $program = 'bloodlust') {
  @(Get-Process $program -ErrorAction SilentlyContinue | Where-Object Path -EQ "$folder\$program.exe")
}

# Everything that BloodLust leaves on a computer. The app itself writes the list, the password and the
# name; that it knows the autostart by this name is tested below.
$id = 'io.github.yappologistic.BloodLust'
$data = Join-Path $env:APPDATA 'BloodLust'
$run = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'
$approved = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run'
$listed = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\BloodLust'
function Test-Password($name) { (cmdkey /list | Out-String) -like "*rune:acct:${name}*" }

function Get-Traces {
  if (Test-Path "$data\ledger.log") { 'list' }
  if (Test-Password '9:BloodLust:') { 'password' }
  if (Get-ItemProperty $run $id -ErrorAction SilentlyContinue) { 'autostart' }
  if (Get-ItemProperty $approved $id -ErrorAction SilentlyContinue) { 'approval' }
  if (Test-Path "HKCU:\Software\Classes\AppUserModelId\$id") { 'name' }
  if (Test-Path 'HKCU:\Software\Classes\bloodlust') { 'scheme' }
  if (Test-Path $listed) { 'entry' }
  if (Test-Path "$([Environment]::GetFolderPath('Programs'))\BloodLust.lnk") { 'shortcut' }
}

function Test-Traces($when, $expected) {
  $there = (Get-Traces) -join ' '
  if ($there -ne $expected) { Fail "$when there should be: $expected; there is: $there" }
}

function Wait-Until($what, $look) {
  $until = (Get-Date).AddSeconds(30)
  while (-not (& $look)) {
    if ((Get-Date) -gt $until) { Fail "waited 30 s for this: $what" }
    Start-Sleep 1
  }
}

function Set-Autostart($folder) {
  Set-ItemProperty $run $id "`"$folder\bloodlust.exe`" --background"
  if (-not (Test-Path $approved)) { New-Item -Force $approved | Out-Null }
  Set-ItemProperty $approved $id ([byte[]](2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0)) -Type Binary
}

$user = Join-Path $env:LOCALAPPDATA 'BloodLust'
$portable = "$work\portable"
# A login in a link is a password for the keyring. Nothing has to answer there.
$link = 'http://me:secret@127.0.0.1:9/night.bin --quiet --later'
$setup = (Get-Item "$Dist\BloodLust_*_x64-setup.exe").FullName

Write-Output '== setup'
Invoke-And-Wait $setup '/S'
Test-Bundled-Media $user
Test-App $user
Test-App $user 'window'
Test-Words "$user\bloodlust.exe"
Test-Icon "$user\bloodlust.exe"
$entry = Get-ItemProperty $listed
if ("BloodLust_$($entry.DisplayVersion)_x64-setup.exe" -ne (Split-Path $setup -Leaf)) { Fail "Windows lists version $($entry.DisplayVersion)" }

Write-Output '== log off, in the middle of a download'
python "$PSScriptRoot\..\leave.py" "$user\bloodlust.exe"
if ($LASTEXITCODE -ne 0) { Fail 'the app does not end as it should' }

Write-Output '== portable'
Expand-Archive (Get-Item "$Dist\BloodLust_*_x64-portable.zip").FullName $portable
Test-Bundled-Media $portable
Test-App $portable
$app = Start-Process "$portable\bloodlust.exe" '--background' -PassThru
Start-Sleep 5
if ($app.HasExited) { Fail 'the portable app stopped by itself' }
if (-not (Test-Path "$portable\data\settings.json")) { Fail 'the portable app keeps its settings elsewhere' }
Invoke-And-Wait "$portable\bloodlust.exe" $link
Wait-Until 'the password of the portable app' { Test-Password '26:BloodLust-' }

Write-Output '== setup, while the app runs, and the portable one too'
Start-Process "$user\bloodlust.exe" $link
Wait-Until 'the list' { (Get-Traces) -contains 'list' }
Wait-Until 'the password' { (Get-Traces) -contains 'password' }
if (-not (Get-Running $user)) { Fail 'the app stopped by itself' }
Invoke-And-Wait $setup '/S'
if ((Get-Running $user) -or (Get-Running $user 'bloodlust-core')) { Fail 'the old app still runs' }
if ($app.HasExited -or -not (Get-Running $portable 'bloodlust-core')) { Fail 'the setup ended the portable app' }
Test-App $user

Write-Output '== uninstall, and keep the list'
Set-Autostart $user
Test-App $user 'window'
if (-not (Select-String 'start with the system is on' "$work\out.txt" -Quiet)) { Fail 'the app knows its autostart by another name' }
Test-Traces 'before' 'list password autostart approval name scheme entry shortcut'
# The uninstaller copies itself elsewhere and returns at once, unless told where it is.
Invoke-And-Wait "$user\uninstall.exe" "/S _?=$user"
if (Test-Path "$user\bloodlust.exe") { Fail 'the app is still there' }
if (Test-Path "$user\ffmpeg.exe") { Fail 'ffmpeg.exe was left behind' }
Test-Traces 'without the app' 'list password'

Write-Output '== uninstall, and delete the list'
Invoke-And-Wait $setup '/S'
Invoke-And-Wait "$user\uninstall.exe" "/S /ALL _?=$user"
Test-Traces 'without everything' ''
if (Test-Path $data) { Fail "left in $data`: $(Get-ChildItem -Force -Name $data)" }
if (-not (Test-Password '26:BloodLust-')) { Fail 'the password of the portable app is gone' }

Write-Output '== uninstall, beside what belongs to others'
Invoke-And-Wait $setup '/S'
New-Item -Force -ItemType Directory "$data\films" | Out-Null
Set-Content "$data\films\night.mkv", "$data\lock.zip", "$data\settings.json" 'x'
Set-Autostart $portable
Invoke-And-Wait "$user\uninstall.exe" "/S /ALL _?=$user"
Test-Traces 'beside a portable one' 'autostart approval'
$left = (Get-ChildItem -Recurse -File -Name $data | Sort-Object) -join ' '
if ($left -ne 'films\night.mkv lock.zip') { Fail "of the downloads there is: $left" }
if ($app.HasExited) { Fail 'the uninstaller ended the portable app' }
Remove-ItemProperty $run, $approved $id
Remove-Item -Recurse -Force $data

$app.Kill()
$app.WaitForExit()
[regex]::Matches((cmdkey /list | Out-String), 'rune:acct:26:BloodLust-\S+') | ForEach-Object { cmdkey "/delete:$_" } | Out-Null
Remove-Item -Recurse -Force $work
Write-Output 'all passed'