$ErrorActionPreference = "Stop"
$windows = Split-Path -Parent $PSScriptRoot
. (Join-Path $windows "gpui-layout.ps1")
. (Join-Path $windows "inno-compiler.ps1")

$folder = Join-Path $env:LOCALAPPDATA "Programs\Ardia"
$staging = Join-Path $folder "Ardia.update"
$entry = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\{47A92F18-32B0-4548-A1EF-72C217FE1836}_is1"
if ((Test-Path -LiteralPath $folder) -or (Test-Path -LiteralPath $entry)) { throw "Ardia is already installed for this user" }

$scratch = Join-Path ([System.IO.Path]::GetTempPath()) ("ardia-swap-" + [guid]::NewGuid().ToString("N"))
New-Item -ItemType Directory -Force -Path $scratch | Out-Null

function Invoke-Compiler([string[]]$arguments) {
  & $iscc @arguments
  if ($LASTEXITCODE -ne 0) { throw "ISCC exited with $LASTEXITCODE" }
}

function New-Setup([string]$name, [string[]]$files, [string]$script, [string[]]$extra = @()) {
  $source = Join-Path $scratch "source-$name"
  foreach ($file in $files) {
    $path = Join-Path $source $file
    New-Item -ItemType Directory -Force -Path (Split-Path -Parent $path) | Out-Null
    [System.IO.File]::WriteAllText($path, "$(if ($name -eq "old") { "old" } else { "new" }) $file")
  }
  Copy-Item -LiteralPath $program -Destination (Join-Path $source "Ardia.exe")
  $uninstall = Join-Path $scratch "uninstall-$name.iss"
  Write-UninstallList $source $uninstall
  $manifest = Join-Path $scratch "manifest-$name.txt"
  Write-GpuiManifest $source $manifest
  $retired = Join-Path $scratch "retired-shell.txt"
  Write-RetiredLegacyList $retired
  $kept = Join-Path $scratch "kept-files.txt"
  Write-KeptFileList $kept
  $variant = Join-Path $scratch "$name.iss"
  [System.IO.File]::WriteAllText($variant, $script)
  Invoke-Compiler (@("/Q", "/DSource=$source", "/DOut=$scratch", "/DCpu=$name", "/DAllowed=x64compatible", "/DVersion=$(if ($name -eq "old") { 1 } else { 2 })", "/DIcon=$(Join-Path $windows "engine\inputs\Ardia.ico")", "/DShellManifest=$manifest", "/DUninstallList=$uninstall", "/DRetiredList=$retired", "/DKeptList=$kept", "/DCompressionLevel=none", "/DSolidCompressionMode=no", "/DNoLzmaThreads") + $extra + $variant)
  return Join-Path $scratch "Ardia-Setup-$name.exe"
}

