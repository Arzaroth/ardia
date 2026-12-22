$ErrorActionPreference = "Stop"
. (Join-Path (Get-Location) "scripts/windows/gpui-layout.ps1")
$w = Join-Path $env:USERPROFILE "pe"
New-Item -ItemType Directory -Force -Path $w | Out-Null
$ProgressPreference = "SilentlyContinue"
foreach ($one in @(
  @("52", "0.2.52", "10e39aff5b8e2c958050e5c8e152e315780adaae6b9bf2975e6ce5d7f1e47111"),
  @("5", "0.2.53-nightly.5", "5c7e706224a923f2c3697179073b60c5b8d6b8895796f990c1ee59c72dec56cb"),
  @("7", "0.2.53-nightly.7", "932e633bf52f47e7a0767f069c2bbac05b1fe7b29935b55467df0a29e40dd549"))) {
  $setup = Join-Path $w "$($one[0]).exe"
  & curl.exe -fsSL -o $setup "https://github.com/ardia-browser/ardia/releases/download/v$($one[1])/Ardia-$($one[1])-windows-x64-setup.exe"
  if ((Get-FileHash -Algorithm SHA256 -LiteralPath $setup).Hash -ne $one[2].ToUpper()) { throw "wrong checksum for $($one[1])" }
  $folder = Join-Path $w "installed-$($one[0])"
  $run = Start-Process -FilePath $setup -ArgumentList "/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART", "/DIR=$folder" -Wait -PassThru
  Write-Host "installed $($one[1]): $($run.ExitCode), $(Test-Path (Join-Path $folder 'Ardia.exe'))"
  Get-Process | Where-Object { $_.Path -and $_.Path.StartsWith($folder) } | Stop-Process -Force
  Copy-Item -LiteralPath $folder -Destination (Join-Path $w "copy-$($one[0])") -Recurse
  New-GpuiTestCopy (Join-Path $w "copy-$($one[0])") (Join-Path $w $one[0]) | Out-Null
}
Get-CimInstance Win32_Processor | ForEach-Object { Write-Host "$($_.Name), $($_.NumberOfLogicalProcessors) logical" }
