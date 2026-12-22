param(
  [Parameter(Mandatory = $true)][string]$App,
  [Parameter(Mandatory = $true)][string]$Plan,
  [Parameter(Mandatory = $true)][string]$Scenario,
  [Parameter(Mandatory = $true)][ValidateSet("before", "after")][string]$Side,
  [Parameter(Mandatory = $true)][string]$Out
)

$ErrorActionPreference = "Stop"
$exe = Join-Path (Resolve-Path -LiteralPath $App).Path "Ardia.exe"
$build = (Get-Content -LiteralPath $Plan -Raw | ConvertFrom-Json).$Side
$steps = @(Get-Content -LiteralPath $Scenario | Where-Object { $_.Trim() } | ForEach-Object { , ($_.Trim() -split "\s+", 2) })
New-Item -ItemType Directory -Force -Path $Out | Out-Null
$outRoot = (Resolve-Path -LiteralPath $Out).Path
$dataDir = Join-Path ([System.IO.Path]::GetTempPath()) "ardia-film-$([guid]::NewGuid().ToString('N'))"
New-Item -ItemType Directory -Path $dataDir | Out-Null
$utf8 = New-Object System.Text.UTF8Encoding $false
$log = [System.Collections.Generic.List[string]]::new()

Add-Type -AssemblyName System.Windows.Forms, System.Drawing
Add-Type -TypeDefinition @"
using System;
using System.Runtime.InteropServices;
using System.Text;
using System.Threading;
public static class FilmInput {
  [StructLayout(LayoutKind.Sequential)] public struct RECT { public int Left, Top, Right, Bottom; }
  [StructLayout(LayoutKind.Sequential)] struct MOUSEINPUT { public int dx, dy; public uint mouseData, dwFlags, time; public IntPtr dwExtraInfo; }
  [StructLayout(LayoutKind.Sequential)] struct KEYBDINPUT { public ushort wVk, wScan; public uint dwFlags, time; public IntPtr dwExtraInfo; }
  [StructLayout(LayoutKind.Explicit)] struct UNION { [FieldOffset(0)] public MOUSEINPUT mi; [FieldOffset(0)] public KEYBDINPUT ki; }
  [StructLayout(LayoutKind.Sequential)] struct INPUT { public uint type; public UNION u; }
  delegate bool EnumProc(IntPtr hwnd, IntPtr lparam);
  [DllImport("user32.dll", SetLastError = true)] static extern uint SendInput(uint count, INPUT[] inputs, int size);
  [DllImport("user32.dll")] static extern bool SetCursorPos(int x, int y);
  [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
  [DllImport("user32.dll")] static extern bool EnumWindows(EnumProc proc, IntPtr lparam);
  [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr hwnd, out uint pid);
  [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr hwnd);
  [DllImport("user32.dll")] static extern bool GetWindowRect(IntPtr hwnd, out RECT rect);
  [DllImport("user32.dll")] static extern bool SetForegroundWindow(IntPtr hwnd);
  [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
  public static IntPtr Window(int pid, out RECT rect) {
    IntPtr found = IntPtr.Zero; long most = 0; RECT best = new RECT();
    EnumWindows((h, _) => { uint owner; GetWindowThreadProcessId(h, out owner); RECT r; GetWindowRect(h, out r);
      long area = (long)(r.Right - r.Left) * (r.Bottom - r.Top);
      if (owner == pid && IsWindowVisible(h) && area > most) { most = area; found = h; best = r; } return true; }, IntPtr.Zero);
    rect = best; return found;
  }
  [StructLayout(LayoutKind.Sequential)] public struct GUI { public int size, flags; public IntPtr active, focus, capture, menu, move, caret; public RECT rc; }
  [DllImport("user32.dll")] static extern bool GetGUIThreadInfo(uint thread, ref GUI info);
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetClassNameW(IntPtr h, StringBuilder text, int max);
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetWindowTextW(IntPtr h, StringBuilder text, int max);
  static string Name(IntPtr h) { var c = new StringBuilder(200); var t = new StringBuilder(200); GetClassNameW(h, c, 200); GetWindowTextW(h, t, 200); return h == IntPtr.Zero ? "none" : c + " \"" + t + "\""; }
  [DllImport("user32.dll")] static extern bool IsWindowEnabled(IntPtr h);
  [DllImport("user32.dll")] static extern bool IsHungAppWindow(IntPtr h);
  [DllImport("user32.dll")] static extern IntPtr GetWindow(IntPtr h, uint what);
  [DllImport("user32.dll")] static extern bool PostMessageW(IntPtr h, uint message, IntPtr w, IntPtr l);
  [DllImport("user32.dll", SetLastError = true)] static extern IntPtr SendMessageTimeoutW(IntPtr h, uint message, IntPtr w, IntPtr l, uint flags, uint ms, out IntPtr result);
  static System.Collections.Generic.List<IntPtr> Tops(uint wanted) { var all = new System.Collections.Generic.List<IntPtr>(); EnumWindows((h, l) => { uint owner; GetWindowThreadProcessId(h, out owner); if (owner == wanted && IsWindowVisible(h)) all.Add(h); return true; }, IntPtr.Zero); return all; }
  public static string List(uint pid) { var text = ""; foreach (var h in Tops(pid)) { uint p; uint thread = GetWindowThreadProcessId(h, out p); IntPtr r; bool answers = SendMessageTimeoutW(h, 0, IntPtr.Zero, IntPtr.Zero, 2, 2000, out r) != IntPtr.Zero; text += "\n      " + h.ToInt64().ToString("X") + " " + Name(h) + (IsWindowEnabled(h) ? "" : " DISABLED") + (answers ? "" : " DOES NOT ANSWER") + (IsHungAppWindow(h) ? " HUNG" : "") + " thread " + thread + " owner " + GetWindow(h, 4).ToInt64().ToString("X"); } return text; }
  public static string Close(uint pid, string title) { foreach (var h in Tops(pid)) if (Name(h).Contains(title)) { PostMessageW(h, 0x10, IntPtr.Zero, IntPtr.Zero); return "WM_CLOSE to " + Name(h); } return "no window called " + title; }
  public static string Focus() { var info = new GUI(); info.size = Marshal.SizeOf(typeof(GUI)); GetGUIThreadInfo(0, ref info); return "front " + Name(GetForegroundWindow()) + ", active " + Name(info.active) + ", keyboard " + Name(info.focus) + ", menu mode " + ((info.flags & 4) != 0); }
  static System.Collections.Generic.List<IntPtr> Every(uint wanted) { var all = new System.Collections.Generic.List<IntPtr>(); EnumWindows((h, l) => { uint owner; GetWindowThreadProcessId(h, out owner); if (owner == wanted) all.Add(h); return true; }, IntPtr.Zero); return all; }
  public static string AskAndCancel(uint pid, bool appOnly) {
    IntPtr r; var logoff = new IntPtr(unchecked((int)0x80000000)); int yes = 0; var watch = System.Diagnostics.Stopwatch.StartNew(); long longest = 0;
    foreach (var h in Every(pid)) { var at = watch.ElapsedMilliseconds; if (SendMessageTimeoutW(h, 0x11, IntPtr.Zero, logoff, 2, 5000, out r) != IntPtr.Zero && r != IntPtr.Zero) yes++; longest = Math.Max(longest, watch.ElapsedMilliseconds - at); }
    var order = "";
    foreach (var h in Every(pid)) { var name = Name(h).Split(' ')[0]; if (appOnly && name.StartsWith("Chrome_")) continue; order += "\n      cancellation to " + name + (SendMessageTimeoutW(h, 0x16, IntPtr.Zero, logoff, 2, 5000, out r) != IntPtr.Zero ? ", answered" : ", no answer"); }
    return yes + " windows said yes, the slowest after " + longest + " ms; then the sign-out was cancelled" + order;
  }
  public static string EndSession(uint pid, bool browserFirst, bool engineFirst) {
    var windows = Every(pid); var text = windows.Count + " windows"; IntPtr r; var logoff = new IntPtr(unchecked((int)0x80000000));
    if (engineFirst) { var engine = windows.FindAll(h => Name(h).StartsWith("Chrome_WidgetWin")); windows.RemoveAll(h => engine.Contains(h)); windows.InsertRange(0, engine); }
    if (browserFirst) windows.Sort((a, b) => Name(b).Contains("Gpui").CompareTo(Name(a).Contains("Gpui")));
    foreach (var h in windows) { var name = Name(h); if (SendMessageTimeoutW(h, 0x11, IntPtr.Zero, logoff, 2, 5000, out r) == IntPtr.Zero) text += "\n      no answer to the question from " + name + " (" + Marshal.GetLastWin32Error() + ")"; else if (r == IntPtr.Zero) text += "\n      REFUSED by " + name; }
    text += "\n      order: " + string.Join(", ", windows.ConvertAll(h => Name(h).Split(' ')[0]).ToArray(), 0, Math.Min(6, windows.Count));
    var watch = System.Diagnostics.Stopwatch.StartNew();
    foreach (var h in windows) { var name = Name(h); var at = watch.ElapsedMilliseconds; bool ok = SendMessageTimeoutW(h, 0x16, new IntPtr(1), logoff, 2, 5000, out r) != IntPtr.Zero; if (!ok || watch.ElapsedMilliseconds - at > 20) text += "\n      " + name + (ok ? " answered" : " did not answer (" + Marshal.GetLastWin32Error() + ")") + " after " + (watch.ElapsedMilliseconds - at) + " ms"; }
    return text + "\n      all told in " + watch.ElapsedMilliseconds + " ms";
  }
  [StructLayout(LayoutKind.Sequential)] struct RMPROCESS { public uint pid; public System.Runtime.InteropServices.ComTypes.FILETIME start; }
  [DllImport("rstrtmgr.dll", CharSet = CharSet.Unicode)] static extern int RmStartSession(out uint session, int flags, StringBuilder key);
  [DllImport("rstrtmgr.dll", CharSet = CharSet.Unicode)] static extern int RmRegisterResources(uint session, uint files, string[] names, uint processes, RMPROCESS[] list, uint services, string[] serviceNames);
  [DllImport("rstrtmgr.dll")] static extern int RmShutdown(uint session, uint flags, IntPtr progress);
  [DllImport("rstrtmgr.dll")] static extern int RmEndSession(uint session);
  public static string RestartManager(uint pid, long started) {
    uint session; var key = new StringBuilder(64); int code = RmStartSession(out session, 0, key); if (code != 0) return "no restart session: " + code;
    var one = new RMPROCESS { pid = pid }; one.start.dwLowDateTime = (int)(started & 0xffffffff); one.start.dwHighDateTime = (int)(started >> 32);
    int added = RmRegisterResources(session, 0, null, 1, new[] { one }, 0, null); var watch = System.Diagnostics.Stopwatch.StartNew();
    int ended = RmShutdown(session, 0, IntPtr.Zero); RmEndSession(session);
    return "Restart Manager: register " + added + ", shutdown " + ended + " after " + watch.ElapsedMilliseconds + " ms";
  }
  public static void Front(IntPtr hwnd) { SetForegroundWindow(hwnd); }
  static void Send(INPUT input) { if (SendInput(1, new[] { input }, Marshal.SizeOf(typeof(INPUT))) != 1) throw new Exception("SendInput was refused: " + Marshal.GetLastWin32Error()); Thread.Sleep(30); }
  static void Vk(ushort vk, bool up) { var i = new INPUT { type = 1 }; i.u.ki = new KEYBDINPUT { wVk = vk, dwFlags = up ? 2u : 0u }; Send(i); }
  public static void Chord(ushort[] keys) { foreach (var k in keys) Vk(k, false); for (int n = keys.Length - 1; n >= 0; n--) Vk(keys[n], true); }
  public static void Hold(ushort[] keys, int ms) { var until = DateTime.UtcNow.AddMilliseconds(ms); while (DateTime.UtcNow < until) { foreach (var k in keys) Vk(k, false); Thread.Sleep(40); } for (int n = keys.Length - 1; n >= 0; n--) Vk(keys[n], true); }
  public static void Text(string text) { foreach (var c in text) foreach (var up in new[] { 4u, 6u }) { var i = new INPUT { type = 1 }; i.u.ki = new KEYBDINPUT { wScan = c, dwFlags = up }; Send(i); } }
  public static void Click(int x, int y, string button) {
    if (button == "shift") { Vk(0x10, false); try { Click(x, y, "left"); } finally { Vk(0x10, true); } return; }
    uint down = button == "middle" ? 0x20u : button == "right" ? 8u : 2u;
    SetCursorPos(x, y); Thread.Sleep(120);
    foreach (var flag in new[] { down, down * 2 }) { var i = new INPUT { type = 0 }; i.u.mi = new MOUSEINPUT { dwFlags = flag }; Send(i); Thread.Sleep(50); }
  }
}
"@
[void][FilmInput]::SetProcessDPIAware()

function Rest([int]$milliseconds) {
  $until = (Get-Date).AddMilliseconds($milliseconds)
  while ((Get-Date) -lt $until) { [System.Windows.Forms.Application]::DoEvents(); Start-Sleep -Milliseconds 20 }
}

(New-Object -ComObject Shell.Application).MinimizeAll()
Rest 800
$screen = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
$strip = 64
$backdrop = New-Object System.Windows.Forms.Form -Property @{ FormBorderStyle = "None"; ShowInTaskbar = $false; StartPosition = "Manual"; BackColor = "SlateGray" }
$backdrop.SetBounds(0, 0, $screen.Width, $screen.Height - $strip)
$backdrop.Show()
$backdrop.Activate()
$note = New-Object System.Windows.Forms.Form -Property @{ FormBorderStyle = "None"; TopMost = $true; ShowInTaskbar = $false; StartPosition = "Manual"; BackColor = $(if ($Side -eq "before") { "Firebrick" } else { "DarkGreen" }) }
$note.SetBounds(0, $screen.Height - $strip, $screen.Width, $strip)
$label = New-Object System.Windows.Forms.Label -Property @{ Dock = "Fill"; ForeColor = "White"; TextAlign = "MiddleLeft"; Font = (New-Object System.Drawing.Font "Segoe UI", 12) }
$note.Controls.Add($label)
$note.Show()

function Say([string]$text) {
  $label.Text = "  $($Side.ToUpper()) $($build.sha.Substring(0, 10))   $text"
  $log.Add($text); Write-Host "[$Side] $text"; Rest 50
}
Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes
function Press([string]$name) {
  $mine = New-Object System.Windows.Automation.PropertyCondition ([System.Windows.Automation.AutomationElement]::ProcessIdProperty), $script:proc.Id
  $button = New-Object System.Windows.Automation.PropertyCondition ([System.Windows.Automation.AutomationElement]::ControlTypeProperty), ([System.Windows.Automation.ControlType]::Button)
  $names = @()
  foreach ($top in [System.Windows.Automation.AutomationElement]::RootElement.FindAll("Children", $mine)) {
    foreach ($item in $top.FindAll("Descendants", $button)) {
      if ($item.Current.Name -like $name) {
        try { $item.GetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern).Invoke(); return "pressed '$($item.Current.Name)' in '$($top.Current.Name)'" } catch { return "found '$($item.Current.Name)' but: $_" }
      }
      $names += $item.Current.Name
    }
  }
  "no button like that; there are: $(($names | Select-Object -Unique) -join ' | ')"
}
function State { if ($script:proc.HasExited) { "Ardia closed by itself (exit code 0x{0:X8})" -f $script:proc.ExitCode } else { "Ardia is still running" } }

$settings = @{ defaultProfileId = "default"; onboardingCompleted = $true; cliControl = $true; restoreSession = $true; warnBeforeQuitting = $false; warnBeforeClosingWindow = $false; warnBeforeClosingLastTab = $false }
foreach ($step in $steps | Where-Object { $_[0] -eq "setting" }) { $name, $json = $step[1] -split "\s+", 2; $settings[$name] = $json | ConvertFrom-Json -AsHashtable -NoEnumerate }
$seed = @{
  version = 2; profileOrder = @("default"); windowOrder = @("film-w1"); focusedWindowId = "film-w1"
  profiles = @{ default = @{ id = "default"; name = "Personal"; color = "#E8833A"; icon = $null; createdAt = 1 } }
  windows = @(@{ id = "film-w1"; profileId = "default"; incognito = $false; sidebarOpen = $true; frame = @(8, 8, ($screen.Width - 16), ($screen.Height - $strip - 16)); createdAt = 1; tabIds = @(); activeTabIds = @{} })
  tabs = @(); groups = @(); splits = @(); closedTabs = @(); closedWindows = @(); closedGroups = @(); cleanedTabs = @(); settings = $settings
}
[System.IO.File]::WriteAllText((Join-Path $dataDir "session.json"), ($seed | ConvertTo-Json -Depth 12), $utf8)

function Connect-Control {
  $sid = [System.Security.Principal.WindowsIdentity]::GetCurrent().User.Value
  $deadline = (Get-Date).AddSeconds(60)
  while ((Get-Date) -lt $deadline) {
    if ($script:proc.HasExited) { throw "Ardia exited with code $($script:proc.ExitCode) before it opened its control pipe" }
    $slot = Get-Content -LiteralPath (Join-Path $dataDir "ardia.pipes") -ErrorAction SilentlyContinue | Where-Object { $_.Trim().Length -eq 32 } | Select-Object -First 1
    if ($slot) {
      $path = [System.IO.Directory]::GetFiles("\\.\pipe\") | Where-Object { $_ -like "*ardia-control-$sid-*-$($slot.Trim())" } | Select-Object -First 1
      if ($path) {
        $script:pipe = New-Object System.IO.Pipes.NamedPipeClientStream ".", $path.Substring(9), "InOut", "Asynchronous"
        $script:pipe.Connect(10000)
        $script:writer = New-Object System.IO.StreamWriter $script:pipe, $utf8, 4096, $true
        $script:writer.NewLine = "`n"
        $script:reader = New-Object System.IO.StreamReader $script:pipe, $utf8, $false, 4096, $true
        return
      }
    }
    Rest 200
  }
  throw "Ardia opened no control pipe in 60 s"
}
function Ask([string]$method, $params) {
  $script:asked += 1
  $script:writer.WriteLine((@{ id = $script:asked; method = $method; params = $params } | ConvertTo-Json -Depth 10 -Compress)); $script:writer.Flush()
  $reply = $script:reader.ReadLineAsync()
  $deadline = (Get-Date).AddSeconds(20)
  while (-not $reply.IsCompleted) { if ((Get-Date) -gt $deadline) { throw "no reply to $method in 20 s" }; Rest 30 }
  $reply.Result | ConvertFrom-Json
}

$names = @{ ctrl = 0x11; shift = 0x10; alt = 0x12; win = 0x5B; enter = 0x0D; escape = 0x1B; tab = 0x09; space = 0x20; up = 0x26; down = 0x28; left = 0x25; right = 0x27; delete = 0x2E; backspace = 0x08; comma = 0xBC; period = 0xBE; slash = 0xBF }
1..12 | ForEach-Object { $names["f$_"] = 0x6F + $_ }
function Keys([string]$chord) { [uint16[]]@($chord.ToLower() -split "\+" | ForEach-Object { if ($names.ContainsKey($_)) { $names[$_] } elseif ($_ -match "^[a-z0-9]$") { [int][char]$_.ToUpper() } else { throw "no key called $_" } }) }
function Shot([string]$name) {
  $bitmap = New-Object System.Drawing.Bitmap $screen.Width, $screen.Height
  $graphics = [System.Drawing.Graphics]::FromImage($bitmap)
  $graphics.CopyFromScreen(0, 0, 0, 0, $bitmap.Size); $graphics.Dispose()
  $bitmap.Save((Join-Path $outRoot "$name.png")); $bitmap.Dispose()
}

$script:launch = 0
function Start-Ardia {
  $script:launch += 1
  $script:proc = Start-Process $exe -ArgumentList "--no-onboarding" -WorkingDirectory (Split-Path $exe) -RedirectStandardOutput (Join-Path $outRoot "stdout-$script:launch.log") -RedirectStandardError (Join-Path $outRoot "stderr-$script:launch.log") -PassThru
  $null = $script:proc.Handle
  Say "starting"
  Connect-Control
  $null = Ask "hello" @{ protocol = 4 }
  $deadline = (Get-Date).AddSeconds(40)
  do { $status = (Ask "status" @{}).result; Rest 250 } while (-not ($status.started -and $status.windows -ge 1) -and (Get-Date) -lt $deadline)
  $rect = New-Object FilmInput+RECT
  $script:window = [FilmInput]::Window($script:proc.Id, [ref]$rect)
  if ($script:window -eq [IntPtr]::Zero) { throw "Ardia shows no window on this desktop" }
  [FilmInput]::Front($script:window)
  Say "window $($rect.Left),$($rect.Top) to $($rect.Right),$($rect.Bottom) on a $($screen.Width)x$($screen.Height) desktop, in front: $([FilmInput]::GetForegroundWindow() -eq $script:window)"
}
$recorder = $null
$failure = $null
try {
  $env:ARDIA_DATA_DIR = $dataDir; $env:RUST_LOG = "info"; $env:RUST_BACKTRACE = "1"
  Start-Ardia
  Rest 2500
  $start = New-Object System.Diagnostics.ProcessStartInfo "ffmpeg", "-hide_banner -loglevel warning -y -f gdigrab -framerate 30 -draw_mouse 1 -i desktop -c:v libx264 -preset ultrafast -crf 18 -pix_fmt yuv420p `"$(Join-Path $outRoot "$Side.mp4")`""
  $start.UseShellExecute = $false; $start.RedirectStandardInput = $true
  $recorder = [System.Diagnostics.Process]::Start($start)
  Rest 1500
  foreach ($step in $steps) {
    $verb, $rest = $step
    if ($script:proc.HasExited -and $verb -in "open", "tabs", "control", "press", "answers", "key", "type", "click", "asksession") { Say "$verb $rest  ->  not possible, Ardia has ended"; continue }
    switch ($verb) {
      "setting" { }
      "note" { Say $rest }
      "wait" { Rest ([int]([double]$rest * 1000)) }
      "open" { $reply = Ask "new_tab" @{ url = $rest }; if ($reply.error) { throw $reply.error.message } }
      "key" { [FilmInput]::Chord((Keys $rest)); Rest 150 }
      "type" { [FilmInput]::Text($rest); Rest 150 }
      "windows" { Say "$rest  ->  $(State)$([FilmInput]::List([uint32]$script:proc.Id))" }
      "closewindow" { Say ([FilmInput]::Close([uint32]$script:proc.Id, $rest)) }
      "endtask" { Say "taskkill  ->  $(& taskkill.exe /PID $script:proc.Id 2>&1)" }
      "press" { Say "press $rest  ->  $(Press $rest)" }
      "focus" { Say "$rest  ->  $([FilmInput]::Focus())" }
      "pages" {
        New-Item -ItemType Directory -Force C:\ardia-pages | Out-Null
        foreach ($name in "First", "Second", "Third") { Set-Content "C:\ardia-pages\$($name.ToLower()).html" "<title>$name file</title><h1>$name file</h1><p>Opened from this computer.</p>" }
      }
      "links" {
        New-Item -ItemType Directory -Force C:\ardia-links | Out-Null
        Set-Content C:\ardia-links\serve.js @'
const http = require("http"), fs = require("fs");
http.createServer((q, r) => {
  fs.appendFileSync("C:/ardia-links/log.txt", Date.now() + " " + q.url + " " + ((q.headers.cookie || "").includes("seen=1") ? "with-cookie" : "no-cookie") + "\n");
  r.setHeader("Content-Type", "text/html"); r.setHeader("Cache-Control", "no-store");
  if (q.url.startsWith("/start")) { r.setHeader("Set-Cookie", "seen=1"); r.end("<title>Start</title><a id=a style='position:fixed;inset:0;font-size:90px'>The link</a><script>a.href='/'+['one','time','page'].join('-')</script>"); }
  else r.end("<title>Opened page</title><h1>Opened once</h1>");
}).listen(8123, "127.0.0.1");
'@
        Start-Process node -ArgumentList "C:\ardia-links\serve.js" -WindowStyle Hidden
        $limit = (Get-Date).AddSeconds(30)
        while ((Get-Date) -lt $limit) { try { Invoke-WebRequest http://127.0.0.1:8123/ready -TimeoutSec 2 -UseBasicParsing | Out-Null; break } catch { Start-Sleep -Milliseconds 300 } }
      }
      "leftover" {
        $hits = @(); $read = 0
        foreach ($file in Get-ChildItem -LiteralPath $script:dataDir -Recurse -File -Force -ErrorAction SilentlyContinue) {
          try {
            $stream = [IO.File]::Open($file.FullName, "Open", "Read", "ReadWrite, Delete"); $bytes = New-Object byte[] $stream.Length; [void]$stream.Read($bytes, 0, $bytes.Length); $stream.Dispose(); $read++
            if ([Text.Encoding]::Latin1.GetString($bytes).Contains("one-time-page") -or [Text.Encoding]::Unicode.GetString($bytes).Contains("one-time-page")) { $hits += $file.Name }
          } catch {}
        }
        Say "$rest  ->  $read files read, the address is in: $(if ($hits) { $hits -join ', ' } else { 'none' })"
      }
      "requests" { Say "$rest  ->  $(@(Get-Content C:\ardia-links\log.txt -ErrorAction SilentlyContinue | Where-Object { $_ -notmatch 'favicon|ready' } | ForEach-Object { ($_ -split ' ', 2)[1] }) -join ' | ')" }
      "tabs" { Say "$rest  ->  $(@((Ask "tabs.list" @{}).result | ForEach-Object { $_.url }) -join ' ')" }
      "end" {
        $process = [uint32]$script:proc.Id; $began = Get-Date; $gone = $script:proc.HasExited
        $told = switch ($rest) {
          "taskkill" { & taskkill.exe /PID $process 2>&1; $script:proc.WaitForExit(12000) }
          "signout" { [FilmInput]::EndSession($process, $false, $false); if (-not $script:proc.HasExited) { "still there when everyone had been told, so it is ended now"; $script:proc.Kill($true) } else { "it had ended by itself" } }
          "signout-browser-first" { [FilmInput]::EndSession($process, $true, $false); if (-not $script:proc.HasExited) { "still there when everyone had been told, so it is ended now"; $script:proc.Kill($true) } else { "it had ended by itself" } }
          "signout-engine-first" { [FilmInput]::EndSession($process, $false, $true); if (-not $script:proc.HasExited) { "still there when everyone had been told, so it is ended now"; $script:proc.Kill($true) } else { "it had ended by itself" } }
          "restart-manager" { [FilmInput]::RestartManager($process, $script:proc.StartTime.ToFileTime()); $script:proc.WaitForExit(12000) }
          "kill" { $script:proc.Kill($true) }
          "close" { [FilmInput]::Close($process, "New Tab"); $script:proc.WaitForExit(12000) }
        }
        Say "END $rest$(if ($gone) { " (it had already ended)" })  ->  $($told -join "`n      ")`n      $(State), $([int]((Get-Date) - $began).TotalMilliseconds) ms$(if (-not $script:proc.HasExited) { [FilmInput]::List($process) })"
      }
      "guard" {
        $files = Get-ChildItem -LiteralPath $dataDir -Recurse -File -ErrorAction SilentlyContinue
        $found = $files | Where-Object { $_.Name -in "launch-starts.txt", "launch-guard.json", "launch-rescue.json" } | ForEach-Object { "$($_.Name): $("$(Get-Content -LiteralPath $_.FullName -Raw)".Trim())" }
        $recovery = $files | Where-Object { $_.FullName -like "*\Recovery\*" } | ForEach-Object { $_.FullName.Substring($_.FullName.IndexOf("Recovery")) }
        $from = Select-String -LiteralPath (Join-Path $outRoot "stderr-$script:launch.log") -Pattern "session from \w+" -ErrorAction SilentlyContinue | ForEach-Object { $_.Matches[0].Value }
        $status = if ($script:proc.HasExited) { "ended" } else { $now = (Ask "status" @{}).result; "tabs $($now.tabs), loaded $($now.liveTabs)" }
        Say "GUARD $rest  ->  $($found -join '; ')`n      Recovery: $(if ($recovery) { $recovery -join ', ' } else { 'none' }); $from; $status; start $script:launch"
      }
      "fresh" {
        if (-not $script:proc.HasExited) { $script:proc.Kill($true) }
        if ($script:pipe) { $script:pipe.Dispose() }
        Rest 1500
        $script:dataDir = Join-Path ([System.IO.Path]::GetTempPath()) "ardia-film-$([guid]::NewGuid().ToString('N'))"
        New-Item -ItemType Directory -Path $script:dataDir | Out-Null
        [System.IO.File]::WriteAllText((Join-Path $script:dataDir "session.json"), ($seed | ConvertTo-Json -Depth 12), $utf8)
        $env:ARDIA_DATA_DIR = $script:dataDir
        Start-Ardia
      }
      "answers" {
        $page = @((Ask "tabs.list" @{}).result) | Where-Object { $_.url -like "https://*" } | Select-Object -Last 1
        $reply = Ask "tabs.snapshot" @{ tab = $page.id }
        $text = $reply | ConvertTo-Json -Depth 20 -Compress
        Say "$rest  ->  page $($page.url): $(if ($reply.error) { "NO ANSWER, $($reply.error.message)" } elseif ($text -match "documentation examples") { "answers with its text" } else { "answered, $($text.Length) characters: $($text.Substring(0, [Math]::Min(200, $text.Length)))" })"
      }
      "asksession" { Say "$([FilmInput]::AskAndCancel([uint32]$script:proc.Id, $rest -eq "app-only"))  ->  $(Rest 700; State)" }
      "start" {
        if (-not $script:proc.HasExited) { Say "had to end it by force"; $script:proc.Kill($true) }
        if ($script:pipe) { $script:pipe.Dispose() }
        Get-Process Ardia*, chrome* -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue
        Rest 1500
        Start-Ardia
      }
      "editor" { Start-Process notepad.exe; Rest 3000; [FilmInput]::Front($script:window); Rest 1500 }
      "hold" { $chord, $seconds = $rest -split "\s+", 2; [FilmInput]::Hold((Keys $chord), [int]([double]$seconds * 1000)); Rest 150 }
      "click" { $at, $button = $rest -split "\s+", 2; $x, $y = $at -split ","; [FilmInput]::Click([int]$x, [int]$y, $button); Rest 150 }
      "control" { $method, $json = $rest -split "\s+", 2; $reply = Ask $method ($json | ConvertFrom-Json -AsHashtable); Say "$method $json  ->  $(if ($reply.error) { "$($reply.error.code): $($reply.error.message)" } else { $reply.result | ConvertTo-Json -Depth 4 -Compress })" }
      "state" { Say "$rest  ->  $(State)" }
      "shot" { Shot $rest }
      default { throw "no step called $verb" }
    }
  }
} catch {
  $failure = "$_"
  Say "stopped: $failure"
  Shot "stopped"
} finally {
  if ($recorder) { Rest 800; $recorder.StandardInput.Write("q"); $recorder.StandardInput.Close(); if (-not $recorder.WaitForExit(20000)) { $recorder.Kill() } }
  if ($script:proc -and -not $script:proc.HasExited) { $script:proc.Kill($true) }
  $note.Close()
  $backdrop.Close()
  [System.IO.File]::WriteAllLines((Join-Path $outRoot "steps.txt"), $log, $utf8)
  Copy-Item (Join-Path $dataDir "logs") (Join-Path $outRoot "logs") -Recurse -ErrorAction SilentlyContinue
}
if ($failure) { throw $failure }
