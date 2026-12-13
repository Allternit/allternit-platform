# Windows device host smoke (native-mac step 17, CONTRACT-device-mac-2026-12-11).
# Runs AllternitDeviceHost.exe the way Desktop does (no Desktop, no identity package):
#   1. `--describe` prints the contract section 1 envelope: platform "windows", serial win:<uuid>.
#   2. `--serve` listens on \\.\pipe\allternit-device-<SID>-<key> (named in device-host.json);
#      over the pipe, newline JSON: device.describe answers with the same serial,
#      device.reminders.list answers unknown_method (Windows has no Reminders),
#      device.calendar.list with every switch off answers device_access_off,
#      a call with no principal answers permission_denied.
# Usage: windows-device-host-smoke.ps1 -Exe <path to AllternitDeviceHost.exe>
param([Parameter(Mandatory = $true)][string]$Exe)
$ErrorActionPreference = 'Stop'
function Fail($m) { Write-Host "FAIL: $m"; exit 1 }

# A fresh state file, so the switches start off.
$state = Join-Path $env:LOCALAPPDATA 'Allternit\device-host.json'
Remove-Item $state -ErrorAction SilentlyContinue

# WinExe: run through Start-Process so the shell waits for it and captures stdout.
$out = Join-Path $env:RUNNER_TEMP 'device-host-describe.json'
$p = Start-Process -FilePath $Exe -ArgumentList '--describe' -NoNewWindow -Wait -PassThru -RedirectStandardOutput $out
if ($p.ExitCode -ne 0) { Fail "--describe exited $($p.ExitCode)" }
$d = Get-Content $out -Raw | ConvertFrom-Json
Write-Host "describe: $($d | ConvertTo-Json -Depth 6 -Compress)"
if (-not $d.ok) { Fail 'describe ok is not true' }
if ($d.detail.platform -ne 'windows') { Fail "platform is $($d.detail.platform)" }
if ($d.detail.serial -notmatch '^win:[0-9a-f-]{36}$') { Fail "serial is $($d.detail.serial)" }
foreach ($c in 'calendar', 'contacts', 'location') {
  if ($null -eq $d.detail.capabilities.$c) { Fail "no capabilities.$c" }
}

$host_ = Start-Process -FilePath $Exe -ArgumentList '--serve' -PassThru
try {
  $pipe = $null
  for ($i = 0; $i -lt 50 -and -not $pipe; $i++) {
    Start-Sleep -Milliseconds 200
    if (Test-Path $state) { $pipe = (Get-Content $state -Raw | ConvertFrom-Json).pipe }
  }
  if (-not $pipe) { Fail 'device-host.json has no pipe' }
  $name = $pipe -replace '^\\\\\.\\pipe\\', ''
  Write-Host "pipe: $pipe"
  $client = New-Object System.IO.Pipes.NamedPipeClientStream('.', $name, [System.IO.Pipes.PipeDirection]::InOut)
  $client.Connect(10000)
  $w = New-Object System.IO.StreamWriter($client); $w.AutoFlush = $true; $w.NewLine = "`n"
  $r = New-Object System.IO.StreamReader($client)
  function Call($id, $method, $params) {
    $w.WriteLine((@{ id = $id; method = $method; params = $params } | ConvertTo-Json -Compress -Depth 5))
    $reply = $r.ReadLine() | ConvertFrom-Json
    if ($reply.id -ne $id) { Fail "reply id $($reply.id) for request $id" }
    Write-Host "$method -> $($reply | ConvertTo-Json -Depth 6 -Compress)"
    return $reply
  }
  $a = Call 1 'device.describe' @{}
  if ($a.result.detail.serial -ne $d.detail.serial) { Fail 'pipe describe serial differs from --describe' }
  $b = Call 2 'device.reminders.list' @{ principal = 'runtime:desktop' }
  if ($b.error.code -ne 'unknown_method') { Fail "reminders: $($b.error.code)" }
  $c = Call 3 'device.calendar.list' @{ principal = 'runtime:desktop'; from = '2026-12-13T00:00:00Z'; to = '2026-12-14T00:00:00Z' }
  if ($c.error.code -ne 'device_access_off') { Fail "calendar with the switch off: $($c.error.code)" }
  $e = Call 4 'device.location.get' @{}
  if ($e.error.code -ne 'permission_denied') { Fail "no principal: $($e.error.code)" }
  $client.Dispose()
  Write-Host 'PASS: device host describe + pipe'
} finally {
  Stop-Process -Id $host_.Id -Force -ErrorAction SilentlyContinue
}
