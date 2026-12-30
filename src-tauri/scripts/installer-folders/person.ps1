# What Setup and the uninstaller of Kition do for the account this runs as (accounts.ps1). It presses
# their buttons as a person does.
param([string]$Kind, [string]$Shared, [string]$Log)
$ErrorActionPreference = 'Stop'

. "$PSScriptRoot\screen.ps1"

function Say($text) { Add-Content $Log $text }
function Holds($what, $is) {
  if (-not $is) { throw "it does not hold: $what" }
  Say "  $what"
}
function Wait-For($what, [scriptblock]$is, $seconds = 60) {
  $until = (Get-Date).AddSeconds($seconds)
  while (-not (& $is)) {
    if ((Get-Date) -gt $until) {
      $seen = foreach ($window in [Screen]::Pages(), [Screen]::Message()) { if ($window -ne [IntPtr]::Zero) { [Screen]::Words($window) } }
      throw "not in $seconds seconds: $what. On the screen: $($seen -join ' || ')"
    }
    Start-Sleep -Milliseconds 100
  }
}

$entry = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\Kition'
$desktop = "$([Environment]::GetFolderPath('Desktop'))\Kition.lnk"
$own = "$([Environment]::GetFolderPath('LocalApplicationData'))\Kition"
$older = "$Shared\kition-older.exe"
$newer = "$Shared\kition-newer.exe"

