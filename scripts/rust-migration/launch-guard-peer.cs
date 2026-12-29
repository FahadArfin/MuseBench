using System;
using System.IO.Pipes;
using System.Runtime.InteropServices;
using Microsoft.Win32.SafeHandles;
using System.Text.RegularExpressions;
// Standalone disposable peer matching launch_guard_tests.rs, no broker privileges.
internal static class Peer {
    [DllImport("kernel32.dll", SetLastError=true)]
    static extern bool GetNamedPipeServerProcessId(SafePipeHandle pipe, out uint pid);
    static int Main(string[] args) {
        uint expected, actual;
        if (args.Length != 2 || !Regex.IsMatch(args[0], @"\Amusebench-peer-test-[a-f0-9]{32}\z") ||
            !uint.TryParse(args[1], out expected) || expected == 0) return 2;
        try {
            using (var pipe=new NamedPipeClientStream(".", args[0], PipeDirection.InOut, PipeOptions.Asynchronous, System.Security.Principal.TokenImpersonationLevel.Identification)) {
                pipe.Connect(3500);
                if (!GetNamedPipeServerProcessId(pipe.SafePipeHandle, out actual) || actual != expected) return 3;
                pipe.WriteByte(0x42);
                byte[] ack=new byte[1];
                var read=pipe.BeginRead(ack,0,1,null,null);
                if (!read.AsyncWaitHandle.WaitOne(3500)) return 4;
                return pipe.EndRead(read)==1 && ack[0]==0x41 ? 0 : 5;
            }
        } catch(Exception) {return 6;}
    }
}
