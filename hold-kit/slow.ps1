param([string]$Folder, [int]$On, [int]$Off, [string]$StopFile)
Add-Type -TypeDefinition @"
using System; using System.Collections.Generic; using System.Diagnostics; using System.IO; using System.Runtime.InteropServices; using System.Threading;
public static class Slow {
  [DllImport("ntdll.dll")] static extern int NtSuspendProcess(IntPtr h);
  [DllImport("ntdll.dll")] static extern int NtResumeProcess(IntPtr h);
  [DllImport("kernel32.dll")] static extern IntPtr OpenProcess(uint a, bool i, int p);
  [DllImport("kernel32.dll")] static extern bool CloseHandle(IntPtr h);
  [DllImport("kernel32.dll", CharSet = CharSet.Unicode)] static extern bool QueryFullProcessImageName(IntPtr h, int f, System.Text.StringBuilder s, ref int n);
  [DllImport("winmm.dll")] static extern uint timeBeginPeriod(uint p);
  public static void Run(string folder, int on, int off, string stop) {
    timeBeginPeriod(1);
    var known = new Dictionary<int, IntPtr>(); int most = 0; long rounds = 0;
    while (!File.Exists(stop)) {
      var alive = new HashSet<int>();
      foreach (var p in Process.GetProcesses()) {
        alive.Add(p.Id);
        if (p.Id > 4 && !known.ContainsKey(p.Id)) {
          IntPtr h = OpenProcess(0x1800, false, p.Id); bool mine = false;
          if (h != IntPtr.Zero) { var s = new System.Text.StringBuilder(1024); int n = 1024; mine = QueryFullProcessImageName(h, 0, s, ref n) && s.ToString().StartsWith(folder, StringComparison.OrdinalIgnoreCase); }
          if (!mine && h != IntPtr.Zero) { CloseHandle(h); h = IntPtr.Zero; }
          known[p.Id] = h;
        }
        p.Dispose();
      }
      foreach (var id in new List<int>(known.Keys)) if (!alive.Contains(id)) { if (known[id] != IntPtr.Zero) CloseHandle(known[id]); known.Remove(id); }
      var mineNow = new List<IntPtr>(); foreach (var h in known.Values) if (h != IntPtr.Zero) mineNow.Add(h);
      most = Math.Max(most, mineNow.Count); rounds++;
      foreach (var h in mineNow) NtSuspendProcess(h);
      Thread.Sleep(off);
      foreach (var h in mineNow) NtResumeProcess(h);
      Thread.Sleep(on);
    }
    Console.WriteLine("slowed up to " + most + " processes in " + rounds + " rounds");
  }
}
"@
[System.IO.File]::WriteAllText("$StopFile.ready", "")
[Slow]::Run($Folder, $On, $Off, $StopFile)
