# What the steps of CI's display job share: running the helper, and looking at
# the machine without its help.

[Console]::OutputEncoding = [Text.Encoding]::UTF8
$exe = "$env:RUNNER_TEMP\exe\PocketPad.exe"
$folder = "$env:ProgramFiles\PocketPad\display"
$vddKey = 'HKLM:\SOFTWARE\MikeTheTech\VirtualDisplayDriver'
$umdfKey = 'HKLM:\SOFTWARE\Microsoft\Windows NT\CurrentVersion\WUDF\Services\MttVDD'
$script:failed = @()

function Check($what, $ok) {
  if ($ok) { Write-Host "ok: $what" }
  else { Write-Host "::error::$what"; $script:failed += $what }
}

function Finish {
  if ($script:failed) { throw "failed: $($script:failed -join '; ')" }
}

# The window in which Windows asks about the publisher, or nothing if none came
# within the seconds.
function Find-Prompt($seconds) {
  Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes
  $element = [System.Windows.Automation.AutomationElement]
  $title = [System.Windows.Automation.PropertyCondition]::new($element::NameProperty, 'Windows Security')
  $until = (Get-Date).AddSeconds($seconds)
  do {
    $window = $element::RootElement.FindFirst([System.Windows.Automation.TreeScope]::Children, $title)
    if ($window) { return $window }
    Start-Sleep -Seconds 1
  } while ((Get-Date) -lt $until)
}

# Stands in for a person who says no when Windows asks about the publisher, on
# this disposable machine. It only ever refuses, by the button or by closing the
# prompt: nothing here, and nothing in PocketPad, can accept it.
function Press-Refusal {
  $window = Find-Prompt 90
  if (-not $window) { return $false }
  Add-Type -Namespace Trial -Name Prompt -MemberDefinition @'
[System.Runtime.InteropServices.DllImport("user32.dll")]
public static extern bool PostMessageW(System.IntPtr window, uint message, System.IntPtr w, System.IntPtr l);
'@
  $scope = [System.Windows.Automation.TreeScope]
  # What the prompt draws may come a moment after the window does.
  Start-Sleep -Seconds 3
  $inside = @($window.FindAll($scope::Descendants, [System.Windows.Automation.Condition]::TrueCondition))
  $inside | ForEach-Object {
    $now = $_.Current
    Write-Host "  in the prompt: $($now.ControlType.ProgrammaticName) '$($now.Name)' $($now.ClassName) $($now.NativeWindowHandle)"
  }
  foreach ($no in $inside | Where-Object { $_.Current.Name -match '^\W*Don.t\W+Install$' }) {
    $pattern = $null
    if ($no.TryGetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern, [ref] $pattern)) {
      $pattern.Invoke()
      Write-Host "pressed '$($no.Current.Name)'"
      return $true
    }
    if ($no.Current.NativeWindowHandle) {
      # BM_CLICK
      $null = [Trial.Prompt]::PostMessageW([IntPtr] $no.Current.NativeWindowHandle, 0xF5, [IntPtr]::Zero, [IntPtr]::Zero)
      Write-Host "clicked '$($no.Current.Name)'"
      return $true
    }
  }
  # WM_CLOSE, which the prompt takes as no.
  $null = [Trial.Prompt]::PostMessageW([IntPtr] $window.Current.NativeWindowHandle, 0x10, [IntPtr]::Zero, [IntPtr]::Zero)
  Write-Host 'closed the prompt'
  $true
}

# The exe has no console, so it is waited for and its errors go to a file.
function Helper($flag, $expected, [switch] $RefusePrompt) {
  Write-Host "===== PocketPad.exe $flag ====="
  $errors = "$env:RUNNER_TEMP\helper.txt"
  $process = Start-Process $exe $flag -PassThru -RedirectStandardError $errors
  # Without the handle there is no exit code to read later.
  $null = $process.Handle
  if ($RefusePrompt) { Check 'Windows asked about the publisher' (Press-Refusal) }
  if (-not $process.WaitForExit(120000)) {
    Write-Host 'Still running after 120 s. Windows with a title now:'
    Get-Process | Where-Object MainWindowTitle |
      ForEach-Object { Write-Host "  $($_.ProcessName): $($_.MainWindowTitle)" }
    $process.Kill()
    $process.WaitForExit()
  }
  Get-Content -Encoding utf8 $errors | Write-Host
  Check "$flag ends with $expected (it ended with $($process.ExitCode))" ($process.ExitCode -eq $expected)
}

