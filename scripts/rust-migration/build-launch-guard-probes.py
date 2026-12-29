"""Build test-only Windows broker probes from the exact checked-in C# source.

Run from the repository root. Dot-source the printed PowerShell environment file
before the standalone Windows launch-guard batch. This tool never writes to native/.
"""
from pathlib import Path
import hashlib
import json
import os
import subprocess
import tempfile


def sha(data):
    return hashlib.sha256(data).hexdigest()


def instrument(source):
    def edit(before, after):
        nonlocal source
        if source.count(before) != 1:
            raise ValueError("Fixture anchor missing or ambiguous: " + before)
        source = source.replace(before, after)

    # Only activate in explicitly marked test roots. None of these hooks belong
    # to the application helper or to the unmodified HELLO control.
    main = '    public static int Main(string[] args)'
    edit(main, r'''    private static string probe;
    private static bool Enabled(string name)
    {
        return probe != null && File.Exists(Path.Combine(probe, name));
    }
    private static void Mark(string name, string content)
    {
        string file = Path.Combine(probe, name);
        File.WriteAllText(file + ".tmp", content, new UTF8Encoding(false));
        File.Move(file + ".tmp", file);
    }
    private static void WaitForGate(string gate)
    {
        Stopwatch clock = Stopwatch.StartNew();
        while (!Enabled(gate + "-release"))
        {
            if (clock.ElapsedMilliseconds >= 15000)
            {
                Mark(gate + "-timeout", "timeout");
                throw new TimeoutException();
            }
            Thread.Sleep(2);
        }
    }
    [DllImport("kernel32.dll")] private static extern uint GetCurrentThreadId();
    [DllImport("kernel32.dll")] private static extern IntPtr OpenThread(uint access, bool inherit, uint id);
    // Hold synchronization-only handles until the disposable broker exits.
    private static readonly IntPtr[] workers = new IntPtr[4];
    private static string Slot(IntPtr handle)
    {
        if (handle == IntPtr.Zero) throw new InvalidOperationException();
        return handle.ToInt64().ToString("x16", CultureInfo.InvariantCulture);
    }
    private static void Fault(string name, WaitHandle completion = null)
    {
        if (!Enabled("close-fault-" + name)) return;
        string slots = name == "race" ? Slot(completion.SafeWaitHandle.DangerousGetHandle()) :
            name == "writer" ? Slot(workers[1]) + " " + Slot(workers[2]) + " " + Slot(workers[3]) : Slot(workers[2]);
        Mark(name + "-entered", slots);
        WaitForGate(name);
    }
''' + main)
    runner = '        using (Runner runner = new Runner())'
    edit(runner, r'''        if (args.Length >= 9 && args[0] == "--duplex" && args[7] == "--fixture-root"
            && File.Exists(Path.Combine(args[8], "observe-managed-entry")))
        {
            probe = args[8];
            File.WriteAllText(Path.Combine(probe, "broker-entry-pending"), "managed-entry\n", new UTF8Encoding(false));
            File.Move(Path.Combine(probe, "broker-entry-pending"), Path.Combine(probe, "broker-entry-observed"));
            WaitForGate("broker-entry");
        }
''' + runner)
    anchor = '            char[] environment = ChildEnvironment(frame.Capability);'
    edit(anchor, '            if (File.Exists(Path.Combine(frame.FixtureRoot, "observe-managed-entry"))) probe = frame.FixtureRoot;\n' + anchor)
    anchor = '                // These are the broker\'s redundant child-side copies.'
    edit(anchor, r'''                if (Enabled("broker-probe-early"))
                {
                    using (SafeKernelHandle thread = new SafeKernelHandle(state.Information.Thread, false))
                        if (Native.ResumeThread(thread) != 1) throw new InvalidOperationException();
                    while (!Enabled("broker-entry-observed")) { Remaining(clock); Thread.Sleep(2); }
                }
''' + anchor)
    anchor = '                try { WriteFrame(owner.Pipe, frame, Stopwatch.StartNew());'
    edit(anchor, '''                if (Object.ReferenceEquals(frame, owner.CloseReceipt)) Fault("writer");
''' + anchor)
    anchor = '                finally { Array.Clear(frame, 0, frame.Length); }'
    edit(anchor, '''                catch { if (Enabled("close-fault-writer")) Mark("writer-failed", "failed"); throw; }
''' + anchor)
    anchor = '                        QueueOutput(owner, TextBytes(stdout ? '
    offset = source.index(anchor)
    offset = source.index('\n', offset)
    source = source[:offset] + '\n                        if (stdout) Fault("worker");' + source[offset:]
    anchor = '                next = NewMonitorRead(owner.Pipe);'
    edit(anchor, anchor + '\n                Fault("race", next.Completion);')
    anchor = 'BridgeThread(owner, index, action);'
    edit(anchor, '''if (Enabled("close-fault-worker") || Enabled("close-fault-writer"))
                        workers[index] = OpenThread(0x00100000, false, GetCurrentThreadId());
                    ''' + anchor)
    anchor = 'while (!owner.Threads[i].Join(10)) { CloseGate(next, clock);'
    edit(anchor, '''while (!owner.Threads[i].Join(10)) {
                        try { CloseGate(next, clock); }
                        catch (TimeoutException) { if (Enabled("close-fault-worker")) Mark("worker-join-timeout", "timeout"); throw; }''')
    # In this probe the peer deliberately closes the pipe while the receipt
    # writer is parked. Let the real write observe that close before the read
    # monitor can tear down the process. Keep the deadline and final CloseGate.
    anchor = 'while (!owner.Threads[0].Join(10)) { CloseGate(next, clock);'
    edit(anchor, '''while (!owner.Threads[0].Join(10)) {
                    if (Enabled("close-fault-writer")) Remaining(clock);
                    else CloseGate(next, clock);''')
    anchor = 'childInput.Write(stdinBytes, 0, stdinBytes.Length);'
    edit(anchor, '''if (Enabled("child-stall-enabled") && !Enabled("child-stall-writer-entered"))
                        {
                            Mark("child-stall-writer-entered", "entered");
                            WaitForGate("child-stall");
                        }
                        ''' + anchor)
    anchor = '                            if (!(rootHandleMode ? stdinQueue.TryAdd(bytes, 1000) : stdinQueue.TryAdd(bytes)))'
    edit(anchor, '''                            Stopwatch wait = null;
                            if (Enabled("child-stall-enabled") && stdinQueue.Count == stdinQueue.BoundedCapacity)
                            {
                                wait = Stopwatch.StartNew();
                                Mark("child-stall-queue-full", "full");
                            }
                            bool added = rootHandleMode ? stdinQueue.TryAdd(bytes, 1000) : stdinQueue.TryAdd(bytes);
                            if (wait != null) Mark(added ? "child-stall-insert-ok" : "child-stall-insert-timeout", wait.ElapsedMilliseconds.ToString(CultureInfo.InvariantCulture));
                            if (!added)''')
    anchor = '            writer.Join(500);'
    edit(anchor, anchor + '''
            string slot = Environment.GetEnvironmentVariable("MUSEBENCH_SLOT_TEST_ROOT");
            if (slot != null && File.Exists(Path.Combine(slot, "observe-slot-dispose")))
            {
                probe = slot;
                Mark("slot-dispose-reached", "reached");
                WaitForGate("slot-dispose");
            }''')
    return source


