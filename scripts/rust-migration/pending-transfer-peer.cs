// Test-only peer for the launch guard's pending ownership transfer.
// The Rust owner verifies pid, file time, image and Job membership independently.
// This protocol ends before acceptance. The fixed marker child is never resumed.
using System;
using System.Diagnostics;
using System.Globalization;
using System.IO;
using System.IO.Pipes;
using System.Runtime.InteropServices;
using System.Security.Cryptography;
using System.Security.Principal;
using System.Text;
using System.Text.RegularExpressions;
using Microsoft.Win32.SafeHandles;

internal static class PendingTransferPeer
{
    [StructLayout(LayoutKind.Sequential)]
    struct StartupInfo
    {
        public int size;
        public IntPtr reserved, desktop, title;
        public uint x, y, width, height, columns, rows, fill, flags;
        public ushort show, length;
        public IntPtr extra, input, output, error;
    }

    [StructLayout(LayoutKind.Sequential)]
    struct Child
    {
        public IntPtr process, thread;
        public uint pid, tid;
    }

    [DllImport("kernel32.dll", CharSet = CharSet.Unicode)]
    static extern bool CreateProcessW(string app, StringBuilder command, IntPtr pa, IntPtr ta,
        bool inherit, uint flags, IntPtr env, string cwd, ref StartupInfo startup, out Child child);
    [DllImport("kernel32.dll")]
    static extern bool GetNamedPipeServerProcessId(SafePipeHandle pipe, out uint server);
    [DllImport("kernel32.dll")]
    static extern bool GetProcessTimes(IntPtr handle, out long created, out long exit, out long kernel, out long user);
    [DllImport("kernel32.dll")]
    static extern bool IsProcessInJob(IntPtr process, IntPtr job, out bool member);
    [DllImport("kernel32.dll")]
    static extern bool TerminateProcess(IntPtr process, uint code);
    [DllImport("kernel32.dll")]
    static extern bool CloseHandle(IntPtr handle);

    static long Created(IntPtr process)
    {
        long created, exit, kernel, user;
        if (!GetProcessTimes(process, out created, out exit, out kernel, out user) || created <= 0 || exit != 0)
            throw new InvalidOperationException();
        return created;
    }

    static string Receive(BinaryReader input)
    {
        int size = input.ReadInt32();
        if (size < 1 || size > 4096) throw new InvalidDataException();
        byte[] data = input.ReadBytes(size);
        if (data.Length != size) throw new EndOfStreamException();
        return new UTF8Encoding(false, true).GetString(data);
    }

    static void Send(BinaryWriter output, string message)
    {
        byte[] bytes = Encoding.ASCII.GetBytes(message);
        output.Write(bytes.Length);
        output.Write(bytes);
        output.Flush();
    }

    static int Main(string[] args)
    {
        try
        {
            if (args.Length != 5 || !Regex.IsMatch(args[0], @"\Amusebench-transfer-[a-f0-9]{32}\z")) return 2;
            var cwd = Directory.GetCurrentDirectory();
            if (!Regex.IsMatch(Path.GetFileName(cwd), @"\Alg-\d+-\d+\z") ||
                !File.Exists(Path.Combine(cwd, ".musebench-rust-pilot-fixture.json")) ||
                !String.Equals(Path.Combine(cwd, "broker-transfer-ran"), args[4], StringComparison.OrdinalIgnoreCase) ||
                !Path.IsPathRooted(args[3]) || Path.GetFileName(args[3]) != "node.exe") return 3;
            using (var self = Process.GetCurrentProcess())
            using (var parent = Process.GetProcessById(Int32.Parse(args[1], CultureInfo.InvariantCulture)))
            using (var pipe = new NamedPipeClientStream(".", args[0], PipeDirection.InOut, PipeOptions.None, TokenImpersonationLevel.Identification))
            using (var node = File.OpenRead(args[3]))
            using (var sha = SHA256.Create())
            {
                bool inJob;
                if (!IsProcessInJob(self.Handle, IntPtr.Zero, out inJob) || !inJob ||
                    Created(parent.Handle).ToString(CultureInfo.InvariantCulture) != args[2] ||
                    BitConverter.ToString(sha.ComputeHash(node)).Replace("-", "").ToLowerInvariant() !=
                    "33b1bc1a8aca11fd5a4f2699e51019c63c0af30cf437701d07af69be7706771b") return 4;
                pipe.Connect(4000);
                uint pid;
                if (!GetNamedPipeServerProcessId(pipe.SafePipeHandle, out pid) || pid != parent.Id) return 5;
                var input = new BinaryReader(pipe);
                var output = new BinaryWriter(pipe);
                var begin = Regex.Match(Receive(input), "\\A\\{\"kind\":\"begin\",\"challenge\":\"([a-f0-9]{64})\"\\}\\z");
                if (!begin.Success) return 6;
                string challenge = begin.Groups[1].Value;
                Send(output, "{\"kind\":\"hello\",\"challenge\":\"" + challenge + "\",\"brokerPid\":" + self.Id +
                    ",\"brokerCreated\":" + Created(self.Handle) + "}");
                if (Receive(input) != "{\"kind\":\"spawn\",\"challenge\":\"" + challenge + "\"}") return 7;
                var startup = new StartupInfo { size = Marshal.SizeOf(typeof(StartupInfo)) };
                Child child;
                var cmd = new StringBuilder("\"" + args[3] + "\" -e \"require('fs').writeFileSync('broker-transfer-ran','unexpected',{flag:'wx'})\"");
                if (!CreateProcessW(args[3], cmd, IntPtr.Zero, IntPtr.Zero, false, 0x08000004,
                    IntPtr.Zero, cwd, ref startup, out child)) return 8;
                try
                {
                    Send(output, "{\"kind\":\"offer\",\"challenge\":\"" + challenge + "\",\"pid\":" + child.pid +
                        ",\"created\":" + Created(child.process) + ",\"slot\":\"" + child.process.ToInt64().ToString("x16") + "\"}");
                    return parent.WaitForExit(20000) ? 0 : 9;
                }
                finally
                {
                    TerminateProcess(child.process, 1);
                    CloseHandle(child.thread);
                    CloseHandle(child.process);
                }
            }
        }
        catch { return 10; }
    }
}