# One of the ignored tests, which has to have run and passed.
function Own-Test($name) {
  $text = & $env:DISPLAY_TEST "display::windows::$name" --exact --ignored --nocapture 2>&1 | Out-String
  Write-Host $text
  Check $name ($LASTEXITCODE -eq 0 -and $text -match 'result: ok\. 1 passed')
}

# One of the ignored tests, run by a program that is no administrator, as the app
# is. Gives what it printed.
function Run-Without-Administrator($name) {
  $out = "$env:RUNNER_TEMP\restricted.txt"
  $script = "$env:RUNNER_TEMP\restricted.cmd"
  Remove-Item $out -ErrorAction SilentlyContinue
  @(
    '@echo off'
    'set POCKETPAD_CI_DISPLAY=1'
    "whoami /groups | findstr /c:`"S-1-5-32-544`" > `"$out`""
    "`"$env:DISPLAY_TEST`" display::windows::$name --exact --ignored --nocapture >> `"$out`" 2>&1"
    "echo ended >> `"$out`""
  ) | Set-Content -Encoding ascii $script
  # 0x20000 is the basic user level: the Administrators group only denies.
  $null = runas /trustlevel:0x20000 "cmd.exe /c $script"
  $until = (Get-Date).AddSeconds(120)
  do { Start-Sleep -Seconds 1 }
  until ((Get-Content $out -ErrorAction SilentlyContinue) -match '^ended' -or (Get-Date) -gt $until)
  $text = @(Get-Content -Encoding utf8 $out -ErrorAction SilentlyContinue)
  $text | Write-Host
  Check "$name ran without the administrator group" ([bool] ($text -match 'deny only'))
  $text
}

# What the app reads of the driver and the screens, one line each.
function Screens($when) {
  $text = & $env:DISPLAY_TEST 'display::windows::config::tests::what_is_there' --exact --ignored --nocapture | Out-String
  $lines = @($text -split "`r?`n" | Where-Object { $_ -match '^(driver:|owner |virtual )' })
  Write-Host "--- $when ---"
  $lines | ForEach-Object { Write-Host $_ }
  if (-not ($lines -match '^owner ')) { Check "screens can be read $when" $false }
  $lines
}

function Same-Screens($when, $before, $after) {
  $owners = { param($lines) ($lines -match '^owner ') -join "`n" }
  Check "the other screens are as they were $when" ((& $owners $before) -eq (& $owners $after))
}

# Devices with the driver's id, present or not.
function Devices {
  @(Get-ChildItem HKLM:\SYSTEM\CurrentControlSet\Enum\ROOT -ErrorAction SilentlyContinue |
      Get-ChildItem -ErrorAction SilentlyContinue |
      Where-Object { (Get-ItemProperty $_.PSPath -ErrorAction SilentlyContinue).HardwareID -contains 'Root\MttVDD' }).Count
}

# The copies of the INF that Windows keeps.
function Packages {
  $ours = (Get-FileHash src-tauri/driver/MttVDD.inf).Hash
  @(Get-ChildItem "$env:SystemRoot\INF\oem*.inf" | Where-Object { (Get-FileHash $_.FullName).Hash -eq $ours }).Count
}

function State {
  $files = Get-ChildItem $folder -ErrorAction SilentlyContinue |
    ForEach-Object { "$($_.Name) $((Get-FileHash $_.FullName).Hash) $($_.LastWriteTimeUtc.Ticks)" }
  "devices $(Devices), packages $(Packages), VDDPATH $((Get-ItemProperty $vddKey -ErrorAction SilentlyContinue).VDDPATH)`n$($files -join "`n")"
}

function Expect-Nothing($when) {
  Check "no device $when" ((Devices) -eq 0)
  Check "no driver package $when" ((Packages) -eq 0)
  Check "no VDDPATH and no key of the driver $when" (-not (Test-Path HKLM:\SOFTWARE\MikeTheTech))
  Check "no WUDF key $when" (-not (Test-Path $umdfKey))
  Check "no folder $when" (-not (Test-Path "$env:ProgramFiles\PocketPad"))
  Write-Host "System32\drivers\UMDF\MttVDD.dll $($when): $(Test-Path "$env:SystemRoot\System32\drivers\UMDF\MttVDD.dll")"
}
