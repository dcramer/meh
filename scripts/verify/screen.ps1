$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes, System.Windows.Forms
Add-Type -Namespace Win -Name Mouse -MemberDefinition @'
[DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
[DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
[DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern int GetWindowText(IntPtr window, System.Text.StringBuilder text, int most);
[DllImport("dwmapi.dll")] public static extern int DwmGetWindowAttribute(IntPtr window, int what, [Out] int[] says, int size);
[DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
[DllImport("user32.dll")] public static extern void mouse_event(uint does, uint x, uint y, uint data, UIntPtr extra);
'@
[void][Win.Mouse]::SetProcessDPIAware()
$auto = [Windows.Automation.AutomationElement]
$limit = 30
$visibleEdges = 9

function Get-Window {
  $handle = Get-Process meh -ErrorAction SilentlyContinue | ForEach-Object { $_.MainWindowHandle } | Where-Object { $_ -ne [IntPtr]::Zero } | Select-Object -First 1
  if (-not $handle) { return }
  $auto::FromHandle($handle)
}

function Get-Shown {
  $window = Get-Window
  if (-not $window) { return }
  $seen = New-Object Windows.Automation.PropertyCondition $auto::IsOffscreenProperty, $false
  foreach ($one in $window.FindAll('Descendants', $seen)) {
    if ($one.Current.Name) { $one }
  }
}

function Find-Named($name) {
  $start = $name -replace '\*$'
  $found = if ($start -ceq $name) { Get-Shown | Where-Object { $_.Current.Name -ceq $name } }
  else { Get-Shown | Where-Object { $_.Current.Name.StartsWith($start, 'Ordinal') } }
  $found | Select-Object -First 1
}

function Wait-Until($is, $what) {
  $end = (Get-Date).AddSeconds($limit)
  do {
    $trouble = ''
    try {
      $found = & $is
      if ($found) { return $found }
    } catch {
      $trouble = " $_."
    }
    Start-Sleep -Milliseconds 300
  } while ((Get-Date) -lt $end)
  if ($trouble) { throw "$what within $limit seconds.$trouble" }
  $names = (Get-Shown | ForEach-Object { "$($_.Current.ControlType.ProgrammaticName -replace 'ControlType\.') '$($_.Current.Name)'" }) -join ', '
  throw "$what within $limit seconds. On screen: $names"
}

foreach ($step in $args) {
  $does, $name = $step -split ':', 2
  switch ($does) {
    'see' { Get-Shown | ForEach-Object { "$($_.Current.ControlType.ProgrammaticName -replace 'ControlType\.') '$($_.Current.Name)'" } }
    'front' {
      $title = New-Object Text.StringBuilder 300
      [void][Win.Mouse]::GetWindowText([Win.Mouse]::GetForegroundWindow(), $title, $title.Capacity)
      "$title"
    }
    'window' {
      $edges = New-Object int[] 4
      $failed = [Win.Mouse]::DwmGetWindowAttribute((Get-Window).Current.NativeWindowHandle, $visibleEdges, $edges, 16)
      if ($failed) { throw "Windows doesn't say where the window is: $failed" }
      $left, $top, $right, $bottom = $edges
      "$left $top $($right - $left) $($bottom - $top)"
    }
    'within' { $limit = [int]$name }
    'wait' { [void](Wait-Until { Find-Named $name } "'$name' never came") }
    'click' {
      $place = (Wait-Until { Find-Named $name } "'$name' never came").Current.BoundingRectangle
      [void][Win.Mouse]::SetCursorPos($place.X + $place.Width / 2, $place.Y + $place.Height / 2)
      Start-Sleep -Milliseconds 100
      [Win.Mouse]::mouse_event(2, 0, 0, 0, [UIntPtr]::Zero)
      [Win.Mouse]::mouse_event(4, 0, 0, 0, [UIntPtr]::Zero)
      Start-Sleep -Milliseconds 200
    }
    'where' {
      $place = (Wait-Until { Find-Named $name } "'$name' never came").Current.BoundingRectangle
      "$([int]$place.X) $([int]$place.Y) $([int]$place.Width) $([int]$place.Height)"
    }
    'paste' {
      [Windows.Forms.Clipboard]::SetText($name)
      [Windows.Forms.SendKeys]::SendWait('^v')
      Start-Sleep -Milliseconds 300
    }
    'press' { [Windows.Forms.SendKeys]::SendWait($name) }
    default { throw "don't know $step" }
  }
}
