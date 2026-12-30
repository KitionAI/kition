# Runs person.ps1 as two accounts it makes: an administrator Windows keeps without its rights until the
# person agrees, and a person who is no administrator. Windows agrees here without a question
# (ConsentPromptBehaviorAdmin 0), so what a refusal does is not seen here.
param([string]$Older, [string]$Newer)
$ErrorActionPreference = 'Stop'

$shared = 'C:\Users\Public\kition-installer-folders'
New-Item -ItemType Directory -Force "$shared\opened" | Out-Null
icacls $shared /grant '*S-1-1-0:(OI)(CI)M' | Out-Null
Copy-Item $Older "$shared\kition-older.exe"
Copy-Item $Newer "$shared\kition-newer.exe"
Copy-Item "$PSScriptRoot\person.ps1", "$PSScriptRoot\screen.ps1" $shared
. "$PSScriptRoot\screen.ps1"

$policy = 'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Policies\System'
if ((Get-ItemProperty $policy).EnableLUA -ne 1) { throw 'User Account Control is off: every administrator has its rights already' }
Set-ItemProperty $policy ConsentPromptBehaviorAdmin 0

# A folder of the network that both may see and only an administrator may change.
$away = New-Item -ItemType Directory -Force "$env:ProgramFiles\Kition of the network"
New-SmbShare -Name 'kition-installer-folders' -Path $away.FullName -FullAccess ([System.Security.Principal.SecurityIdentifier]'S-1-1-0').Translate([System.Security.Principal.NTAccount]).Value | Out-Null

$failed = $false
foreach ($kind in 'administrator', 'person') {
  $name = "kition-$kind"
  $password = ConvertTo-SecureString "Kx9!$([guid]::NewGuid().ToString('N'))" -AsPlainText -Force
  New-LocalUser -Name $name -Password $password | Out-Null
  Add-LocalGroupMember -SID 'S-1-5-32-545' -Member $name
  if ($kind -eq 'administrator') { Add-LocalGroupMember -SID 'S-1-5-32-544' -Member $name }
  $account = New-Object System.Management.Automation.PSCredential("$env:COMPUTERNAME\$name", $password)
  $log = "$shared\$kind.log"
  $arguments = "-NoProfile -ExecutionPolicy Bypass -File $shared\person.ps1 -Kind $kind -Shared $shared -Log $log"
  $ran = Start-Process powershell.exe -Credential $account -LoadUserProfile -WorkingDirectory $shared -PassThru -ArgumentList $arguments
  # Meanwhile it agrees for the account to what a Setup with an administrator's rights asks.
  $until = (Get-Date).AddMinutes(5)
  while (-not ($ended = $ran.WaitForExit(200)) -and (Get-Date) -lt $until) {
    if (Test-Path "$shared\agree") {
      [Screen]::Agree([Screen]::Message())
      Remove-Item "$shared\agree"
    }
  }
  Write-Host "--- $kind"
  $lines = if (Test-Path $log) { @(Get-Content $log) } else { @('it left no log') }
  $lines | Write-Host
  if (-not $ended -or $lines[-1] -ne 'all of it holds') { $failed = $true }
}
if ($failed) { exit 1 }
