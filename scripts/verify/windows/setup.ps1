$ErrorActionPreference = 'Stop'
$port = New-Object System.IO.Ports.SerialPort COM1, 115200
$port.Open()
try {
  $here = Split-Path -Parent $MyInvocation.MyCommand.Path
  $kept = 'C:\verify'
  New-Item -Force $kept -ItemType Directory | Out-Null
  Copy-Item "$here\serve.ps1" $kept
  powercfg /change monitor-timeout-ac 0
  powercfg /change standby-timeout-ac 0
  powercfg /h off
  New-NetFirewallRule -DisplayName verify -Direction Inbound -Protocol TCP -LocalPort 2222, 2223 -Action Allow -Profile Any | Out-Null
  $serves = "-NoProfile -ExecutionPolicy Bypass -File $kept\serve.ps1"
  $system = New-ScheduledTaskPrincipal -UserId SYSTEM -RunLevel Highest
  $always = New-ScheduledTaskSettingsSet -ExecutionTimeLimit 0 -AllowStartIfOnBatteries
  Register-ScheduledTask verify -Principal $system -Settings $always -Trigger (New-ScheduledTaskTrigger -AtStartup) -Action (New-ScheduledTaskAction -Execute powershell -Argument "$serves 2223") | Out-Null
  Set-ItemProperty 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run' verify "conhost.exe --headless powershell $serves 2222"
  Set-ItemProperty 'HKCU:\Control Panel\Colors' Background '255 0 255'
  Set-ItemProperty 'HKCU:\Control Panel\Desktop' WallPaper ''
  $port.WriteLine("meh-prepared $((Get-CimInstance Win32_OperatingSystem).Caption) $([Environment]::OSVersion.Version)")
} catch {
  $port.WriteLine("meh-failed $_ $($_.ScriptStackTrace)")
}
$port.Close()
shutdown /s /t 3