function Version { if (Test-Path $entry) { (Get-ItemProperty $entry).DisplayVersion } else { '' } }
function Running { @(Get-Process | Where-Object { $_.Name -like 'kition-*er' -or $_.Name -like 'Un_*' -or $_.Name -in 'Un', 'uninstall' }).Count }
function Opened { @(Get-ChildItem "$Shared\opened" -File) }
function Forget-Opened { Opened | Remove-Item -Force }
function Installed($folder, $version) {
  Holds "Kition $version is in $folder" ((Test-Path "$folder\Kition.exe") -and (Test-Path "$folder\uninstall.exe") -and (Version) -eq $version)
  Holds 'the entry of this account names the folder' ((Get-ItemProperty $entry).InstallLocation -eq "`"$folder`"")
  Holds 'no trace of the look at the folder is left' (-not (Get-ChildItem $folder, (Split-Path $folder) -Force -Filter '.kition-setup-*'))
}
# Nothing of an installation is gone.
function Whole($folder, $version) {
  Installed $folder $version
  Holds 'the shortcut and the choice in Explorer are there' ((Test-Path $desktop) -and (Test-Path 'HKCU:\Software\Classes\Kition.Document'))
}
# The uninstaller goes on as a copy of itself, so it is not done when the one that was started ends.
function Gone($folder) {
  Wait-For "nothing is left in $folder" { -not (Test-Path "$folder\Kition.exe") -and -not (Test-Path "$folder\uninstall.exe") }.GetNewClosure()
  Wait-For 'nor of its entries' { -not (Test-Path $entry) -and -not (Test-Path $desktop) -and -not (Test-Path 'HKCU:\Software\Classes\Kition.Document') }
  Wait-For 'the uninstaller has ended' { (Running) -eq 0 }
  Say "  nothing is left in $folder, nor of its entries"
}
# Runs it without a window or a question, and answers what it ended with.
function Ends($program, $arguments) {
  $ran = Start-Process $program -ArgumentList $arguments -PassThru
  $null = $ran.Handle
  if (-not $ran.WaitForExit(60000)) { throw "$program $arguments did not end in a minute" }
  $ran.ExitCode
}
# Presses the button that goes on, page after page, until it holds. A page is there before it hears the
# button, so one that stays is pressed again.
function Go-On-Until($what, [scriptblock]$is) {
  $script:pressed = [IntPtr]::Zero
  $script:again = Get-Date
  Wait-For $what {
    if (& $is) { return $true }
    $page = [Screen]::Page()
    $new = $page -ne $script:pressed -or (Get-Date) -gt $script:again
    if ($new -and $page -ne [IntPtr]::Zero -and [Screen]::Message() -eq [IntPtr]::Zero -and [Screen]::CanGoOn()) {
      $script:pressed = $page
      $script:again = (Get-Date).AddSeconds(3)
      [Screen]::GoOn()
    }
    $false
  }.GetNewClosure()
}
# Opens Setup and goes to the page with the folder, which shows the space Windows adds to parameters; the
# installer leaves it out wherever it uses the folder.
function To-Folder-Page($setup, $folder) {
  $ran = Start-Process $setup -ArgumentList "/D=$folder" -PassThru
  $null = $ran.Handle
  Go-On-Until 'the page with the folder' { [Screen]::Folder().Trim() -eq $folder }.GetNewClosure()
  $ran
}
function Told($words) {
  Wait-For 'the message' { [Screen]::Message() -ne [IntPtr]::Zero }
  $text = [Screen]::Words([Screen]::Message())
  Holds "the person is told: $words" ($text.Contains($words))
  [Screen]::Close([Screen]::Message())
  Wait-For 'the message is gone' { [Screen]::Message() -eq [IntPtr]::Zero }
}

function As-Administrator {
  $guarded = "$env:ProgramFiles\Kition check\Kition"

  Say 'Setup, for a folder of the network'
  net use K: '\\localhost\kition-installer-folders' | Out-Null
  $setup = To-Folder-Page $older 'K:\Kition'
  [Screen]::GoOn()
  Told 'Choose another folder'
  Holds 'nothing was installed' (-not (Test-Path 'K:\Kition') -and -not (Test-Path $entry) -and -not (Test-Path $own))
  $setup.Kill()
  Wait-For 'that Setup ends' { (Running) -eq 0 }
  net use K: /delete | Out-Null

  Say 'Setup, for a folder in Program Files'
  $setup = To-Folder-Page $older $guarded
  [Screen]::GoOn()
  Holds 'the Setup the person opened ends' ($setup.WaitForExit(60000))
  Wait-For 'the one that goes on ends' { (Running) -eq 0 }
  Whole $guarded '1.0.0'
  # Kition opens as the person whose desktop this is, when there is one.
  if ([Screen]::GetShellWindow() -ne [IntPtr]::Zero) { Wait-For 'Kition opens' { (Opened).Count -eq 1 } }

  Say 'without a window, in a folder it may not change'
  Holds 'Setup ends with 2' ((Ends $newer '/S') -eq 2)
  Whole $guarded '1.0.0'
  Holds 'the uninstaller ends with 2' ((Ends "$guarded\uninstall.exe" "/S _?=$guarded") -eq 2)
  Whole $guarded '1.0.0'

  Say 'an update from within Kition'
  Forget-Opened
  $null = Ends $newer '/P /UPDATE /R /ARGS --updated'
  Wait-For 'the update ends' { (Running) -eq 0 }
  Whole $guarded '1.0.1'
  if ([Screen]::GetShellWindow() -ne [IntPtr]::Zero) {
    Wait-For 'Kition opens again' { (Opened).Count -eq 1 }
    Holds 'with what it was opened with' ((Get-Content (Opened)[0].FullName) -eq '--updated')
  }

  Say 'an update of a Kition that was opened with more than one line can take'
  Forget-Opened
  $null = Ends $older "/P /UPDATE /R /ARGS --opened-with $('x' * 900)"
  Wait-For 'the update ends' { (Running) -eq 0 }
  Whole $guarded '1.0.0'
  if ([Screen]::GetShellWindow() -ne [IntPtr]::Zero) { Wait-For 'Kition opens again' { (Opened).Count -eq 1 } }

  Say 'Setup, over the Kition there'
  $ran = Start-Process $older -PassThru
  $null = $ran.Handle
  Go-On-Until 'the Setup the person opened ends' { $ran.HasExited }.GetNewClosure()
  Wait-For 'the one that goes on ends' { (Running) -eq 0 }
  Whole $guarded '1.0.0'

  Say 'Setup, over a Kition that runs'
  $kition = Start-Process "$guarded\Kition.exe" -ArgumentList '--stay' -PassThru
  $null = $kition.Handle
  $ran = Start-Process $newer -PassThru
  $null = $ran.Handle
  Go-On-Until 'the Setup the person opened ends' { $ran.HasExited }.GetNewClosure()
  Wait-For 'the question whether Kition may be closed' { [Screen]::Message() -ne [IntPtr]::Zero }
  Holds 'Kition runs until the person agrees' (-not $kition.HasExited)
  # Windows lets no program without an administrator's rights press the buttons of one with them.
  New-Item -ItemType File "$Shared\agree" | Out-Null
  Wait-For 'the one that goes on ends' { (Running) -eq 0 }
  Holds 'that Kition was ended' ($kition.HasExited)
  Whole $guarded '1.0.1'

  Say 'the uninstaller'
  $null = Ends "$guarded\uninstall.exe" '/P'
  Gone $guarded
}

function As-Person {
  $guarded = "$env:ProgramFiles\Kition check\Kition"

  Say 'Setup, for a folder in Program Files'
  $setup = To-Folder-Page $older $guarded
  [Screen]::GoOn()
  Told 'Choose another folder'
  Holds 'nothing was installed' (-not (Test-Path $guarded) -and -not (Test-Path $entry))
  Holds 'the page with the folder is still there' ([Screen]::Folder().Trim() -eq $guarded)
  [Screen]::Choose($own)
  Go-On-Until 'Setup has ended' { $setup.HasExited }.GetNewClosure()
  Holds 'Setup ends well' ($setup.ExitCode -eq 0)
  Installed $own '1.0.0'
  Wait-For 'Kition opens' { (Opened).Count -eq 1 }

  Say 'an update from within Kition, in a folder it may not change'
  icacls $own /deny "$([Environment]::UserName)`:(OI)(CI)(WD,AD,WEA,WA,DE,DC)" | Out-Null
  Forget-Opened
  $ran = Start-Process $newer -ArgumentList '/P /UPDATE /R /ARGS --updated' -PassThru
  Told 'Kition was left as it is'
  Wait-For 'the update ends' { (Running) -eq 0 }
  Installed $own '1.0.0'
  Wait-For 'Kition opens again' { (Opened).Count -eq 1 }
  Holds 'with what it was opened with' ((Get-Content (Opened)[0].FullName) -eq '--updated')

  Say 'the uninstaller there'
  $null = Start-Process "$own\uninstall.exe" -PassThru
  Told 'Kition was not removed'
  Wait-For 'the uninstaller has ended' { (Running) -eq 0 }
  Installed $own '1.0.0'
  icacls $own /remove:d ([Environment]::UserName) | Out-Null
}

# Kition's own folder: nobody is asked, also while Kition runs.
function In-Own-Folder {
  Say 'in the folder Setup proposes'
  # It proposes the folder Kition was in last.
  Holds 'Setup ends well' ((Ends $older "/P /D=$own") -eq 0)
  Whole $own '1.0.0'
  $kition = Start-Process "$own\Kition.exe" -ArgumentList '--stay' -PassThru
  Holds 'an update ends well while Kition runs' ((Ends $newer '/P /UPDATE') -eq 0)
  Whole $own '1.0.1'
  Holds 'that Kition was ended for it' ($kition.WaitForExit(10000))
  $null = Ends "$own\uninstall.exe" "/S _?=$own"
  Remove-Item "$own\uninstall.exe" -ErrorAction SilentlyContinue
  Gone $own
}

try {
  $groups = whoami /groups | Out-String
  Holds 'this account works without the rights of an administrator' ($groups.Contains('S-1-16-8192'))
  Holds "it is an administrator's: $($Kind -eq 'administrator')" ($groups.Contains('S-1-5-32-544') -eq ($Kind -eq 'administrator'))
  Forget-Opened
  if ($Kind -eq 'administrator') { As-Administrator } else { As-Person }
  In-Own-Folder
  Say 'all of it holds'
} catch {
  Say "$_"
  Say $_.ScriptStackTrace
}
