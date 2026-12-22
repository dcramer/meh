param([int]$port)
$utf8 = New-Object Text.UTF8Encoding $false
$listener = New-Object Net.Sockets.TcpListener ([Net.IPAddress]::Any), $port
$listener.Start()

function New-Room {
  $room = [RunspaceFactory]::CreateRunspace()
  $room.ApartmentState = 'STA'
  $room.ThreadOptions = 'ReuseThread'
  $room.Open()
  $room
}

$runs = {
  param($file)
  $ProgressPreference = 'SilentlyContinue'
  $ErrorActionPreference = 'Stop'
  $global:LASTEXITCODE = 0
  $wrong = ''
  $out = try { & $file 2>&1 | Out-String -Width 4096 } catch { $wrong = "$_ $($_.ScriptStackTrace)"; $global:LASTEXITCODE = 1 }
  @{ code = $global:LASTEXITCODE; out = "$out"; wrong = $wrong }
}

$room = New-Room
while ($true) {
  $client = $listener.AcceptTcpClient()
  $script = Join-Path $env:TEMP "$([guid]::NewGuid()).ps1"
  try {
    $stream = $client.GetStream()
    $stream.ReadTimeout = $stream.WriteTimeout = 10000
    $stream.WriteByte(1)
    $reader = New-Object IO.BinaryReader $stream
    $asked = $utf8.GetString($reader.ReadBytes($reader.ReadInt32())) | ConvertFrom-Json
    [IO.File]::WriteAllText($script, $asked.script, (New-Object Text.UTF8Encoding $true))
    $shell = [PowerShell]::Create()
    $shell.Runspace = $room
    $going = $shell.AddScript($runs).AddArgument($script).BeginInvoke()
    if ($going.AsyncWaitHandle.WaitOne($asked.seconds * 1000)) {
      $answer = $shell.EndInvoke($going)[0]
    } else {
      $answer = @{ code = 124; out = ''; wrong = "it took more than $($asked.seconds) seconds" }
      [void]$shell.BeginStop($null, $null)
      $room = New-Room
    }
    $bytes = $utf8.GetBytes(($answer | ConvertTo-Json -Compress))
    $stream.Write($bytes, 0, $bytes.Length)
  } catch {
  } finally {
    Remove-Item $script -ErrorAction SilentlyContinue
    $client.Close()
  }
}
