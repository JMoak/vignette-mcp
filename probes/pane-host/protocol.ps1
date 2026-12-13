param([string]$Folder = (Join-Path $PSScriptRoot "../../target/release"))

$ErrorActionPreference = "Stop"
$exe = (Get-Item -LiteralPath (Join-Path $Folder "kw-pane-host.exe")).FullName
if (-not (Test-Path -LiteralPath (Join-Path $Folder "kw-panes-mover.exe") -PathType Leaf)) {
    throw "Build the native pair first."
}

Add-Type @'
using System;
using System.ComponentModel;
using System.IO;
using System.IO.Pipes;
using System.Runtime.InteropServices;
using System.Text;
using System.Threading;

public static class PaneProtocolTest {
    [StructLayout(LayoutKind.Sequential, CharSet=CharSet.Unicode)]
    struct Startup {
        public int size;
        public string reserved, desktop, title;
        public int x, y, width, height, charsX, charsY, fill, flags;
        public short show, extraSize;
        public IntPtr extra, input, output, error;
    }

    [StructLayout(LayoutKind.Sequential)]
    struct ProcessInfo { public IntPtr process, thread; public uint pid, tid; }

    delegate bool Visitor(IntPtr window, IntPtr data);

    [DllImport("user32.dll", CharSet=CharSet.Unicode, SetLastError=true)]
    static extern IntPtr CreateDesktop(string name, IntPtr device, IntPtr mode, uint flags, uint access, IntPtr security);
    [DllImport("user32.dll", SetLastError=true)] static extern IntPtr SetThreadDpiAwarenessContext(IntPtr awareness);
    [DllImport("user32.dll")] static extern bool CloseDesktop(IntPtr desktop);
    [DllImport("user32.dll")] static extern bool EnumDesktopWindows(IntPtr desktop, Visitor visit, IntPtr data);
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr window, out uint pid);
    [DllImport("user32.dll", CharSet=CharSet.Unicode)] static extern int GetClassName(IntPtr window, StringBuilder text, int max);
    [DllImport("user32.dll", SetLastError=true)] static extern bool PostMessageW(IntPtr window, uint message, UIntPtr w, IntPtr l);
    [DllImport("kernel32.dll", CharSet=CharSet.Unicode, SetLastError=true)]
    static extern bool CreateProcess(string exe, StringBuilder command, IntPtr ps, IntPtr ts, bool inherit, uint flags, IntPtr env, string cwd, ref Startup start, out ProcessInfo info);
    [DllImport("kernel32.dll")] static extern uint WaitForSingleObject(IntPtr handle, uint milliseconds);
    [DllImport("kernel32.dll")] static extern bool CloseHandle(IntPtr handle);
    [DllImport("kernel32.dll")] static extern bool GetExitCodeProcess(IntPtr handle, out uint code);
    [DllImport("kernel32.dll")] static extern bool TerminateProcess(IntPtr handle, uint code);

    static string Expect(StreamReader reader, string wanted) {
        var line = reader.ReadLineAsync();
        if (!line.Wait(10000)) throw new TimeoutException("Waiting for " + wanted);
        if (wanted == "facts") Console.WriteLine(line.Result);
        if (line.Result == wanted || (wanted == "facts" && line.Result != null && line.Result.StartsWith("facts frames="))) return line.Result;
        throw new Exception("Expected " + wanted + ", received " + (line.Result ?? "EOF"));
    }

    const string Paint = "scene-v1 560 360\nfill 0 0 560 360 #202136\ntext 12 48 400 28 #eeeeee 16 600 ✓ Ready\n";

    static void Frame(StreamWriter writer, int id, string targets) {
        var body = Paint + targets;
        writer.Write("frame " + id + " " + Encoding.UTF8.GetByteCount(body) + "\n" + body);
        writer.Flush();
    }

    static IntPtr FindPane(IntPtr desktop, uint owner) {
        // Only the new desktop and the test child's own window. No system input APIs.
        IntPtr pane = IntPtr.Zero;
        EnumDesktopWindows(desktop, (window, data) => {
            uint pid;
            GetWindowThreadProcessId(window, out pid);
            var name = new StringBuilder(64);
            if (pid == owner && GetClassName(window, name, 64) > 0 && name.ToString() == "kw-pane-host")
                pane = window;
            return true;
        }, IntPtr.Zero);
        if (pane == IntPtr.Zero) throw new Exception("No test pane on the private desktop");
        return pane;
    }
    static void Message(IntPtr pane, bool down, int x, int y) {
        if (!PostMessageW(pane, down ? 0x0201u : 0x0202u, down ? new UIntPtr(1u) : UIntPtr.Zero,
                          new IntPtr((y << 16) | x))) throw new Win32Exception();
    }

    static void Wheel(IntPtr pane, int delta, int x, int y, bool ctrl) {
        var value = new UIntPtr(unchecked((uint)((delta << 16) | (ctrl ? 8 : 0))));
        var location = new IntPtr((y << 16) | (x & 65535));
        if (!PostMessageW(pane, 0x020A, value, location)) throw new Win32Exception();
    }

    static void Exercise(IntPtr desktop, uint pid, StreamWriter writer, StreamReader reader, bool reduced, int units, int version) {
        Func<int,int> edge = point => (point * units + 39) / 40;
        Expect(reader, "ready " + version);
        Frame(writer, 1, "hit 10 40 100 48 1\nhit 110 40 100 48 2\n");
        var facts = Expect(reader, "facts");
        if (reduced && !facts.StartsWith("facts frames=1 ")) throw new Exception("Expected one still frame");
        Expect(reader, "presented 1");
        var pane = FindPane(desktop, pid);
        Thread.Sleep(50);
        Message(pane, true, edge(110)-1, edge(40));
        Message(pane, false, edge(110), edge(40));
        Message(pane, true, edge(110), edge(40));
        if (!PostMessageW(pane, 0x02A3, UIntPtr.Zero, IntPtr.Zero)) throw new Win32Exception();
        Message(pane, false, edge(110), edge(40));
        Frame(writer, 1, "");
        Expect(reader, "rejected 1 stale");
        Message(pane, true, edge(110), edge(40));
        Message(pane, false, edge(110), edge(40));
        Expect(reader, "pressed 1 2");

        Message(pane, true, edge(111), edge(40)+1);
        Frame(writer, 2, "hit 110 40 100 48 7\n");
        Expect(reader, "presented 2");
        Thread.Sleep(50);
        Message(pane, false, edge(111), edge(40)+1);
        Frame(writer, 3, "hit 523 35 2 2 1\n");
        Expect(reader, "rejected 3 invalid");
        Frame(writer, 1, "hit 110 40 100 48 1\n");
        Expect(reader, "rejected 1 stale");
        Message(pane, true, edge(110), edge(40));
        Message(pane, false, edge(210)-1, edge(88)-1);
        Expect(reader, "pressed 2 7");
        if (version == 3) {
            var left = units == 51 ? -30 : 96;
            var top = units == 51 ? 17 : 48;
            Frame(writer, 4, "hit 10 40 100 48 1\nhit 110 40 100 48 2\nwheel 1 2\nsprite 20 50 2 1 10 60,80 #111111,#ffffff ABBA\n");
            Expect(reader, "presented 4");
            Thread.Sleep(50);
            Wheel(pane, 120, left - 1, top, false);
            Wheel(pane, 120, left, top, true);
            Wheel(pane, -45, left, top, false);
            Wheel(pane, -75, left, top, false);
            Expect(reader, "pressed 4 2");
            Frame(writer, 5, "hit 10 40 100 48 4\nwheel 1 2\n");
            Expect(reader, "rejected 5 invalid");
            Wheel(pane, 120, left, top, false);
            Expect(reader, "pressed 4 1");
            Message(pane, true, edge(20), edge(50));
            Thread.Sleep(180);
            Message(pane, false, edge(20), edge(50));
            Expect(reader, "pressed 4 1");
        }
        Message(pane, false, edge(524), 0);
        Expect(reader, version == 3 ? "closed 4" : "closed 2");
    }

    public static void Run(string exe, bool reduced, bool fractional, int version) {
        Console.WriteLine(reduced ? "Reduced motion" : "Standard motion");
        var bounds = fractional ? " --bounds=-30,17,714,459" : "";
        const uint Access = 0x0001 | 0x0002 | 0x0040 | 0x0080;
        string name = "vignette-test-" + Guid.NewGuid().ToString("N");
        var desktop = CreateDesktop(name, IntPtr.Zero, IntPtr.Zero, 0, Access, IntPtr.Zero);
        if (desktop == IntPtr.Zero) throw new Win32Exception();
        try {
            using (var input = new AnonymousPipeServerStream(PipeDirection.Out, HandleInheritability.Inheritable))
            using (var output = new AnonymousPipeServerStream(PipeDirection.In, HandleInheritability.Inheritable)) {
                var start = new Startup {
                    size = Marshal.SizeOf(typeof(Startup)), desktop = name, flags = 0x100,
                    input = input.ClientSafePipeHandle.DangerousGetHandle(),
                    output = output.ClientSafePipeHandle.DangerousGetHandle(),
                    error = output.ClientSafePipeHandle.DangerousGetHandle()
                };
                var command = new StringBuilder("\"" + exe + "\" --protocol=" + version + (reduced ? " --reduced-motion" : "") + bounds);
                ProcessInfo info;
                if (!CreateProcess(exe, command, IntPtr.Zero, IntPtr.Zero, true, 0x08000000, IntPtr.Zero, null, ref start, out info))
                    throw new Win32Exception();
                try {
                    input.DisposeLocalCopyOfClientHandle();
                    output.DisposeLocalCopyOfClientHandle();
                    using (var writer = new StreamWriter(input, new UTF8Encoding(false)))
                    using (var reader = new StreamReader(output))
                    {
                        var originalDpi = SetThreadDpiAwarenessContext(new IntPtr(-4));
                        if (originalDpi == IntPtr.Zero) throw new Win32Exception();
                        try { Exercise(desktop, info.pid, writer, reader, reduced, fractional ? 51 : 80, version); }
                        finally { SetThreadDpiAwarenessContext(originalDpi); }
                    }
                    uint exit;
                    if (WaitForSingleObject(info.process, 4000) != 0 || !GetExitCodeProcess(info.process, out exit) || exit != 0)
                        throw new Exception("Pane host did not exit cleanly");
                } finally {
                    if (WaitForSingleObject(info.process, 1000) != 0) TerminateProcess(info.process, 1);
                    CloseHandle(info.thread);
                    CloseHandle(info.process);
                }
            }
        } finally { CloseDesktop(desktop); }
    }
}
'@

foreach ($version in @(2, 3)) {
    foreach ($fractional in @($false, $true)) {
        [PaneProtocolTest]::Run($exe, $false, $fractional, $version)
        [PaneProtocolTest]::Run($exe, $true, $fractional, $version)
    }
    Write-Output "Protocol $version passed at two scales in both motion modes."
}