function Invoke-Setup([string]$setup, [string[]]$extra = @("/NOCLOSEAPPLICATIONS")) {
  $script:log = Join-Path $scratch "$([guid]::NewGuid().ToString('N')).log"
  $run = Start-Process -FilePath $setup -ArgumentList (@("/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART", "/LOG=`"$log`"") + $extra) -Wait -PassThru
  return $run.ExitCode
}

function Get-Said {
  return @(Get-Content -LiteralPath $log | Where-Object { $_ -match "Update: |Abort|Rolling back|xception|error|Installation process|exit code" } | Select-Object -Last 15) -join "`n"
}

function Get-Installed {
  $all = @{}
  if (Test-Path -LiteralPath $folder) {
    Get-ChildItem -LiteralPath $folder -Recurse -File -Force | Where-Object { $_.Name -notlike "unins*" -and $_.Name -notlike "is-*.tmp" -and $_.Name -ne "reopened.txt" } | ForEach-Object {
      $all[$_.FullName.Substring($folder.Length + 1)] = (Get-FileHash -LiteralPath $_.FullName).Hash
    }
  }
  return $all
}

function Assert-Same([hashtable]$expected, [string]$what) {
  $found = Get-Installed
  $wrong = @(@($expected.Keys) + @($found.Keys) | Sort-Object -Unique | Where-Object { $expected[$_] -ne $found[$_] })
  if ($wrong.Count) { throw "$what`: these files differ: $($wrong -join ', ')`n$(Get-Said)" }
}

function Assert-Equal($found, $expected, [string]$what) {
  if ($found -ne $expected) { throw "$what is '$found', expected '$expected'`n$(Get-Said)" }
}

function Start-Holder([string]$name, [string]$starts, [int]$seconds) {
  $path = Join-Path $folder $name
  $code = @"
`$until = (Get-Date).AddSeconds(60)
while ((Get-Date) -lt `$until) {
  try {
    if ('$starts' -eq 'new' -and -not [IO.File]::ReadAllText('$path').StartsWith('new')) { continue }
    `$held = [IO.File]::Open('$path', 'Open', 'Read', 'Read')
    [IO.File]::WriteAllText('$scratch\holding.txt', 'yes')
    while ('$starts' -eq 'swap' -and -not (Test-Path -LiteralPath '$staging\swap.txt') -and (Get-Date) -lt `$until) { Start-Sleep -Milliseconds 20 }
    Start-Sleep -Seconds $seconds
    `$held.Dispose()
    exit 0
  } catch { }
}
exit 1
"@
  $process = Start-Process -FilePath (Get-Process -Id $PID).Path -ArgumentList "-NoProfile", "-EncodedCommand", ([Convert]::ToBase64String([Text.Encoding]::Unicode.GetBytes($code))) -PassThru
  $null = $process.Handle
  return $process
}

function Remove-Install {
  $uninstaller = Join-Path $folder "unins000.exe"
  if (Test-Path -LiteralPath $uninstaller) { Start-Process -FilePath $uninstaller -ArgumentList "/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART" -Wait }
  $deadline = (Get-Date).AddSeconds(20)
  while ((Test-Path -LiteralPath $folder) -and (Get-Date) -lt $deadline) { Start-Sleep -Milliseconds 100 }
}

function Reset-ToOld {
  Remove-Item -LiteralPath (Join-Path $folder "reopened.txt") -ErrorAction SilentlyContinue
  Remove-Install
  Remove-Item -LiteralPath $folder -Recurse -Force -ErrorAction SilentlyContinue
  Assert-Equal (Invoke-Setup $old) 0 "the old version's exit code"
  Assert-Same $was "the old version"
}

try {
  $iscc = Find-InnoCompiler (Get-InnoCandidates (Join-Path $scratch "inno")) { param($candidate) Test-InnoCompiler $candidate $scratch }
  if (-not $iscc) { throw "no Inno Setup 6.3 or later was found" }
  $probe = Join-Path $scratch "probe.iss"
  [System.IO.File]::WriteAllText($probe, @"
[Setup]
AppName=Ardia reopen probe
AppVersion=1
DefaultDirName={tmp}
PrivilegesRequired=lowest
OutputDir=.
OutputBaseFilename=probe
[Code]
function InitializeSetup: Boolean;
begin
  SaveStringToFile(ExpandConstant('{src}\reopened.txt'), 'yes', False);
  Result := False;
end;
"@)
  Invoke-Compiler "/Q", $probe
  $program = Join-Path $scratch "probe.exe"

  $script = [System.IO.File]::ReadAllText((Join-Path $PSScriptRoot "Ardia.iss"))
  $before = "ArdiaApp.dll", "chrome.dll", "chrome_elf.dll", "Ardia.build.json", "resources.pak", "locales\en-US.pak", "Resources\gone.txt"
  $after = "ArdiaApp.dll", "chrome.dll", "chrome_elf.dll", "Ardia.build.json", "resources.pak", "locales\en-US.pak", "locales\added.pak", "fresh\deep\added.txt"
  $old = New-Setup "old" $before $script
  $new = New-Setup "new" $after $script
  $needy = New-Setup "needy" $after $script "/DNeededMB=999999999"
  $step = "        Replaced := Replaced + 1"
  if ($script.Split($step).Count -ne 2) { throw "Ardia.iss doesn't count the replaced files exactly once" }
  $dies = $script.Replace($step, "      begin`r`n$step;`r`n        if Replaced = 3 then ExitProcess(9);`r`n      end").Replace("function RelaunchAsked: Boolean;", "procedure ExitProcess(Code: Cardinal);`r`n  external 'ExitProcess@kernel32.dll stdcall';`r`n`r`nfunction RelaunchAsked: Boolean;")
  $killed = New-Setup "killed" $after $dies

  $back = "IntToStr(I), 30) then Continue;"
  if ($script.Split($back).Count -ne 2) { throw "Ardia.iss doesn't put the old files back exactly once" }
  $killedBack = New-Setup "killed-back" $after ($script.Replace($back, "IntToStr(I), 30) then begin if Names[I] = 'chrome.dll' then ExitProcess(9); Continue; end;").Replace("function RelaunchAsked: Boolean;", "procedure ExitProcess(Code: Cardinal);`r`n  external 'ExitProcess@kernel32.dll stdcall';`r`n`r`nfunction RelaunchAsked: Boolean;"))

  Assert-Equal (Invoke-Setup $needy) 7 "a first install without enough space"
  $said = [System.IO.File]::ReadAllText($log)
  if (-not $said.Contains("free disk space to install, but only") -or $said.Contains("current version") -or (Get-Installed).Count) { throw "a first install without enough space says or leaves the wrong thing" }

  Assert-Equal (Invoke-Setup $new) 0 "a first install's exit code"
  $wanted = Get-Installed
  if (-not $wanted["fresh\deep\added.txt"] -or (Test-Path -LiteralPath $staging)) { throw "a first install isn't complete or leaves $staging" }
  Remove-Install
  if (Test-Path -LiteralPath $folder) { throw "uninstalling a first install leaves $((Get-Installed).Keys -join ', ')" }

  Assert-Equal (Invoke-Setup $old) 0 "the old version's exit code"
  $was = Get-Installed
  Assert-Equal (Invoke-Setup $new) 0 "an update's exit code"
  Assert-Same $wanted "an update"
  Assert-Equal (Get-ItemPropertyValue -LiteralPath $entry -Name DisplayVersion) "2" "the registered version after an update"
  Remove-Install
  if (Test-Path -LiteralPath $folder) { throw "uninstalling after an update leaves $((Get-Installed).Keys -join ', ')" }
  Write-Host "swap: a first install and an update are complete, and uninstalling leaves nothing"

  Reset-ToOld
  Assert-Equal (Invoke-Setup $needy "/NOCLOSEAPPLICATIONS", "/relaunch=1") 7 "a silent update without enough space"
  Assert-Equal ([System.IO.File]::ReadAllText("$needy.blocked")) "-1" "the note for the next start"
  Assert-Same $was "a silent update without enough space"
  $reopened = Join-Path $folder "reopened.txt"
  $deadline = (Get-Date).AddSeconds(30)
  while (-not (Test-Path -LiteralPath $reopened) -and (Get-Date) -lt $deadline) { Start-Sleep -Milliseconds 100 }
  if (-not (Test-Path -LiteralPath $reopened)) { throw "Ardia doesn't open again after a silent update without enough space" }
  Write-Host "swap: a silent update without enough space changes nothing, leaves a note and opens Ardia again"

  $pending = { (Get-ItemProperty -LiteralPath "HKLM:\SYSTEM\CurrentControlSet\Control\Session Manager" -ErrorAction SilentlyContinue).PendingFileRenameOperations -match [regex]::Escape($folder) }
  foreach ($name in "ArdiaApp.dll", "chrome.dll", "resources.pak", "locales\en-US.pak", "Ardia.build.json") {
    $held = [System.IO.File]::Open((Join-Path $folder $name), "Open", "Read", "Read")
    try { $code = Invoke-Setup $new } finally { $held.Dispose() }
    if ($code -eq 0) { throw "an update reports success although $name was in use`n$(Get-Said)" }
    Assert-Same $was "an update while $name is in use"
    Assert-Equal (Get-ItemPropertyValue -LiteralPath $entry -Name DisplayVersion) "1" "the registered version after an update while $name is in use"
    if (& $pending) { throw "an update while $name is in use left a replacement for the next restart" }
    Write-Host "swap: while $name is in use, the update ends with $code and every old file stays"
  }

  Assert-Equal (Invoke-Setup $killed) 9 "the killed setup's exit code"
  $mixed = Get-Installed
  if ($mixed["chrome.dll"] -ne $wanted["chrome.dll"] -or $mixed["Ardia.build.json"] -ne $was["Ardia.build.json"]) { throw "the setup wasn't killed in the middle of the swap" }
  Assert-Equal (Invoke-Setup $needy) 7 "a setup without enough space"
  if (-not [System.IO.File]::ReadAllText($log).Contains("Your current version of Ardia is untouched")) { throw "an update without enough space doesn't say that the old version is untouched" }
  Assert-Same $was "a setup that can't install after a killed one"
  $null = Invoke-Setup $killed
  Assert-Equal (Invoke-Setup $new) 0 "the update after a killed one"
  Assert-Same $wanted "the update after a killed one"
  Reset-ToOld
  $null = Invoke-Setup $killed
  [System.IO.File]::WriteAllText((Join-Path $staging "swap.txt"), "..\outside.txt`r`nchrome.dll`r`n")
  Assert-Equal (Invoke-Setup $new) 0 "the update after a damaged list"
  Remove-Item -LiteralPath (Join-Path $folder "Resources\gone.txt") -ErrorAction SilentlyContinue
  Assert-Same $wanted "the update after a damaged list"
  Reset-ToOld
  foreach ($name in "ArdiaApp.dll", "chrome.dll", "resources.pak") {
    Remove-Item -LiteralPath (Join-Path $scratch "holding.txt") -ErrorAction SilentlyContinue
    $holder = Start-Holder $name "swap" 2
    $deadline = (Get-Date).AddSeconds(30)
    while (-not (Test-Path -LiteralPath (Join-Path $scratch "holding.txt")) -and (Get-Date) -lt $deadline) { Start-Sleep -Milliseconds 50 }
    Assert-Equal (Invoke-Setup $new) 0 "an update while $name is held for 2 seconds"
    Assert-Same $wanted "an update while $name is held for 2 seconds"
    if (-not (Get-Said).Contains("$name was in use for a moment")) { throw "the update didn't wait for $name" }
    $holder.WaitForExit()
    Assert-Equal $holder.ExitCode 0 "the program that holds $name"
    Reset-ToOld
  }
  Write-Host "swap: a file held for 2 seconds only delays the update"

  $held = [System.IO.File]::Open((Join-Path $folder "resources.pak"), "Open", "Read", "Read")
  $holder = Start-Holder "ArdiaApp.dll" "new" 10
  try { $code = Invoke-Setup $new } finally { $held.Dispose() }
  Assert-Equal $code 5 "an update that has to go back while ArdiaApp.dll is held"
  Assert-Same $was "an update that has to go back while ArdiaApp.dll is held"
  $holder.WaitForExit()

  $held = [System.IO.File]::Open((Join-Path $folder "resources.pak"), "Open", "Read", "Read")
  try { $code = Invoke-Setup $killedBack } finally { $held.Dispose() }
  Assert-Equal $code 9 "a setup killed on the way back"
  if ((Get-Installed)["ArdiaApp.dll"] -ne $wanted["ArdiaApp.dll"] -or (Get-Installed)["chrome.dll"] -ne $was["chrome.dll"]) { throw "the setup wasn't killed on the way back" }
  Assert-Equal (Invoke-Setup $needy) 7 "a setup that can't install after one killed on the way back"
  Assert-Same $was "a setup that can't install after one killed on the way back"
  Write-Host "swap: a way back that is blocked waits, and one that is killed is finished by the next setup"
  Write-Host "swap: after a setup killed halfway, the next one brings the old version back or finishes the new one"
} finally {
  Remove-Install
  Remove-Item -LiteralPath $folder, $scratch -Recurse -Force -ErrorAction SilentlyContinue
}