def main():
    base = Path(__file__).resolve().parents[2]
    raw = (base / "native/windows-job-owned-broker.cs").read_text("utf8")
    if sha(raw.encode()) != "67f59b34e0928e163dba3b1066dfb4d2e073384d868d0dc56744ad42efdfaffe":
        raise ValueError("Unexpected broker source")
    entry = instrument(raw)
    compiler = Path(os.environ["SystemRoot"]) / "Microsoft.NET/Framework64/v4.0.30319/csc.exe"
    target = base / "rust/target"
    target.mkdir(exist_ok=True)
    root = Path(tempfile.mkdtemp(prefix="guard-probes-", dir=target))
    env = {}
    for kind, content in (("HELLO", raw), ("ENTRY", entry)):
        folder = root / kind
        folder.mkdir()
        source = folder / "windows-job.cs"
        binary = folder / "MuseBenchJob.exe"
        receipt = folder / "build.json"
        source.write_bytes(content.encode())
        print(kind, sha(source.read_bytes()))
        subprocess.run([compiler, "/nologo", "/target:exe", "/platform:x64", "/optimize+",
                        "/r:System.Web.Extensions.dll", "/out:" + str(binary), source], check=True)
        digest = sha(binary.read_bytes())
        receipt.write_text(json.dumps(dict(schemaVersion=1, source="native/windows-job.cs",
                                            sourceSha256=sha(source.read_bytes()), exeSha256=digest,
                                            purpose="test-only-instrumented-broker")), "utf8")
        for key, value in dict(SOURCE=source, BINARY=binary, RECEIPT=receipt, SHA256=digest).items():
            env[f"MUSEBENCH_LG_{kind}_{key}"] = str(value)
    # The pre-admission transfer tests speak a smaller, deliberately separate
    # protocol. They need a peer with a real suspended Node process, not the
    # packaged broker's --broker-v1 command line.
    transfer = root / "Transfer.exe"
    peer = Path(__file__).resolve().with_name("pending-transfer-peer.cs")
    subprocess.run([compiler, "/nologo", "/target:exe", "/platform:x64", "/optimize+",
                    "/out:" + str(transfer), peer], check=True)
    env["MUSEBENCH_LG_BROKER_FIXTURE"] = str(transfer)
    env["MUSEBENCH_LG_BROKER_FIXTURE_SHA256"] = sha(transfer.read_bytes())
    path = root / "env.ps1"
    path.write_text("\n".join("$env:" + k + "='" + v.replace("'", "''") + "'" for k,v in env.items()), "utf8")
    print(path)


if __name__ == "__main__":
    main()
