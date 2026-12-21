// Disposable Windows lifecycle probe. Build x64 with System.Web.Extensions.dll.
// This owns only processes actually associated with its unnamed job; it never
// discovers or terminates processes by executable name or parent-PID scans.
using System;
using System.Collections.Concurrent;
using System.Collections.Generic;
using System.ComponentModel;
using System.Diagnostics;
using System.Globalization;
using System.IO;
using System.Runtime.InteropServices;
using System.Text;
using System.Threading;
using System.Web.Script.Serialization;
using Microsoft.Win32.SafeHandles;

internal static class WindowsJobProbe
{
    private const uint KillOnJobClose = 0x2000;
    private const uint ExtendedStartupInfo = 0x80000;
    private const uint CreateSuspended = 0x4;
    private const uint CreateNoWindow = 0x08000000;
    private const uint WaitTimeout = 258;
    private const uint WaitFailed = 0xffffffff;
    private const int CleanupMilliseconds = 5000;
    private const int MaximumControlCharacters = 16384;

    public static int Main(string[] args)
    {
        if (args.Length > 0 && args[0] == "--broker-v1") return BrokerHello.Run(args);
        using (Runner runner = new Runner())
            return runner.Run(args);
    }

    // Fixed opt-in only. This bounded first protocol slice never starts a child,
    // accepts a launch payload, or grants readiness after hello.
    private static class BrokerHello
    {
        private const int MaximumFrame = 4096;
        private const int StartupMilliseconds = 8000;
        private static readonly UTF8Encoding StrictUtf8 = new UTF8Encoding(false, true);
        [DllImport("kernel32.dll", SetLastError = true)]
        [return: MarshalAs(UnmanagedType.Bool)]
        private static extern bool GetNamedPipeServerProcessId(IntPtr pipe, out uint pid);
        [DllImport("kernel32.dll", SetLastError = true, EntryPoint = "GetProcessTimes")]
        [return: MarshalAs(UnmanagedType.Bool)]
        private static extern bool GetTimes(SafeKernelHandle process, out long creation,
            out long exit, out long kernel, out long user);
        // One sequential operation at a time. If cancellation cannot be joined,
        // this static keeps stream, operation, buffer and event alive until the
        // helper process exits; the parent must retain its whole unknown owner.
        private sealed class PendingIo
        {
            internal System.IO.Pipes.NamedPipeClientStream Pipe;
            internal byte[] Buffer;
            internal IAsyncResult Operation;
            internal WaitHandle Completion;
        }
        private static PendingIo inFlight;
        [DllImport("kernel32.dll", SetLastError = true)]
        [return: MarshalAs(UnmanagedType.Bool)]
        private static extern bool CancelIoEx(SafePipeHandle handle, IntPtr overlapped);
        private static int Remaining(Stopwatch clock)
        {
            long value = StartupMilliseconds - clock.ElapsedMilliseconds;
            if (value <= 0) throw new TimeoutException();
            return (int)value;
        }
        private static int ReadSome(System.IO.Pipes.NamedPipeClientStream pipe,
            byte[] buffer, int offset, int count, Stopwatch clock)
        {
            int wait = Remaining(clock);
            PendingIo pending = new PendingIo { Pipe = pipe, Buffer = buffer };
            inFlight = pending;
            pending.Operation = pipe.BeginRead(buffer, offset, count, null, null);
            pending.Completion = pending.Operation.AsyncWaitHandle;
            if (!pending.Completion.WaitOne(wait))
            {
                CancelIoEx(pipe.SafePipeHandle, IntPtr.Zero);
                if (pending.Completion.WaitOne(1000))
                {
                    try { pipe.EndRead(pending.Operation); } catch { }
                    pending.Completion.Close(); inFlight = null;
                }
                throw new TimeoutException();
            }
            try { int n = pipe.EndRead(pending.Operation); Remaining(clock); return n; }
            finally { pending.Completion.Close(); inFlight = null; }
        }
        private static byte[] ReadExactly(System.IO.Pipes.NamedPipeClientStream pipe, int count, Stopwatch clock)
        {
            byte[] bytes = new byte[count]; int offset = 0;
            try
            {
                while (offset < count)
                {
                    int n = ReadSome(pipe, bytes, offset, count - offset, clock);
                    if (n <= 0) throw new EndOfStreamException();
                    offset += n;
                }
                return bytes;
            }
            catch
            {
                // Do not mutate a buffer still owned by an unjoined operation.
                if (inFlight == null || !Object.ReferenceEquals(inFlight.Buffer, bytes)) Array.Clear(bytes, 0, bytes.Length);
                throw;
            }
        }
        private static byte[] ReadFrame(System.IO.Pipes.NamedPipeClientStream pipe, Stopwatch clock)
        {
            byte[] header = ReadExactly(pipe, 4, clock);
            uint size = (uint)(header[0] | header[1] << 8 | header[2] << 16 | header[3] << 24);
            if (size == 0 || size > MaximumFrame) throw new InvalidDataException();
            return ReadExactly(pipe, (int)size, clock);
        }
        private static void WriteFrame(System.IO.Pipes.NamedPipeClientStream pipe, byte[] body, Stopwatch clock)
        {
            if (body.Length == 0 || body.Length > MaximumFrame) throw new InvalidDataException();
            int wait = Remaining(clock);
            byte[] frame = new byte[body.Length + 4]; int length = body.Length;
            frame[0] = (byte)length; frame[1] = (byte)(length >> 8);
            frame[2] = (byte)(length >> 16); frame[3] = (byte)(length >> 24);
            Buffer.BlockCopy(body, 0, frame, 4, body.Length);
            PendingIo pending = new PendingIo { Pipe = pipe, Buffer = frame };
            inFlight = pending;
            pending.Operation = pipe.BeginWrite(frame, 0, frame.Length, null, null);
            pending.Completion = pending.Operation.AsyncWaitHandle;
            if (!pending.Completion.WaitOne(wait))
            {
                CancelIoEx(pipe.SafePipeHandle, IntPtr.Zero);
                if (pending.Completion.WaitOne(1000))
                {
                    try { pipe.EndWrite(pending.Operation); } catch { }
                    pending.Completion.Close(); Array.Clear(frame, 0, frame.Length); inFlight = null;
                }
                throw new TimeoutException();
            }
            try { pipe.EndWrite(pending.Operation); Remaining(clock); }
            finally { pending.Completion.Close(); Array.Clear(frame, 0, frame.Length); inFlight = null; }
        }
        private static string Challenge(byte[] frame)
        {
            string value = StrictUtf8.GetString(frame);
            const string prefix = "{\"kind\":\"begin\",\"challenge\":\"";
            const string suffix = "\"}";
            if (value.Length != prefix.Length + 64 + suffix.Length ||
                !value.StartsWith(prefix, StringComparison.Ordinal) || !value.EndsWith(suffix, StringComparison.Ordinal))
                throw new InvalidDataException();
            string challenge = value.Substring(prefix.Length, 64);
            foreach (char c in challenge)
                if (!((c >= '0' && c <= '9') || (c >= 'a' && c <= 'f'))) throw new InvalidDataException();
            return challenge;
        }
        // Fixed spawn parsing consumes original decoded characters. No generic JSON object
        // or alternate escapes are admitted; the capability remains in wipeable storage.
        private sealed class SpawnFrame : IDisposable
        {
            internal string PackageRoot, FixtureRoot, DataDir, Generation;
            internal bool Measurement;
            internal char[] Capability;
            public void Dispose() { if (Capability != null) Array.Clear(Capability, 0, Capability.Length); }
        }
        private sealed class FrameParser
        {
            private readonly char[] chars; private int position;
            internal FrameParser(char[] value) { chars = value; }
            internal void Literal(string value)
            {
                foreach (char c in value) if (position >= chars.Length || chars[position++] != c) throw new InvalidDataException();
            }
            internal char[] StringValue()
            {
                Literal("\""); char[] result = new char[chars.Length - position]; int n = 0;
                try
                {
                    bool ended = false;
                    while (position < chars.Length)
                    {
                        char c = chars[position++];
                        if (c == '"') { ended = true; break; }
                        if (c == '\\')
                        {
                            if (position == chars.Length) throw new InvalidDataException();
                            c = chars[position++]; if (c != '\\' && c != '"') throw new InvalidDataException();
                        }
                        if (c < 32 || char.IsLowSurrogate(c)) throw new InvalidDataException();
                        result[n++] = c;
                        if (char.IsHighSurrogate(c))
                        {
                            if (position == chars.Length || !char.IsLowSurrogate(chars[position])) throw new InvalidDataException();
                            result[n++] = chars[position++];
                        }
                    }
                    if (!ended) throw new InvalidDataException();
                    char[] exact = new char[n]; Array.Copy(result, exact, n); return exact;
                }
                finally { Array.Clear(result, 0, result.Length); }
            }
            internal string Text()
            {
                char[] value = StringValue();
                try { return new string(value); } finally { Array.Clear(value, 0, value.Length); }
            }
            internal void End() { if (position != chars.Length) throw new InvalidDataException(); }
        }
        private static bool LowerHex(char[] value)
        {
            if (value == null || value.Length != 64) return false;
            foreach (char c in value) if (!((c >= '0' && c <= '9') || (c >= 'a' && c <= 'f'))) return false;
            return true;
        }
        private static SpawnFrame ParseSpawn(byte[] bytes, string challenge)
        {
            char[] chars = null; SpawnFrame frame = new SpawnFrame();
            try
            {
                chars = StrictUtf8.GetChars(bytes); FrameParser p = new FrameParser(chars);
                p.Literal("{\"kind\":\"spawn\",\"challenge\":");
                if (p.Text() != challenge) throw new InvalidDataException();
                p.Literal(",\"policy\":"); string policy = p.Text();
                if (policy == "owned-measurement-v1") frame.Measurement = true;
                else if (policy != "owned-host-v1") throw new InvalidDataException();
                p.Literal(",\"packageRoot\":"); frame.PackageRoot = p.Text();
                p.Literal(",\"fixtureRoot\":"); frame.FixtureRoot = p.Text();
                p.Literal(",\"dataDir\":"); frame.DataDir = p.Text();
                p.Literal(",\"generation\":"); frame.Generation = p.Text();
                p.Literal(",\"capability\":"); frame.Capability = p.StringValue();
                p.Literal("}"); p.End();
                if (!LowerHex(frame.Capability) || frame.Generation.Length == 0 || frame.Generation.Length > 200) throw new InvalidDataException();
                return frame;
            }
            catch { frame.Dispose(); throw; }
            finally { Array.Clear(bytes, 0, bytes.Length); if (chars != null) Array.Clear(chars, 0, chars.Length); }
        }

        private static readonly object transferGate = new object();
        private static volatile bool monitorStopped;
        private static volatile PendingIo monitorPending;
        // 0 = before Offer; 1 = offered; 2 = transferred; 3 = resumed.
        private static int transferState;
        private static string monitorChallenge;
        private static SafeKernelHandle monitorParent;
        private static Stopwatch monitorClock;
        private static Thread monitorThread;
        private static volatile bool bridgeClosed;
        private static PendingIo NewMonitorRead(System.IO.Pipes.NamedPipeClientStream pipe)
        {
            return NewMonitorRead(pipe, 1);
        }
        private static PendingIo NewMonitorRead(System.IO.Pipes.NamedPipeClientStream pipe, int size)
        {
            if (size <= 0 || size > MaximumFrame) throw new InvalidDataException();
            PendingIo operation = new PendingIo { Pipe = pipe, Buffer = new byte[size] };
            monitorPending = operation;
            operation.Operation = pipe.BeginRead(operation.Buffer, 0, size, null, null);
            operation.Completion = operation.Operation.AsyncWaitHandle;
            return operation;
        }
        private static byte MonitorByte(System.IO.Pipes.NamedPipeClientStream pipe, PendingIo operation, Stopwatch clock, bool idle)
        {
            bool completed = false;
            try
            {
                if (idle)
                {
                    while (!(completed = operation.Completion.WaitOne(50)))
                    {
                        if (monitorStopped || Native.WaitForSingleObject(monitorParent, 0) != WaitTimeout) break;
                    }
                }
                else
                {
                    int wait; try { wait = Remaining(clock); } catch { wait = 0; }
                    completed = operation.Completion.WaitOne(wait);
                }
                if (!completed)
                {
                    CancelIoEx(pipe.SafePipeHandle, IntPtr.Zero);
                    completed = operation.Completion.WaitOne(1000);
                }
                if (!completed) throw new TimeoutException();
                lock (transferGate)
                {
                    int count = pipe.EndRead(operation.Operation);
                    if (!idle) Remaining(clock);
                    if (transferState == 0 || monitorStopped) throw new InvalidDataException();
                    if (count != 1) throw new EndOfStreamException();
                    return operation.Buffer[0];
                }
            }
            finally
            {
                if (completed)
                {
                    operation.Completion.Close(); Array.Clear(operation.Buffer, 0, operation.Buffer.Length);
                    monitorPending = null;
                }
            }
        }
        // The active monitor is the only reader. Retain the exact async buffer
        // until EndRead completes; a failed cancellation leaves monitorPending
        // and its backing storage live until the broker process exits.
        private static int MonitorChunk(System.IO.Pipes.NamedPipeClientStream pipe, byte[] destination, int offset, int remaining, Stopwatch clock)
        {
            PendingIo operation = NewMonitorRead(pipe, remaining); bool completed = false;
            try
            {
                int wait; try { wait = Remaining(clock); } catch { wait = 0; }
                completed = operation.Completion.WaitOne(wait);
                if (!completed)
                {
                    CancelIoEx(pipe.SafePipeHandle, IntPtr.Zero);
                    completed = operation.Completion.WaitOne(1000);
                }
                if (!completed) throw new TimeoutException();
                lock (transferGate)
                {
                    int count = pipe.EndRead(operation.Operation); Remaining(clock);
                    if (transferState != 4 || monitorStopped || Native.WaitForSingleObject(monitorParent, 0) != WaitTimeout || count <= 0 || count > remaining) throw new InvalidDataException();
                    Array.Copy(operation.Buffer, 0, destination, offset, count); return count;
                }
            }
            finally
            {
                if (completed)
                {
                    operation.Completion.Close(); Array.Clear(operation.Buffer, 0, operation.Buffer.Length);
                    monitorPending = null;
                }
            }
        }
        private static byte[] MonitorFrame(System.IO.Pipes.NamedPipeClientStream pipe, ref PendingIo first, Stopwatch clock)
        {
            byte[] frame = null;
            try
            {
                uint length = 0;
                bool active = transferState == 4;
                if (active)
                {
                    PendingIo initial = first ?? NewMonitorRead(pipe); first = null;
                    byte[] header = new byte[4];
                    try
                    {
                        header[0] = MonitorByte(pipe, initial, clock, true);
                        Stopwatch activeClock = Stopwatch.StartNew(); int used = 1;
                        while (used < header.Length) used += MonitorChunk(pipe, header, used, header.Length - used, activeClock);
                        length = (uint)(header[0] | header[1] << 8 | header[2] << 16 | header[3] << 24);
                        if (length == 0 || length > MaximumFrame) throw new InvalidDataException();
                        frame = new byte[(int)length]; used = 0;
                        while (used < frame.Length) used += MonitorChunk(pipe, frame, used, frame.Length - used, activeClock);
                        Remaining(activeClock); byte[] activeResult = frame; frame = null; return activeResult;
                    }
                    finally { Array.Clear(header, 0, header.Length); }
                }
                Stopwatch frameClock = clock;
                for (int i = 0; i < 4; i++)
                {
                    PendingIo op = first ?? NewMonitorRead(pipe); first = null;
                    byte value = MonitorByte(pipe, op, frameClock, active && i == 0);
                    if (active && i == 0) frameClock = Stopwatch.StartNew();
                    length |= ((uint)value) << (8 * i);
                }
                if (length == 0 || length > MaximumFrame) throw new InvalidDataException();
                frame = new byte[(int)length];
                for (int i = 0; i < frame.Length; i++) frame[i] = MonitorByte(pipe, NewMonitorRead(pipe), frameClock, false);
                byte[] result = frame; frame = null; return result;
            }
            finally { if (frame != null) Array.Clear(frame, 0, frame.Length); }
        }
        private static bool ExactTransferred(byte[] frame, string challenge)
        {
            byte[] expected = StrictUtf8.GetBytes("{\"kind\":\"transferred\",\"challenge\":\"" + challenge + "\"}");
            try
            {
                if (frame.Length != expected.Length) return false;
                int different = 0; for (int i = 0; i < frame.Length; i++) different |= frame[i] ^ expected[i]; return different == 0;
            }
            finally { Array.Clear(expected, 0, expected.Length); }
        }
        private static char[] AcceptToken(byte[] frame, string challenge)
        {
            byte[] prefix = StrictUtf8.GetBytes("{\"kind\":\"accept\",\"challenge\":\"" + challenge + "\",\"token\":\"");
            byte[] suffix = StrictUtf8.GetBytes("\"}"); char[] token = null;
            try
            {
                if (frame.Length != prefix.Length + 64 + suffix.Length) throw new InvalidDataException();
                for (int i = 0; i < prefix.Length; i++) if (frame[i] != prefix[i]) throw new InvalidDataException();
                for (int i = 0; i < suffix.Length; i++) if (frame[prefix.Length + 64 + i] != suffix[i]) throw new InvalidDataException();
                token = new char[64];
                for (int i = 0; i < token.Length; i++)
                {
                    byte b = frame[prefix.Length + i];
                    if (!((b >= (byte)'0' && b <= (byte)'9') || (b >= (byte)'a' && b <= (byte)'f'))) throw new InvalidDataException();
                    token[i] = (char)b;
                }
                char[] result = token; token = null; return result;
            }
            finally { Array.Clear(prefix, 0, prefix.Length); Array.Clear(suffix, 0, suffix.Length); if (token != null) Array.Clear(token, 0, token.Length); }
        }
        private static byte[] ResumedBytes(string challenge, char[] token)
        {
            string before = "{\"kind\":\"resumed\",\"challenge\":\"" + challenge + "\",\"token\":\"";
            const string after = "\"}"; char[] chars = new char[before.Length + token.Length + after.Length];
            try
            {
                before.CopyTo(0, chars, 0, before.Length); Array.Copy(token, 0, chars, before.Length, token.Length);
                after.CopyTo(0, chars, before.Length + token.Length, after.Length); return StrictUtf8.GetBytes(chars);
            }
            finally { Array.Clear(chars, 0, chars.Length); }
        }
        private static void FenceChild(SafeKernelHandle child)
        {
            // A termination request is not a fence until this exact handle signals.
            Native.TerminateProcess(child, 125);
            if (Native.WaitForSingleObject(child, 1000) != 0) throw new InvalidOperationException("child fence unknown");
        }
        private static void RunMonitor(System.IO.Pipes.NamedPipeClientStream pipe, PendingIo first)
        {
            byte[] frame = null; char[] token = null; bool didResume = false;
            try
            {
                frame = MonitorFrame(pipe, ref first, monitorClock);
                lock (transferGate)
                {
                    if (transferState != 1 || !ExactTransferred(frame, monitorChallenge)) throw new InvalidDataException();
                    Remaining(monitorClock); if (Native.WaitForSingleObject(monitorParent, 0) != WaitTimeout) throw new InvalidOperationException();
                    transferState = 2;
                }
                Array.Clear(frame, 0, frame.Length); frame = null;
                frame = MonitorFrame(pipe, ref first, monitorClock); token = AcceptToken(frame, monitorChallenge);
                PendingIo stopGuard = NewMonitorRead(pipe);
                lock (transferGate)
                {
                    if (transferState != 2 || monitorStopped || !Object.ReferenceEquals(monitorPending, stopGuard) || stopGuard.Completion == null || stopGuard.Completion.WaitOne(0) || Native.WaitForSingleObject(monitorParent, 0) != WaitTimeout) throw new InvalidOperationException();
                    Remaining(monitorClock);
                    SuspendedChild state = suspended;
                    if (state == null || state.Information.Process == IntPtr.Zero || state.Information.Thread == IntPtr.Zero) throw new InvalidOperationException();
                    using (SafeKernelHandle child = new SafeKernelHandle(state.Information.Process, false))
                    using (SafeKernelHandle thread = new SafeKernelHandle(state.Information.Thread, false))
                    {
                        if (Native.WaitForSingleObject(child, 0) != WaitTimeout || Native.GetProcessIdOfThread(thread) != state.Information.ProcessId) throw new InvalidOperationException();
                        uint count = Native.ResumeThread(thread);
                        if (count != 1)
                        {
                            // The prior execution state is unknown. Fence the exact child immediately.
                            FenceChild(child); throw new InvalidOperationException();
                        }
                    }
                    didResume = true;
                    byte[] resumed = ResumedBytes(monitorChallenge, token);
                    try { Remaining(monitorClock); WriteFrame(pipe, resumed, monitorClock); }
                    finally { Array.Clear(resumed, 0, resumed.Length); }
                    transferState = 3;
                }
                Array.Clear(frame, 0, frame.Length); frame = null;
                Array.Clear(token, 0, token.Length); token = null;
                frame = MonitorFrame(pipe, ref stopGuard, monitorClock);
                byte[] expected = TextBytes("{\"kind\":\"bridgeStart\",\"challenge\":\"" + monitorChallenge + "\"}");
                try
                {
                    if (frame.Length != expected.Length) throw new InvalidDataException();
                    for (int i = 0; i < frame.Length; i++) if (frame[i] != expected[i]) throw new InvalidDataException();
                }
                finally { Array.Clear(expected, 0, expected.Length); }
                Array.Clear(frame, 0, frame.Length); frame = null;
                PendingIo next = NewMonitorRead(pipe);
                lock (transferGate)
                {
                    if (transferState != 3 || monitorStopped || Native.WaitForSingleObject(monitorParent, 0) != WaitTimeout) throw new InvalidOperationException();
                    Remaining(monitorClock); StartBridge(pipe, monitorClock, monitorChallenge, next); transferState = 4;
                }
                while (!monitorStopped)
                {
                    frame = MonitorFrame(pipe, ref next, monitorClock);
                    HandleBridgeInput(bridge, frame);
                    Array.Clear(frame, 0, frame.Length); frame = null;
                    if (bridge.CloseRequest != null) { CompleteBridge(bridge); bridgeClosed = true; return; }
                }
            }
            catch
            {
                lock (transferGate)
                {
                    monitorStopped = true;
                    if (didResume && suspended != null && suspended.Information.Process != IntPtr.Zero)
                        using (SafeKernelHandle child = new SafeKernelHandle(suspended.Information.Process, false)) { try { FenceChild(child); } catch { /* parent retains unknown Job ownership */ } }
                }
            }
            finally
            {
                if (frame != null) Array.Clear(frame, 0, frame.Length);
                if (token != null) Array.Clear(token, 0, token.Length);
                if (bridge != null) { Array.Clear(bridge.InputLine, 0, bridge.InputLine.Length); Array.Clear(bridge.RootChallenge, 0, bridge.RootChallenge.Length); if (bridge.CloseRequest != null) Array.Clear(bridge.CloseRequest, 0, bridge.CloseRequest.Length); }
            }
        }
        private static void StartMonitor(System.IO.Pipes.NamedPipeClientStream pipe, SafeKernelHandle parent, Stopwatch clock, string challenge)
        {
            monitorParent = parent; monitorClock = clock; monitorChallenge = challenge;
            PendingIo first = NewMonitorRead(pipe);
            monitorThread = new Thread(delegate() { RunMonitor(pipe, first); });
            monitorThread.IsBackground = true; monitorThread.Start();
        }
        private static void RequireActive(SafeKernelHandle parent, Stopwatch clock)
        {
            PendingIo operation = monitorPending;
            if (monitorStopped || operation == null || operation.Completion == null || operation.Completion.WaitOne(0) ||
                Native.WaitForSingleObject(parent, 0) != WaitTimeout) throw new InvalidOperationException();
            Remaining(clock);
        }

        private sealed class BridgeInput
        {
            internal byte[] Bytes;
            internal bool Eof;
        }
        private sealed class BridgeOwner
        {
            internal readonly BlockingCollection<BridgeInput> Input = new BlockingCollection<BridgeInput>(8);
            internal readonly BlockingCollection<byte[]> Output = new BlockingCollection<byte[]>(8);
            internal readonly ManualResetEvent Go = new ManualResetEvent(false);
            internal readonly ManualResetEvent[] Ready = { new ManualResetEvent(false), new ManualResetEvent(false), new ManualResetEvent(false), new ManualResetEvent(false) };
            internal readonly Thread[] Threads = new Thread[4];
            internal readonly SafeKernelHandle[] ThreadHandles = new SafeKernelHandle[4];
            internal readonly byte[] InputLine = new byte[512];
            internal readonly byte[] RootChallenge = new byte[64];
            internal int InputLength, InputState;
            internal volatile bool Failed;
            internal byte[] CloseRequest;
            internal byte[] CloseReceipt;
            internal volatile bool ReceiptWritten;
            internal Stopwatch Clock;
            internal System.IO.Pipes.NamedPipeClientStream Pipe;
            internal SuspendedChild Child;
        }
        private static BridgeOwner bridge;
        private static void BridgeFailure(BridgeOwner owner)
        {
            owner.Failed = true;
            lock (transferGate) { monitorStopped = true; }
        }
        private static void BridgeThread(BridgeOwner owner, int index, ThreadStart action)
        {
            try
            {
                SafeKernelHandle self = Native.OpenThread(0x00100001, false, Native.GetCurrentThreadId());
                owner.ThreadHandles[index] = self;
                if (self == null || self.IsInvalid) throw new InvalidOperationException();
            }
            catch { owner.Failed = true; }
            finally { owner.Ready[index].Set(); }
            owner.Go.WaitOne();
            if (owner.Failed) return;
            try { action(); } catch { BridgeFailure(owner); }
        }
        private static byte[] TextBytes(string text) { return StrictUtf8.GetBytes(text); }
        private static void QueueOutput(BridgeOwner owner, byte[] frame)
        {
            bool queued = false;
            try
            {
                if (frame.Length == 0 || frame.Length > MaximumFrame || owner.Failed) throw new InvalidOperationException();
                // Bound backpressure to the same finite per-frame budget while
                // retaining capacity eight and stopping promptly on owner failure.
                Stopwatch wait = Stopwatch.StartNew();
                while (!queued && !owner.Failed && !monitorStopped && wait.ElapsedMilliseconds < StartupMilliseconds)
                {
                    int remaining = StartupMilliseconds - (int)wait.ElapsedMilliseconds;
                    if (remaining <= 0) break;
                    queued = owner.Output.TryAdd(frame, Math.Min(20, remaining));
                }
                if (!queued) throw new InvalidOperationException();
            }
            finally { if (!queued) Array.Clear(frame, 0, frame.Length); }
        }
        private static byte[] OutputChunk(byte[] bytes, int count)
        {
            const string before = "{\"kind\":\"helperOutput\",\"data\":\""; const string after = "\"}";
            int length = ((count + 2) / 3) * 4; char[] encoded = new char[length];
            char[] body = new char[before.Length + length + after.Length];
            try
            {
                if (Convert.ToBase64CharArray(bytes, 0, count, encoded, 0) != length) throw new InvalidOperationException();
                before.CopyTo(0, body, 0, before.Length); Array.Copy(encoded, 0, body, before.Length, length);
                after.CopyTo(0, body, before.Length + length, after.Length); return StrictUtf8.GetBytes(body);
            }
            finally { Array.Clear(encoded, 0, encoded.Length); Array.Clear(body, 0, body.Length); }
        }
        private static void BridgeWriter(BridgeOwner owner)
        {
            while (!owner.Failed)
            {
                byte[] frame;
                if (!owner.Output.TryTake(out frame, 20)) continue;
                try { WriteFrame(owner.Pipe, frame, Stopwatch.StartNew()); if (Object.ReferenceEquals(frame, owner.CloseReceipt)) { owner.ReceiptWritten = true; return; } }
                finally { Array.Clear(frame, 0, frame.Length); }
            }
        }
        private static void BridgeInputWriter(BridgeOwner owner)
        {
            while (!owner.Failed)
            {
                BridgeInput item;
                if (!owner.Input.TryTake(out item, 20)) continue;
                if (item.Eof) { owner.Child.InputWrite.Dispose(); return; }
                try
                {
                    int offset = 0;
                    while (offset < item.Bytes.Length)
                    {
                        uint written; byte[] piece = new byte[item.Bytes.Length - offset];
                        try
                        {
                            Array.Copy(item.Bytes, offset, piece, 0, piece.Length);
                            if (!Native.WriteFile(owner.Child.InputWrite, piece, (uint)piece.Length, out written, IntPtr.Zero) || written == 0) throw new Win32Exception(Marshal.GetLastWin32Error());
                            offset += checked((int)written);
                        }
                        finally { Array.Clear(piece, 0, piece.Length); }
                    }
                }
                finally { Array.Clear(item.Bytes, 0, item.Bytes.Length); }
            }
        }
        private static void BridgeRead(BridgeOwner owner, SafeFileHandle handle, bool stdout)
        {
            byte[] bytes = new byte[2048];
            try
            {
                while (!owner.Failed)
                {
                    uint count; bool ok = Native.ReadFile(handle, bytes, (uint)bytes.Length, out count, IntPtr.Zero);
                    int error = ok ? 0 : Marshal.GetLastWin32Error();
                    if (count > bytes.Length) throw new InvalidOperationException();
                    if (!ok && error != 109) throw new Win32Exception(error);
                    if (count > 0 && stdout) QueueOutput(owner, OutputChunk(bytes, (int)count));
                    Array.Clear(bytes, 0, bytes.Length);
                    if (!ok || count == 0)
                    {
                        if (!ok && error != 109) throw new Win32Exception(error);
                        QueueOutput(owner, TextBytes(stdout ? "{\"kind\":\"helperEof\",\"stream\":\"stdout\"}" : "{\"kind\":\"helperEof\",\"stream\":\"stderr\"}"));
                        return;
                    }
                }
            }
            finally { Array.Clear(bytes, 0, bytes.Length); }
        }
        private static void StartBridge(System.IO.Pipes.NamedPipeClientStream pipe, Stopwatch clock, string challenge, PendingIo next)
        {
            SuspendedChild child = suspended;
            if (child == null || child.InputWrite == null || child.OutputRead == null || child.ErrorRead == null) throw new InvalidOperationException();
            BridgeOwner owner = new BridgeOwner(); owner.Pipe = pipe; owner.Clock = clock; owner.Child = child; bridge = owner;
            try
            {
                ThreadStart[] work = { delegate { BridgeWriter(owner); }, delegate { BridgeInputWriter(owner); },
                    delegate { BridgeRead(owner, child.OutputRead, true); }, delegate { BridgeRead(owner, child.ErrorRead, false); } };
                for (int i = 0; i < work.Length; i++)
                {
                    int index = i; ThreadStart action = work[i];
                    owner.Threads[i] = new Thread(delegate() { BridgeThread(owner, index, action); });
                    owner.Threads[i].IsBackground = true; owner.Threads[i].Start();
                }
                for (int i = 0; i < owner.Ready.Length; i++) if (!owner.Ready[i].WaitOne(Remaining(clock))) throw new TimeoutException();
                using (SafeKernelHandle process = new SafeKernelHandle(child.Information.Process, false))
                {
                    if (owner.Failed || monitorStopped || !Object.ReferenceEquals(monitorPending, next) || next.Completion == null || next.Completion.WaitOne(0) ||
                        Native.WaitForSingleObject(monitorParent, 0) != WaitTimeout || Native.WaitForSingleObject(process, 0) != WaitTimeout) throw new InvalidOperationException();
                    Remaining(clock);
                }
                byte[] ready = TextBytes("{\"kind\":\"bridgeReady\",\"challenge\":\"" + challenge + "\"}");
                try
                {
                    using (SafeKernelHandle process = new SafeKernelHandle(child.Information.Process, false))
                    {
                        if (owner.Failed || monitorStopped || !Object.ReferenceEquals(monitorPending, next) || next.Completion == null || next.Completion.WaitOne(0) ||
                            Native.WaitForSingleObject(monitorParent, 0) != WaitTimeout || Native.WaitForSingleObject(process, 0) != WaitTimeout) throw new InvalidOperationException();
                        Remaining(clock);
                    }
                    QueueOutput(owner, ready); ready = null; owner.Go.Set();
                }
                finally { if (ready != null) Array.Clear(ready, 0, ready.Length); }
            }
            catch { owner.Failed = true; owner.Go.Set(); throw; }
        }

        private static bool BytesAt(byte[] bytes, int offset, string value)
        {
            if (offset < 0 || offset + value.Length > bytes.Length) return false;
            for (int i = 0; i < value.Length; i++) if (bytes[offset + i] != (byte)value[i]) return false;
            return true;
        }
        private static bool HexRange(byte[] bytes, int start, int count)
        {
            for (int i = 0; i < count; i++)
            {
                byte c = bytes[start + i];
                if (!((c >= (byte)'0' && c <= (byte)'9') || (c >= (byte)'a' && c <= (byte)'f'))) return false;
            }
            return true;
        }
        private static byte[] DecodeHelperInput(byte[] frame)
        {
            const string prefix = "{\"kind\":\"helperInput\",\"data\":\""; const string suffix = "\"}";
            if (frame.Length <= prefix.Length + suffix.Length || !BytesAt(frame, 0, prefix) || !BytesAt(frame, frame.Length - suffix.Length, suffix)) throw new InvalidDataException();
            int count = frame.Length - prefix.Length - suffix.Length;
            char[] encoded = new char[count]; char[] canonical = null; byte[] result = null;
            try
            {
                for (int i = 0; i < count; i++) { if (frame[prefix.Length + i] > 127) throw new InvalidDataException(); encoded[i] = (char)frame[prefix.Length + i]; }
                result = Convert.FromBase64CharArray(encoded, 0, count);
                if (result.Length == 0 || result.Length > 2048) throw new InvalidDataException();
                canonical = new char[((result.Length + 2) / 3) * 4];
                if (Convert.ToBase64CharArray(result, 0, result.Length, canonical, 0) != count) throw new InvalidDataException();
                for (int i = 0; i < count; i++) if (canonical[i] != encoded[i]) throw new InvalidDataException();
                byte[] accepted = result; result = null; return accepted;
            }
            finally
            {
                Array.Clear(encoded, 0, encoded.Length); if (canonical != null) Array.Clear(canonical, 0, canonical.Length);
                if (result != null) Array.Clear(result, 0, result.Length);
            }
        }
        private static void QueueRootLine(BridgeOwner owner)
        {
            const string begin = "{\"action\":\"rootIdentityBegin\",\"version\":1,\"challenge\":\"";
            const string ack = "{\"action\":\"rootIdentityAck\",\"version\":1,\"challenge\":\"";
            const string middle = "\",\"ackToken\":\""; const string end = "\"}\n";
            byte[] line = owner.InputLine; int length = owner.InputLength;
            if (owner.InputState == 0)
            {
                if (length != begin.Length + 64 + end.Length || !BytesAt(line, 0, begin) || !BytesAt(line, length - end.Length, end) || !HexRange(line, begin.Length, 64)) throw new InvalidDataException();
                Array.Copy(line, begin.Length, owner.RootChallenge, 0, 64); owner.InputState = 1;
            }
            else if (owner.InputState == 1)
            {
                int mid = ack.Length + 64; int token = mid + middle.Length;
                if (length != ack.Length + 64 + middle.Length + 64 + end.Length || !BytesAt(line, 0, ack) || !BytesAt(line, mid, middle) || !BytesAt(line, length - end.Length, end) || !HexRange(line, ack.Length, 64) || !HexRange(line, token, 64)) throw new InvalidDataException();
                int different = 0; for (int i = 0; i < 64; i++) { if (line[ack.Length + i] != owner.RootChallenge[i]) throw new InvalidDataException(); different |= line[token + i] ^ owner.RootChallenge[i]; }
                if (different == 0) throw new InvalidDataException();
                Array.Clear(owner.RootChallenge, 0, owner.RootChallenge.Length); owner.InputState = 2;
            }
            else throw new InvalidDataException();
            byte[] ready = new byte[length]; Array.Copy(line, ready, length); bool queued = false;
            try { queued = owner.Input.TryAdd(new BridgeInput { Bytes = ready }); if (!queued) throw new InvalidOperationException(); }
            finally { if (!queued) Array.Clear(ready, 0, ready.Length); }
            Array.Clear(owner.InputLine, 0, owner.InputLine.Length); owner.InputLength = 0;
        }
        private static void CloseGate(PendingIo next, Stopwatch clock)
        {
            Remaining(clock);
            if (monitorStopped || Native.WaitForSingleObject(monitorParent, 0) != WaitTimeout ||
                !Object.ReferenceEquals(monitorPending, next) || next.Completion == null || next.Completion.WaitOne(0))
                throw new InvalidOperationException();
        }
        private static void CompleteBridge(BridgeOwner owner)
        {
            byte[] token = owner.CloseRequest; owner.CloseRequest = null;
            PendingIo next = null;
            Stopwatch clock = Stopwatch.StartNew(); byte[] receipt = null;
            try
            {
                if (token == null || token.Length != 64 || owner.Failed) throw new InvalidOperationException();
                next = NewMonitorRead(owner.Pipe);
                if (owner.InputState == 3)
                {
                    if (!owner.Input.TryAdd(new BridgeInput { Eof = true })) throw new InvalidOperationException();
                    owner.InputState = 4;
                }
                if (owner.InputState != 4) throw new InvalidOperationException();
                using (SafeKernelHandle helper = new SafeKernelHandle(owner.Child.Information.Process, false))
                    if (Native.WaitForSingleObject(helper, 0) != 0) throw new InvalidOperationException();
                for (int i = 1; i < owner.Threads.Length; i++)
                {
                    while (!owner.Threads[i].Join(10)) { CloseGate(next, clock); if (owner.Failed) throw new InvalidOperationException(); }
                }
                CloseGate(next, clock);
                if (owner.Failed) throw new InvalidOperationException();
                byte[] prefix = TextBytes("{\"kind\":\"bridgeClosed\",\"token\":\""); byte[] suffix = TextBytes("\"}");
                try
                {
                    receipt = new byte[prefix.Length + token.Length + suffix.Length];
                    Array.Copy(prefix, receipt, prefix.Length); Array.Copy(token, 0, receipt, prefix.Length, token.Length);
                    Array.Copy(suffix, 0, receipt, prefix.Length + token.Length, suffix.Length);
                }
                finally { Array.Clear(prefix, 0, prefix.Length); Array.Clear(suffix, 0, suffix.Length); }
                owner.CloseReceipt = receipt; QueueOutput(owner, receipt); receipt = null;
                while (!owner.Threads[0].Join(10)) { CloseGate(next, clock); if (owner.Failed) throw new InvalidOperationException(); }
                CloseGate(next, clock);
                if (owner.Failed || !owner.ReceiptWritten) throw new InvalidOperationException();
                if (!CancelIoEx(owner.Pipe.SafePipeHandle, IntPtr.Zero)) throw new InvalidOperationException();
                if (!next.Completion.WaitOne(Remaining(clock))) throw new TimeoutException();
                bool cancelled = false;
                try { owner.Pipe.EndRead(next.Operation); }
                catch (OperationCanceledException) { cancelled = true; }
                catch (IOException error) { cancelled = (error.HResult & 0xffff) == 995; }
                Remaining(clock);
                if (!cancelled || Native.WaitForSingleObject(monitorParent, 0) != WaitTimeout) throw new InvalidOperationException();
                next.Completion.Close(); Array.Clear(next.Buffer, 0, next.Buffer.Length); monitorPending = null;
            }
            finally
            {
                if (token != null) Array.Clear(token, 0, token.Length);
                if (receipt != null) Array.Clear(receipt, 0, receipt.Length);
                // An unjoined pending read remains in monitorPending until process exit.
            }
        }
        private static void HandleBridgeInput(BridgeOwner owner, byte[] frame)
        {
            byte[] eof = TextBytes("{\"kind\":\"helperInputEof\"}");
            try
            {
                bool isEof = frame.Length == eof.Length; if (isEof) for (int i = 0; i < frame.Length; i++) if (frame[i] != eof[i]) { isEof = false; break; }
                byte[] active = TextBytes("{\"kind\":\"bridgeActive\",\"challenge\":\"" + monitorChallenge + "\"}");
                bool isActive = frame.Length == active.Length;
                try { if (isActive) for (int i = 0; i < frame.Length; i++) if (frame[i] != active[i]) { isActive = false; break; } }
                finally { Array.Clear(active, 0, active.Length); }
                if (isActive)
                {
                    if (owner.InputState != 2 || owner.InputLength != 0) throw new InvalidDataException();
                    owner.InputState = 3; return;
                }
                const string closePrefix = "{\"kind\":\"bridgeClose\",\"token\":\"";
                const string closeSuffix = "\"}";
                if (frame.Length == closePrefix.Length + 64 + closeSuffix.Length &&
                    BytesAt(frame, 0, closePrefix) && BytesAt(frame, frame.Length - closeSuffix.Length, closeSuffix))
                {
                    if ((owner.InputState != 3 && owner.InputState != 4) || owner.InputLength != 0 ||
                        owner.CloseRequest != null || !HexRange(frame, closePrefix.Length, 64)) throw new InvalidDataException();
                    owner.CloseRequest = new byte[64]; Array.Copy(frame, closePrefix.Length, owner.CloseRequest, 0, 64);
                    return;
                }
                if (isEof)
                {
                    if (owner.InputState != 3 || owner.InputLength != 0 || !owner.Input.TryAdd(new BridgeInput { Eof = true })) throw new InvalidOperationException();
                    owner.InputState = 4; return;
                }
                if (owner.InputState == 2 || owner.InputState > 3) throw new InvalidDataException();
                byte[] decoded = DecodeHelperInput(frame);
                try
                {
                    if (owner.InputState == 3)
                    {
                        // Ownership of the complete bounded chunk passes to the
                        // single helper-input worker only after queue success.
                        if (!owner.Input.TryAdd(new BridgeInput { Bytes = decoded }, 100)) throw new InvalidOperationException();
                        decoded = null;
                        return;
                    }
                    foreach (byte value in decoded)
                    {
                        if (owner.InputLength >= owner.InputLine.Length) throw new InvalidDataException();
                        owner.InputLine[owner.InputLength++] = value;
                        if (value == (byte)'\n') QueueRootLine(owner);
                    }
                }
                finally { if (decoded != null) Array.Clear(decoded, 0, decoded.Length); }
            }
            finally { Array.Clear(eof, 0, eof.Length); }
        }

        private sealed class SuspendedChild
        {
            internal SafeFileHandle InputRead, InputWrite, OutputRead, OutputWrite, ErrorRead, ErrorWrite;
            internal IntPtr Attributes, Handles;
            internal bool AttributesInitialized;
            internal ProcessInformation Information;
        }
        // Before any external effect, retain partial state through broker exit.
        private static SuspendedChild suspended;
        private static void Must(bool value) { if (!value) throw new Win32Exception(Marshal.GetLastWin32Error()); }
        private static bool FixedPath(string path)
        {
            if (String.IsNullOrEmpty(path) || path.Length < 3 || path[1] != ':' || path[2] != '\\' || !Path.IsPathRooted(path)) return false;
            if (!String.Equals(Path.GetFullPath(path), path, StringComparison.OrdinalIgnoreCase)) return false;
            foreach (string segment in path.Substring(3).Split('\\'))
                if (segment.Length == 0 || segment == "." || segment == "..") return false;
            return true;
        }
        private static char[] ChildEnvironment(char[] capability)
        {
            string[] allowed = { "SystemRoot", "WINDIR", "TEMP", "TMP", "PATH", "PATHEXT", "COMSPEC" };
            SortedDictionary<string, string> entries = new SortedDictionary<string, string>(StringComparer.OrdinalIgnoreCase);
            foreach (System.Collections.DictionaryEntry item in Environment.GetEnvironmentVariables())
            {
                string key = item.Key as string, value = item.Value as string;
                if (key == null || value == null || key.IndexOf('\0') >= 0 || value.IndexOf('\0') >= 0) throw new InvalidDataException();
                bool found = false; foreach (string name in allowed) if (String.Equals(name, key, StringComparison.OrdinalIgnoreCase)) found = true;
                if (!found || entries.ContainsKey(key)) throw new InvalidDataException();
                entries.Add(key, value);
            }
            if (!entries.ContainsKey("SystemRoot")) throw new InvalidDataException();
            char[] environment = new char[32767]; int n = 0;
            Action<string> append = delegate(string s) {
                if (n + s.Length + 2 >= environment.Length) throw new InvalidDataException();
                s.CopyTo(0, environment, n, s.Length); n += s.Length;
            };
            try
            {
                // One fixed additional key, sorted together with the whitelist.
                entries.Add("MUSEBENCH_RUST_OWNER_CAPABILITY", null);
                foreach (KeyValuePair<string, string> entry in entries)
                {
                    append(entry.Key); environment[n++] = '=';
                    if (entry.Value != null) append(entry.Value);
                    else { if (n + capability.Length + 2 >= environment.Length) throw new InvalidDataException(); Array.Copy(capability, 0, environment, n, capability.Length); n += capability.Length; }
                    environment[n++] = '\0';
                }
                environment[n++] = '\0'; return environment;
            }
            catch { Array.Clear(environment, 0, environment.Length); throw; }
        }
        private static void SpawnAndOffer(System.IO.Pipes.NamedPipeClientStream pipe, SafeKernelHandle parent,
            Stopwatch clock, string challenge, SpawnFrame frame)
        {
            if (!FixedPath(frame.PackageRoot) || !FixedPath(frame.FixtureRoot) || !FixedPath(frame.DataDir)) throw new InvalidDataException();
            string helper = Path.Combine(frame.PackageRoot, "native", "bin", "MuseBenchJob.exe");
            string node = Path.Combine(frame.PackageRoot, "runtime", "node.exe");
            string script = Path.Combine(frame.PackageRoot, "src", "compat", "rust-host.mjs");
            if (!File.Exists(helper) || !File.Exists(node) || !File.Exists(script) || !Directory.Exists(frame.FixtureRoot) || !Directory.Exists(frame.DataDir)) throw new InvalidDataException();
            if (!String.Equals(Process.GetCurrentProcess().MainModule.FileName, helper, StringComparison.OrdinalIgnoreCase)) throw new InvalidDataException();
            char[] environment = ChildEnvironment(frame.Capability); GCHandle pinned = default(GCHandle);
            try
            {
                lock (transferGate) { RequireActive(parent, clock); }
                suspended = new SuspendedChild(); SuspendedChild state = suspended;
                SecurityAttributes security = new SecurityAttributes(); security.Length = Marshal.SizeOf(typeof(SecurityAttributes)); security.InheritHandle = 1;
                Must(Native.CreatePipe(out state.OutputRead, out state.OutputWrite, ref security, 0));
                Must(Native.SetHandleInformation(state.OutputRead, 1, 0));
                Must(Native.CreatePipe(out state.ErrorRead, out state.ErrorWrite, ref security, 0));
                Must(Native.SetHandleInformation(state.ErrorRead, 1, 0));
                Must(Native.CreatePipe(out state.InputRead, out state.InputWrite, ref security, 0));
                Must(Native.SetHandleInformation(state.InputWrite, 1, 0));
                IntPtr bytes = IntPtr.Zero;
                bool sizing = Native.InitializeProcThreadAttributeList(IntPtr.Zero, 1, 0, ref bytes);
                if (sizing || Marshal.GetLastWin32Error() != 122 || bytes == IntPtr.Zero) throw new InvalidOperationException();
                state.Attributes = Marshal.AllocHGlobal(bytes);
                Must(Native.InitializeProcThreadAttributeList(state.Attributes, 1, 0, ref bytes)); state.AttributesInitialized = true;
                state.Handles = Marshal.AllocHGlobal(IntPtr.Size * 3);
                Marshal.WriteIntPtr(state.Handles, 0, state.InputRead.DangerousGetHandle());
                Marshal.WriteIntPtr(state.Handles, IntPtr.Size, state.OutputWrite.DangerousGetHandle());
                Marshal.WriteIntPtr(state.Handles, 2 * IntPtr.Size, state.ErrorWrite.DangerousGetHandle());
                Must(Native.UpdateProcThreadAttribute(state.Attributes, 0, new IntPtr(0x20002), state.Handles, new IntPtr(IntPtr.Size * 3), IntPtr.Zero, IntPtr.Zero));
                StartupInfoEx startup = new StartupInfoEx(); startup.StartupInfo.Size = Marshal.SizeOf(typeof(StartupInfoEx));
                startup.StartupInfo.Flags = 0x100; startup.StartupInfo.StandardInput = state.InputRead.DangerousGetHandle();
                startup.StartupInfo.StandardOutput = state.OutputWrite.DangerousGetHandle(); startup.StartupInfo.StandardError = state.ErrorWrite.DangerousGetHandle();
                startup.AttributeList = state.Attributes;
                string[] args = { "--duplex", "--root-handle-v1", "--run", node, frame.PackageRoot, "--", script,
                    "--fixture-root", frame.FixtureRoot, "--data-dir", frame.DataDir, "--generation", frame.Generation };
                StringBuilder command = new StringBuilder(QuoteArgument(helper)); foreach (string arg in args) command.Append(' ').Append(QuoteArgument(arg));
                if (frame.Measurement)
                {
                    string[] measurementArgs = { "--protocol", "2", "--native-control", "fixture",
                        "--fixture-plan", "code-history-streams-v1", "--fixture-workload", "loaded-history",
                        "--measurement-source", "native-owned-v1" };
                    foreach (string arg in measurementArgs) command.Append(' ').Append(QuoteArgument(arg));
                }
                lock (transferGate) { RequireActive(parent, clock); }
                pinned = GCHandle.Alloc(environment, GCHandleType.Pinned);
                lock (transferGate)
                {
                    RequireActive(parent, clock);
                    Must(Native.CreateProcessW(helper, command, IntPtr.Zero, IntPtr.Zero, true,
                        ExtendedStartupInfo | CreateSuspended | CreateNoWindow | 0x400, pinned.AddrOfPinnedObject(), frame.PackageRoot,
                        ref startup, out state.Information));
                }
                // These are the broker's redundant child-side copies. The actual
                // helper inherited its own copies; retaining these would hide EOF.
                state.InputRead.Dispose(); state.InputRead = null;
                state.OutputWrite.Dispose(); state.OutputWrite = null;
                state.ErrorWrite.Dispose(); state.ErrorWrite = null;
                using (SafeKernelHandle child = new SafeKernelHandle(state.Information.Process, false))
                {
                    long creation, exit, kernel, user;
                    Must(GetTimes(child, out creation, out exit, out kernel, out user));
                    if (creation <= 0 || Native.WaitForSingleObject(child, 0) != WaitTimeout) throw new InvalidOperationException();
                    string slot = unchecked((ulong)state.Information.Process.ToInt64()).ToString("x16", CultureInfo.InvariantCulture);
                    string offer = "{\"kind\":\"offer\",\"challenge\":\"" + challenge + "\",\"pid\":" +
                        state.Information.ProcessId.ToString(CultureInfo.InvariantCulture) + ",\"created\":" +
                        creation.ToString(CultureInfo.InvariantCulture) + ",\"slot\":\"" + slot + "\"}";
                    byte[] offerBytes = StrictUtf8.GetBytes(offer);
                    try { lock (transferGate) { RequireActive(parent, clock); WriteFrame(pipe, offerBytes, clock); transferState = 1; } } finally { Array.Clear(offerBytes, 0, offerBytes.Length); }
                }
            }
            finally { if (pinned.IsAllocated) pinned.Free(); Array.Clear(environment, 0, environment.Length); }
        }

        internal static int Run(string[] args)
        {
            try
            {
                if (args.Length != 7 || args[1] != "--pipe" || args[3] != "--parent-pid" || args[5] != "--parent-created")
                    return 125;
                string name = args[2];
                if (name.Length < 1 || name.Length > 128) return 125;
                foreach (char c in name)
                    if (!((c >= 'a' && c <= 'z') || (c >= '0' && c <= '9') || c == '-')) return 125;
                uint parentPid; long parentCreated;
                if (!uint.TryParse(args[4], NumberStyles.None, CultureInfo.InvariantCulture, out parentPid) || parentPid == 0 ||
                    args[4] != parentPid.ToString(CultureInfo.InvariantCulture) ||
                    !long.TryParse(args[6], NumberStyles.None, CultureInfo.InvariantCulture, out parentCreated) || parentCreated <= 0 ||
                    args[6] != parentCreated.ToString(CultureInfo.InvariantCulture)) return 125;
                Stopwatch clock = Stopwatch.StartNew();
                System.IO.Pipes.NamedPipeClientStream pipe = new System.IO.Pipes.NamedPipeClientStream(
                    ".", name, System.IO.Pipes.PipeDirection.InOut, System.IO.Pipes.PipeOptions.Asynchronous);
                try
                {
                    pipe.Connect(Remaining(clock)); uint serverPid;
                    if (!GetNamedPipeServerProcessId(pipe.SafePipeHandle.DangerousGetHandle(), out serverPid) || serverPid != parentPid) return 125;
                    SafeKernelHandle parent = Native.OpenProcess(0x00101000, false, parentPid);
                    try
                    {
                        if (parent == null || parent.IsInvalid || parent.IsClosed) return 125;
                        long creation, exit, kernel, user;
                        if (!GetTimes(parent, out creation, out exit, out kernel, out user) || creation != parentCreated ||
                            Native.WaitForSingleObject(parent, 0) != WaitTimeout) return 125;
                        string challenge = Challenge(ReadFrame(pipe, clock));
                        long selfCreated;
                        using (SafeKernelHandle self = Native.OpenProcess(0x1000, false, (uint)Process.GetCurrentProcess().Id))
                        {
                            if (self == null || self.IsInvalid || !GetTimes(self, out selfCreated, out exit, out kernel, out user)) return 125;
                        }
                        string hello = "{\"kind\":\"hello\",\"challenge\":\"" + challenge + "\",\"brokerPid\":" +
                            Process.GetCurrentProcess().Id.ToString(CultureInfo.InvariantCulture) + ",\"brokerCreated\":" +
                            selfCreated.ToString(CultureInfo.InvariantCulture) + "}";
                        Remaining(clock);
                        WriteFrame(pipe, StrictUtf8.GetBytes(hello), clock);
                        using (SpawnFrame frame = ParseSpawn(ReadFrame(pipe, clock), challenge))
                        {
                            StartMonitor(pipe, parent, clock, challenge);
                            SpawnAndOffer(pipe, parent, clock, challenge, frame);
                            // Finite protocol slice only; no data plane or usable host follows.
                            while (!monitorStopped && !bridgeClosed && (transferState >= 4 || clock.ElapsedMilliseconds < StartupMilliseconds))
                                Thread.Sleep(5);
                            if (bridgeClosed && monitorThread != null && monitorThread.Join(1000) && inFlight == null) return 0;
                            return 125;
                        }
                    }
                    finally { if (monitorParent == null && parent != null) parent.Dispose(); }
                }
                finally { if (inFlight == null && monitorParent == null) pipe.Dispose(); }
            }
            catch { return 125; }
        }
    }

    private sealed class Runner : IDisposable
    {
        private readonly object stateLock = new object();
        private readonly object jobLock = new object();
        // Identity startup and the run loop wait sequentially on the same thread.
        // Consume each signal so the completed handshake cannot spin the idle loop.
        private readonly AutoResetEvent wake = new AutoResetEvent(false);
        private readonly BlockingCollection<object> output = new BlockingCollection<object>(256);
        private readonly JavaScriptSerializer serializer = new JavaScriptSerializer();
        private readonly object serializerLock = new object();
        private readonly Thread writer;
        private SafeKernelHandle job;
        private SafeKernelHandle process;
        private SafeKernelHandle initialThread;
        private SafeFileHandle stdoutRead;
        private SafeFileHandle stderrRead;
        private Thread stdoutPump;
        private Thread stderrPump;
        private volatile bool closing;
        private volatile bool draining;
        private int stopCode;
        private string stopReason;
        private uint rootExitCode;
        private bool rootExited;
        private bool launched;
        private bool duplex;
        private bool rootHandleMode;
        private int identityState; // 0 begin, 1 begun, 2 offer, 3 ack, 4 accepted
        private string identityChallenge;
        private string identityAckToken;
        private Stopwatch identityClock;
        private FileStream childInput;
        private readonly BlockingCollection<byte[]> stdinQueue = new BlockingCollection<byte[]>(8);
        private volatile bool outputFailed;

        public Runner()
        {
            serializer.MaxJsonLength = 65536;
            writer = new Thread(WriteFrames);
            writer.IsBackground = true;
            writer.Start();
        }

        public int Run(string[] args)
        {
            bool confirmed = false;
            int activeProcesses = -1;
            string reason = "helperError";
            try
            {
                int offset = 0;
                int timeout = 180000;
                if (args.Length > 0 && args[0] == "--duplex") { duplex = true; timeout = 0; offset++; }
                if (duplex && args.Length > offset && args[offset] == "--root-handle-v1")
                { rootHandleMode = true; offset++; }
                if (args.Length > offset && args[offset] == "--timeout-ms")
                {
                    if (args.Length < offset + 2 || !Int32.TryParse(args[offset + 1], NumberStyles.None,
                        CultureInfo.InvariantCulture, out timeout) || timeout < 1 || timeout > (duplex ? 3600000 : 180000))
                        throw new ArgumentException("--timeout-ms must be between 1 and 180000.");
                    offset += 2;
                }
                if (args.Length < offset + 4 || args[offset] != "--run" || args[offset + 3] != "--")
                    throw new ArgumentException("Usage: [--timeout-ms N] --run ABS_EXE ABS_CWD -- args...");
                string executable = args[offset + 1];
                string directory = args[offset + 2];
                if (!AbsolutePath(executable) || !File.Exists(executable))
                    throw new ArgumentException("Executable must be an existing absolute file path.");
                if (!AbsolutePath(directory) || !Directory.Exists(directory))
                    throw new ArgumentException("Working directory must be an existing absolute directory.");

                job = Native.CreateJobObjectW(IntPtr.Zero, null);
                CheckHandle(job, "CreateJobObjectW");
                JobExtendedLimits limits = new JobExtendedLimits();
                limits.BasicLimitInformation.LimitFlags = KillOnJobClose;
                Check(Native.SetInformationJobObject(job, 9, ref limits,
                    (uint)Marshal.SizeOf(typeof(JobExtendedLimits))), "SetInformationJobObject");

                if (rootHandleMode) identityClock = Stopwatch.StartNew();
                Thread control = new Thread(ReadControls);
                control.IsBackground = true;
                control.Start();
                Stopwatch lifetime = Stopwatch.StartNew();
                if (StopCode == 0)
                    Launch(executable, directory, args, offset + 4);

                while (launched && StopCode == 0)
                {
                    if (ObserveRootExit())
                        break;
                    if (timeout > 0 && lifetime.ElapsedMilliseconds >= timeout)
                    {
                        RequestStop("timeout", 130);
                        break;
                    }
                    wake.WaitOne(20);
                }
                reason = StopCode == 0 ? "rootExit" : StopReason;
            }
            catch (Exception error)
            {
                ReportError(error);
                reason = StopReason;
            }
            finally
            {
                if (!launched)
                    Emit(new { kind = "notStarted" });
                if (job != null && !job.IsInvalid && !job.IsClosed)
                {
                    try
                    {
                        confirmed = Cleanup(out activeProcesses);
                    }
                    catch (Exception error)
                    {
                        ReportError(error);
                        confirmed = false;
                    }
                }
                else
                {
                    // No child can have been created before job construction.
                    confirmed = !launched;
                    activeProcesses = confirmed ? 0 : -1;
                }
                if (!confirmed)
                    RequestStop("cleanupUnconfirmed", 125);
                if (StopCode != 0)
                    reason = StopReason;
                Emit(new { kind = "cleanup", confirmed = confirmed,
                    activeProcesses = activeProcesses, reason = reason });
                closing = true;
            }
            output.CompleteAdding();
            // ARM startup/JIT and a busy owner can take longer than 500ms to
            // consume the terminal frames. Keep this bounded below the
            // owner's 8s stop deadline (5s job cleanup plus 2s output drain).
            if (!writer.Join(2000))
            {
                outputFailed = true;
                RequestStop("outputDrainUnconfirmed", 125);
            }
            int result = StopCode != 0 ? StopCode : (rootExited ? unchecked((int)rootExitCode) : 125);
            // A broken or stalled output channel is a helper failure, even if
            // native execution and job cleanup succeeded.
            if (outputFailed)
                Console.Error.WriteLine("Job output completion failed: " + StopReason);
            return confirmed && !outputFailed ? result : 125;
        }

        private void Launch(string executable, string directory, string[] args, int firstArgument)
        {
            if (rootHandleMode && !WaitIdentityState(1)) return;
            SecurityAttributes security = new SecurityAttributes();
            security.Length = Marshal.SizeOf(typeof(SecurityAttributes));
            security.InheritHandle = 1;
            SafeFileHandle stdoutWrite = null;
            SafeFileHandle stderrWrite = null;
            SafeFileHandle input = null;
            IntPtr attributes = IntPtr.Zero;
            IntPtr jobValue = IntPtr.Zero;
            IntPtr handleValues = IntPtr.Zero;
            bool attributesInitialized = false;
            try
            {
                Check(Native.CreatePipe(out stdoutRead, out stdoutWrite, ref security, 0), "CreatePipe(stdout)");
                Check(Native.SetHandleInformation(stdoutRead, 1, 0), "SetHandleInformation(stdout)");
                Check(Native.CreatePipe(out stderrRead, out stderrWrite, ref security, 0), "CreatePipe(stderr)");
                Check(Native.SetHandleInformation(stderrRead, 1, 0), "SetHandleInformation(stderr)");
                if (duplex)
                {
                    SafeFileHandle write;
                    Check(Native.CreatePipe(out input, out write, ref security, 0), "CreatePipe(stdin)");
                    Check(Native.SetHandleInformation(write, 1, 0), "SetHandleInformation(stdin)");
                    childInput = new FileStream(write, FileAccess.Write, 8192, false);
                    Thread stdinWriter = new Thread(delegate()
                    {
                        try { foreach (byte[] stdinBytes in stdinQueue.GetConsumingEnumerable()) { childInput.Write(stdinBytes, 0, stdinBytes.Length); childInput.Flush(); } }
                        catch (Exception error) { if (!closing) ReportError(error); }
                    });
                    stdinWriter.IsBackground = true;
                    stdinWriter.Start();
                }
                else
                {
                    input = Native.CreateFileW("NUL", 0x80000000, 3, ref security, 3, 0, IntPtr.Zero);
                    CheckHandle(input, "CreateFileW(NUL)");
                }

                IntPtr bytes = IntPtr.Zero;
                bool sizing = Native.InitializeProcThreadAttributeList(IntPtr.Zero, 2, 0, ref bytes);
                int sizingError = Marshal.GetLastWin32Error();
                if (sizing || sizingError != 122 || bytes == IntPtr.Zero)
                    throw new Win32Exception(sizingError, "InitializeProcThreadAttributeList(size)");
                attributes = Marshal.AllocHGlobal(bytes);
                Check(Native.InitializeProcThreadAttributeList(attributes, 2, 0, ref bytes),
                    "InitializeProcThreadAttributeList");
                attributesInitialized = true;
                jobValue = Marshal.AllocHGlobal(IntPtr.Size);
                Marshal.WriteIntPtr(jobValue, job.DangerousGetHandle());
                Check(Native.UpdateProcThreadAttribute(attributes, 0, new IntPtr(0x2000d),
                    jobValue, new IntPtr(IntPtr.Size), IntPtr.Zero, IntPtr.Zero), "UpdateProcThreadAttribute(JOB_LIST)");
                handleValues = Marshal.AllocHGlobal(IntPtr.Size * 3);
                Marshal.WriteIntPtr(handleValues, 0, input.DangerousGetHandle());
                Marshal.WriteIntPtr(handleValues, IntPtr.Size, stdoutWrite.DangerousGetHandle());
                Marshal.WriteIntPtr(handleValues, IntPtr.Size * 2, stderrWrite.DangerousGetHandle());
                Check(Native.UpdateProcThreadAttribute(attributes, 0, new IntPtr(0x20002),
                    handleValues, new IntPtr(IntPtr.Size * 3), IntPtr.Zero, IntPtr.Zero),
                    "UpdateProcThreadAttribute(HANDLE_LIST)");

                StartupInfoEx startup = new StartupInfoEx();
                startup.StartupInfo.Size = Marshal.SizeOf(typeof(StartupInfoEx));
                startup.StartupInfo.Flags = 0x100; // STARTF_USESTDHANDLES
                startup.StartupInfo.StandardInput = input.DangerousGetHandle();
                startup.StartupInfo.StandardOutput = stdoutWrite.DangerousGetHandle();
                startup.StartupInfo.StandardError = stderrWrite.DangerousGetHandle();
                startup.AttributeList = attributes;
                StringBuilder command = new StringBuilder(QuoteArgument(executable));
                for (int i = firstArgument; i < args.Length; i++)
                    command.Append(' ').Append(QuoteArgument(args[i]));
                ProcessInformation information;
                Check(Native.CreateProcessW(executable, command, IntPtr.Zero, IntPtr.Zero, true,
                    ExtendedStartupInfo | CreateSuspended | CreateNoWindow, IntPtr.Zero, directory,
                    ref startup, out information), "CreateProcessW(atomic JOB_LIST)");
                // For opt-in handoff, the OS owns this one handle until helper
                // process exit; managed disposal must not recycle its offered slot.
                process = new SafeKernelHandle(information.Process, !rootHandleMode);
                initialThread = new SafeKernelHandle(information.Thread);
                launched = true;
                bool member;
                Check(Native.IsProcessInJob(process, job, out member), "IsProcessInJob(root)");
                if (!member)
                    throw new InvalidOperationException("Atomic creation did not establish the exact owner job.");
                if (rootHandleMode)
                {
                    char[] offered = IdentityOffer(information.ProcessId, process.DangerousGetHandle());
                    bool offeredQueued = false;
                    lock (stateLock)
                    {
                        if (stopCode == 0 && identityState == 1 && identityClock.ElapsedMilliseconds < 8000 && !outputFailed && !closing)
                        {
                            try { offeredQueued = output.TryAdd(offered); } catch (InvalidOperationException) { }
                            if (offeredQueued) identityState = 2;
                            else RequestStop("outputBackpressure", 125);
                        }
                        else if (stopCode == 0)
                        {
                            bool expired = identityClock.ElapsedMilliseconds >= 8000;
                            RequestStop(expired ? "timeout" : "helperError", expired ? 130 : 125);
                        }
                    }
                    if (!offeredQueued)
                    {
                        Array.Clear(offered, 0, offered.Length);
                        return;
                    }
                    wake.Set();
                    if (!WaitIdentityState(3)) return;
                    char[] accepted = IdentityAccepted(information.ProcessId);
                    bool acceptedQueued = false;
                    try
                    {
                        lock (stateLock)
                        {
                            if (stopCode == 0 && identityState == 3 && identityClock.ElapsedMilliseconds < 8000 && !outputFailed && !closing)
                            {
                                uint suspendCount = Native.ResumeThread(initialThread);
                                if (suspendCount == UInt32.MaxValue) throw LastError("ResumeThread");
                                if (suspendCount != 1) throw new InvalidOperationException("Unexpected initial thread suspend count.");
                                try { acceptedQueued = output.TryAdd(accepted); } catch (InvalidOperationException) { }
                                if (acceptedQueued) { identityState = 4; identityAckToken = null; identityChallenge = null; }
                                else RequestStop("outputBackpressure", 125);
                            }
                            else if (stopCode == 0)
                            {
                                bool expired = identityClock.ElapsedMilliseconds >= 8000;
                                RequestStop(expired ? "timeout" : "helperError", expired ? 130 : 125);
                            }
                        }
                    }
                    catch { Array.Clear(accepted, 0, accepted.Length); throw; }
                    if (!acceptedQueued)
                    {
                        Array.Clear(accepted, 0, accepted.Length);
                        return;
                    }
                }
                else
                {
                    Emit(new { kind = "ready", pid = information.ProcessId, jobAssigned = true });
                    lock (stateLock)
                    {
                        if (stopCode != 0) return;
                        uint suspendCount = Native.ResumeThread(initialThread);
                        if (suspendCount == UInt32.MaxValue) throw LastError("ResumeThread");
                        if (suspendCount != 1) throw new InvalidOperationException("Unexpected initial thread suspend count.");
                    }
                }
                initialThread.Dispose();
                initialThread = null;
                stdoutPump = StartPump(stdoutRead, "stdout");
                stderrPump = StartPump(stderrRead, "stderr");
            }
            finally
            {
                if (stdoutWrite != null) stdoutWrite.Dispose();
                if (stderrWrite != null) stderrWrite.Dispose();
                if (input != null) input.Dispose();
                if (attributesInitialized) Native.DeleteProcThreadAttributeList(attributes);
                if (attributes != IntPtr.Zero) Marshal.FreeHGlobal(attributes);
                if (jobValue != IntPtr.Zero) Marshal.FreeHGlobal(jobValue);
                if (handleValues != IntPtr.Zero) Marshal.FreeHGlobal(handleValues);
            }
        }

        private Thread StartPump(SafeFileHandle pipe, string kind)
        {
            Thread thread = new Thread(delegate()
            {
                try
                {
                    byte[] buffer = new byte[8192];
                    while (!closing)
                    {
                        uint read;
                        bool success = Native.ReadFile(pipe, buffer, (uint)buffer.Length, out read, IntPtr.Zero);
                        int error = success ? 0 : Marshal.GetLastWin32Error();
                        if (!success)
                        {
                            if (error == 109 || error == 232 || (draining && (error == 6 || error == 995)))
                                break;
                            throw new Win32Exception(error, "ReadFile(" + kind + ")");
                        }
                        if (read == 0) break;
                        if (!Emit(new { kind = kind, data = Convert.ToBase64String(buffer, 0, (int)read) }))
                            break;
                    }
                }
                catch (ObjectDisposedException) { if (!draining) RequestStop("pipeClosed", 125); }
                catch (Exception error) { if (!closing) ReportError(error); }
                finally { pipe.Dispose(); }
            });
            thread.IsBackground = true;
            thread.Start();
            return thread;
        }

        private bool ObserveRootExit()
        {
            if (rootExited) return true;
            if (!launched) return false;
            uint waited = Native.WaitForSingleObject(process, 0);
            if (waited == WaitTimeout) return false;
            if (waited == WaitFailed) throw LastError("WaitForSingleObject(root)");
            if (waited != 0) throw new InvalidOperationException("Unexpected root wait result.");
            Check(Native.GetExitCodeProcess(process, out rootExitCode), "GetExitCodeProcess");
            rootExited = true;
            Emit(new { kind = "rootExit", exitCode = (long)rootExitCode });
            if (!rootHandleMode)
            {
                process.Dispose();
                process = null;
            }
            return true;
        }

        private bool Cleanup(out int activeProcesses)
        {
            draining = true;
            Stopwatch deadline = Stopwatch.StartNew();
            activeProcesses = -1;
            try
            {
                // Root exit can precede the Job's active-count update. Allow
                // only a normal root a short natural drain within this same
                // cleanup budget; normal evidence still requires pre-force zero.
                activeProcesses = ActiveProcessCount();
                if (launched && rootExited && rootExitCode == 0 && StopCode == 0)
                {
                    int naturalDrainLimit = Math.Min(100, CleanupMilliseconds);
                    while (activeProcesses != 0 && StopCode == 0 &&
                        deadline.ElapsedMilliseconds < naturalDrainLimit)
                    {
                        int remaining = naturalDrainLimit - (int)deadline.ElapsedMilliseconds;
                        if (remaining <= 0) break;
                        Thread.Sleep(Math.Min(20, remaining));
                        activeProcesses = ActiveProcessCount();
                    }
                }
                if (activeProcesses != 0)
                    RequestStop("stop", 130);
            }
            finally
            {
                // Defensive cleanup also runs when the pre-force query fails.
                // That exception remains unconfirmed, never normal rootExit.
                Check(Native.TerminateJobObject(job, 130), "TerminateJobObject");
            }
            bool empty = false;
            while (deadline.ElapsedMilliseconds < CleanupMilliseconds)
            {
                if (launched && !rootExited) ObserveRootExit();
                activeProcesses = ActiveProcessCount();
                if (activeProcesses == 0 && (!launched || rootExited))
                {
                    empty = true;
                    break;
                }
                Thread.Sleep(20);
            }
            // A leaked write handle outside the job must not hang the helper.
            JoinPump(stdoutPump, deadline);
            JoinPump(stderrPump, deadline);
            bool pipesDrained = (stdoutPump == null || !stdoutPump.IsAlive) &&
                (stderrPump == null || !stderrPump.IsAlive);
            if (!pipesDrained)
                RequestStop("pipeDrainUnconfirmed", 125);
            return empty && pipesDrained;
        }

        private static void JoinPump(Thread thread, Stopwatch deadline)
        {
            if (thread == null) return;
            int remaining = CleanupMilliseconds - (int)deadline.ElapsedMilliseconds;
            if (remaining > 0) thread.Join(remaining);
        }

        private int ActiveProcessCount()
        {
            lock (jobLock)
            {
                JobAccounting accounting;
                Check(Native.QueryInformationJobObject(job, 1, out accounting,
                    (uint)Marshal.SizeOf(typeof(JobAccounting)), IntPtr.Zero), "QueryInformationJobObject(accounting)");
                return checked((int)accounting.ActiveProcesses);
            }
        }

        private uint[] ProcessIds()
        {
            int capacity = 64;
            while (capacity <= 65536)
            {
                IntPtr buffer = Marshal.AllocHGlobal(8 + capacity * IntPtr.Size);
                try
                {
                    bool success = Native.QueryInformationJobObject(job, 3, buffer,
                        (uint)(8 + capacity * IntPtr.Size), IntPtr.Zero);
                    int error = success ? 0 : Marshal.GetLastWin32Error();
                    if (!success && error != 234) throw new Win32Exception(error, "QueryInformationJobObject(pids)");
                    int assigned = Marshal.ReadInt32(buffer, 0);
                    int count = Marshal.ReadInt32(buffer, 4);
                    if (success && assigned <= count && count >= 0 && count <= capacity)
                    {
                        uint[] ids = new uint[count];
                        for (int i = 0; i < count; i++)
                            ids[i] = unchecked((uint)Marshal.ReadIntPtr(buffer, 8 + i * IntPtr.Size).ToInt64());
                        return ids;
                    }
                }
                finally { Marshal.FreeHGlobal(buffer); }
                capacity *= 2;
            }
            throw new InvalidOperationException("Job process list exceeded the probe limit.");
        }

        private bool WaitIdentityState(int expected)
        {
            while (true)
            {
                lock (stateLock)
                {
                    if (stopCode != 0 || closing || outputFailed) return false;
                    if (identityClock.ElapsedMilliseconds >= 8000) break;
                    if (identityState == expected) return true;
                }
                wake.WaitOne(20);
            }
            RequestStop("timeout", 130);
            return false;
        }
        private bool IdentityPending()
        {
            lock (stateLock) return rootHandleMode && identityState != 4;
        }
        private static bool IdentityHex(string value)
        {
            if (value.Length != 64) return false;
            foreach (char c in value)
                if (!((c >= '0' && c <= '9') || (c >= 'a' && c <= 'f'))) return false;
            return true;
        }
        private void IdentityControl(string raw)
        {
            if (raw == "{\"action\":\"stop\"}") { RequestStop("stop", 130); return; }
            const string begin = "{\"action\":\"rootIdentityBegin\",\"version\":1,\"challenge\":\"";
            const string ack = "{\"action\":\"rootIdentityAck\",\"version\":1,\"challenge\":\"";
            const string tokenMarker = "\",\"ackToken\":\"";
            const string end = "\"}";
            bool isBegin = raw.StartsWith(begin, StringComparison.Ordinal);
            string prefix = isBegin ? begin : ack;
            int expectedLength = prefix.Length + 64 + (isBegin ? 0 : tokenMarker.Length + 64) + end.Length;
            if (!raw.StartsWith(prefix, StringComparison.Ordinal) || !raw.EndsWith(end, StringComparison.Ordinal) || raw.Length != expectedLength)
                throw new InvalidOperationException("Invalid identity control.");
            string value = raw.Substring(prefix.Length, 64);
            if (!IdentityHex(value)) throw new InvalidOperationException("Invalid identity control.");
            string token = null;
            if (!isBegin)
            {
                int marker = prefix.Length + 64;
                if (String.CompareOrdinal(raw, marker, tokenMarker, 0, tokenMarker.Length) != 0)
                    throw new InvalidOperationException("Invalid identity control.");
                token = raw.Substring(marker + tokenMarker.Length, 64);
                if (!IdentityHex(token) || token == value) throw new InvalidOperationException("Invalid identity control.");
            }
            lock (stateLock)
            {
                if (stopCode != 0 || identityClock.ElapsedMilliseconds >= 8000)
                    throw new InvalidOperationException("Identity control is unavailable.");
                if (isBegin && identityState == 0) { identityChallenge = value; identityState = 1; }
                else if (!isBegin && identityState == 2 && value == identityChallenge) { identityAckToken = token; identityState = 3; }
                else throw new InvalidOperationException("Unexpected identity control.");
            }
            wake.Set();
        }
        private static void CopyChars(char[] destination, ref int offset, string source)
        {
            source.CopyTo(0, destination, offset, source.Length);
            offset += source.Length;
        }
        private char[] IdentityOffer(uint pid, IntPtr handle)
        {
            if (IntPtr.Size != 8 || handle == IntPtr.Zero || handle == new IntPtr(-1))
                throw new InvalidOperationException("Identity handle unavailable.");
            string prefix = "{\"kind\":\"rootIdentityOffer\",\"version\":1,\"challenge\":\"";
            string middle = "\",\"pid\":";
            string suffix = ",\"handle\":\"";
            string tail = "\"}";
            string number = pid.ToString(CultureInfo.InvariantCulture);
            char[] result = new char[prefix.Length + 64 + middle.Length + number.Length + suffix.Length + 16 + tail.Length];
            int offset = 0;
            CopyChars(result, ref offset, prefix); CopyChars(result, ref offset, identityChallenge);
            CopyChars(result, ref offset, middle); CopyChars(result, ref offset, number); CopyChars(result, ref offset, suffix);
            ulong value = unchecked((ulong)handle.ToInt64());
            const string hex = "0123456789abcdef";
            for (int n = 15; n >= 0; n--) result[offset++] = hex[(int)((value >> (n * 4)) & 15)];
            CopyChars(result, ref offset, tail);
            return result;
        }
        private char[] IdentityAccepted(uint pid)
        {
            string prefix = "{\"kind\":\"rootIdentityAccepted\",\"version\":1,\"challenge\":\"";
            string tokenMarker = "\",\"ackToken\":\"";
            string middle = "\",\"pid\":";
            string tail = ",\"jobAssigned\":true}";
            string number = pid.ToString(CultureInfo.InvariantCulture);
            char[] result = new char[prefix.Length + 64 + tokenMarker.Length + 64 + middle.Length + number.Length + tail.Length];
            int offset = 0;
            CopyChars(result, ref offset, prefix); CopyChars(result, ref offset, identityChallenge);
            CopyChars(result, ref offset, tokenMarker); CopyChars(result, ref offset, identityAckToken);
            CopyChars(result, ref offset, middle); CopyChars(result, ref offset, number); CopyChars(result, ref offset, tail);
            return result;
        }

        private void ReadControls()
        {
            try
            {
                using (StreamReader input = new StreamReader(Console.OpenStandardInput(), new UTF8Encoding(false, true), !rootHandleMode))
                {
                    StringBuilder line = new StringBuilder();
                    while (!closing)
                    {
                        int next = input.Read();
                        if (next < 0) { RequestStop("ownerEof", 130); return; }
                        if (next != '\n')
                        {
                            if ((IdentityPending() && (next > 127 || line.Length >= 255)) || line.Length >= MaximumControlCharacters)
                                throw new InvalidOperationException("Control line exceeds the probe limit.");
                            line.Append((char)next);
                            continue;
                        }
                        string raw = line.ToString();
                        line.Length = 0;
                        if (IdentityPending()) { IdentityControl(raw); continue; }
                        string value = raw.Trim();
                        if (value.Length == 0) continue;
                        Dictionary<string, object> control;
                        lock (serializerLock)
                            control = serializer.Deserialize<Dictionary<string, object>>(value);
                        if (control == null || !control.ContainsKey("action"))
                            throw new InvalidOperationException("Control must contain an action.");
                        string action = control["action"] as string;
                        object requestId = control.ContainsKey("requestId") ? control["requestId"] : null;
                        if (action == "stop") { RequestStop("stop", 130); continue; }
                        if (action == "stdin")
                        {
                            if (!duplex || childInput == null || closing || control.Count != 2 || !control.ContainsKey("data"))
                                throw new InvalidOperationException("Unexpected stdin frame.");
                            string encoded = control["data"] as string;
                            if (encoded == null || encoded.Length == 0 || encoded.Length > 10924)
                                throw new InvalidOperationException("Invalid stdin frame.");
                            byte[] bytes = Convert.FromBase64String(encoded);
                            if (bytes.Length > 8192 || Convert.ToBase64String(bytes) != encoded)
                                throw new InvalidOperationException("Invalid stdin encoding.");
                            if (!(rootHandleMode ? stdinQueue.TryAdd(bytes, 1000) : stdinQueue.TryAdd(bytes)))
                                throw new InvalidOperationException("Child stdin queue exceeded its limit.");
                        }
                        else if (action == "query")
                        {
                            uint pid;
                            if (!control.ContainsKey("pid") || !UInt32.TryParse(Convert.ToString(control["pid"],
                                CultureInfo.InvariantCulture), NumberStyles.None, CultureInfo.InvariantCulture, out pid) || pid == 0)
                                throw new InvalidOperationException("Query requires a positive process ID.");
                            QueryMembership(pid, requestId);
                        }
                        else if (action == "status")
                        {
                            lock (jobLock)
                            {
                                if (closing) return;
                                Emit(new { kind = "status", requestId = requestId,
                                    activeProcesses = ActiveProcessCount(), pids = ProcessIds() });
                            }
                        }
                        else throw new InvalidOperationException("Unknown control action.");
                    }
                }
            }
            catch (Exception error) { if (!closing) ReportError(error); }
        }

        private void QueryMembership(uint pid, object requestId)
        {
            using (SafeKernelHandle target = Native.OpenProcess(0x1000, false, pid))
            {
                if (target.IsInvalid)
                {
                    int error = Marshal.GetLastWin32Error();
                    Emit(new { kind = "query", requestId = requestId, pid = pid,
                        inJob = (bool?)null, win32Error = error });
                    return;
                }
                lock (jobLock)
                {
                    if (closing) return;
                    bool member;
                    bool success = Native.IsProcessInJob(target, job, out member);
                    int error = success ? 0 : Marshal.GetLastWin32Error();
                    if (success)
                        Emit(new { kind = "query", requestId = requestId, pid = pid, inJob = (bool?)member });
                    else
                        Emit(new { kind = "query", requestId = requestId, pid = pid,
                            inJob = (bool?)null, win32Error = error });
                }
            }
        }

        private bool Emit(object frame)
        {
            if (closing || output.IsAddingCompleted) return false;
            try
            {
                string json;
                lock (serializerLock) json = serializer.Serialize(frame);
                if (output.TryAdd(json, 100)) return true;
            }
            catch (InvalidOperationException) { }
            outputFailed = true;
            RequestStop("outputBackpressure", 125);
            return false;
        }

        private void WriteFrames()
        {
            try
            {
                using (StreamWriter stream = new StreamWriter(Console.OpenStandardOutput(), new UTF8Encoding(false), 4096))
                {
                    stream.AutoFlush = true;
                    foreach (object frame in output.GetConsumingEnumerable())
                    {
                        char[] privateFrame = frame as char[];
                        if (privateFrame == null) stream.WriteLine((string)frame);
                        else
                        {
                            try { stream.Write(privateFrame); stream.Write('\n'); }
                            finally { Array.Clear(privateFrame, 0, privateFrame.Length); }
                        }
                    }
                }
            }
            catch (Exception)
            {
                outputFailed = true;
                RequestStop("outputClosed", 125);
                if (rootHandleMode) output.CompleteAdding();
            }
            finally
            {
                if (rootHandleMode)
                {
                    object remaining;
                    while (output.TryTake(out remaining))
                    {
                        char[] privateFrame = remaining as char[];
                        if (privateFrame != null) Array.Clear(privateFrame, 0, privateFrame.Length);
                    }
                }
            }
        }

        private void ReportError(Exception error)
        {
            Win32Exception native = error as Win32Exception;
            RequestStop("helperError", 125);
            Emit(new { kind = "error", message = error.Message,
                win32Error = native == null ? 0 : native.NativeErrorCode });
        }

        private void RequestStop(string reason, int code)
        {
            lock (stateLock)
            {
                if (stopCode == 0 || (stopCode != 125 && code == 125))
                {
                    stopCode = code;
                    stopReason = reason;
                }
            }
            wake.Set();
        }

        private int StopCode { get { lock (stateLock) return stopCode; } }
        private string StopReason { get { lock (stateLock) return stopReason; } }

        public void Dispose()
        {
            closing = true;
            lock (jobLock)
            {
                if (job != null) job.Dispose();
            }
            if (initialThread != null) initialThread.Dispose();
            if (process != null) process.Dispose();
            if (stdoutRead != null) stdoutRead.Dispose();
            if (stderrRead != null) stderrRead.Dispose();
            output.CompleteAdding();
            // A dead/non-reading owner cannot indefinitely block cleanup.
            writer.Join(500);
            // Background readers may still be blocked on owner stdin. Do not
            // dispose synchronization objects they can still observe.
        }
    }

    private static bool AbsolutePath(string path)
    {
        if (String.IsNullOrEmpty(path) || !Path.IsPathRooted(path)) return false;
        string root = Path.GetPathRoot(path);
        return root.Length > 2 && (root.EndsWith("\\", StringComparison.Ordinal) ||
            root.EndsWith("/", StringComparison.Ordinal));
    }

    private static string QuoteArgument(string argument)
    {
        StringBuilder quoted = new StringBuilder("\"");
        int slashes = 0;
        foreach (char character in argument)
        {
            if (character == '\\') { slashes++; continue; }
            if (character == '"') quoted.Append('\\', slashes * 2 + 1).Append('"');
            else quoted.Append('\\', slashes).Append(character);
            slashes = 0;
        }
        quoted.Append('\\', slashes * 2).Append('"');
        return quoted.ToString();
    }

    private static void Check(bool success, string operation)
    {
        if (!success) throw LastError(operation);
    }

    private static void CheckHandle(SafeHandle handle, string operation)
    {
        if (handle == null || handle.IsInvalid) throw LastError(operation);
    }

    private static Win32Exception LastError(string operation)
    {
        int error = Marshal.GetLastWin32Error();
        return new Win32Exception(error, operation + " failed (" + error.ToString(CultureInfo.InvariantCulture) + ").");
    }

    private sealed class SafeKernelHandle : SafeHandleZeroOrMinusOneIsInvalid
    {
        public SafeKernelHandle() : base(true) { }
        public SafeKernelHandle(IntPtr value) : base(true) { SetHandle(value); }
        public SafeKernelHandle(IntPtr value, bool ownsHandle) : base(ownsHandle) { SetHandle(value); }
        protected override bool ReleaseHandle() { return Native.CloseHandle(handle); }
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct SecurityAttributes { public int Length; public IntPtr SecurityDescriptor; public int InheritHandle; }
    [StructLayout(LayoutKind.Sequential)]
    private struct JobBasicLimits
    {
        public long PerProcessUserTimeLimit, PerJobUserTimeLimit;
        public uint LimitFlags;
        public UIntPtr MinimumWorkingSetSize, MaximumWorkingSetSize;
        public uint ActiveProcessLimit;
        public UIntPtr Affinity;
        public uint PriorityClass, SchedulingClass;
    }
    [StructLayout(LayoutKind.Sequential)]
    private struct IoCounters
    {
        public ulong ReadOperationCount, WriteOperationCount, OtherOperationCount;
        public ulong ReadTransferCount, WriteTransferCount, OtherTransferCount;
    }
    [StructLayout(LayoutKind.Sequential)]
    private struct JobExtendedLimits
    {
        public JobBasicLimits BasicLimitInformation;
        public IoCounters IoInfo;
        public UIntPtr ProcessMemoryLimit, JobMemoryLimit, PeakProcessMemoryUsed, PeakJobMemoryUsed;
    }
    [StructLayout(LayoutKind.Sequential)]
    private struct JobAccounting
    {
        public long TotalUserTime, TotalKernelTime, ThisPeriodTotalUserTime, ThisPeriodTotalKernelTime;
        public uint TotalPageFaultCount, TotalProcesses, ActiveProcesses, TotalTerminatedProcesses;
    }
    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
    private struct StartupInfo
    {
        public int Size;
        public IntPtr Reserved, Desktop, Title;
        public uint X, Y, XSize, YSize, XCountChars, YCountChars, FillAttribute, Flags;
        public ushort ShowWindow, ReservedBytes;
        public IntPtr ReservedData, StandardInput, StandardOutput, StandardError;
    }
    [StructLayout(LayoutKind.Sequential)]
    private struct StartupInfoEx { public StartupInfo StartupInfo; public IntPtr AttributeList; }
    [StructLayout(LayoutKind.Sequential)]
    private struct ProcessInformation { public IntPtr Process, Thread; public uint ProcessId, ThreadId; }

    private static class Native
    {
        [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
        public static extern SafeKernelHandle CreateJobObjectW(IntPtr attributes, string name);
        [DllImport("kernel32.dll", SetLastError = true)]
        [return: MarshalAs(UnmanagedType.Bool)]
        public static extern bool SetInformationJobObject(SafeKernelHandle job, int informationClass, ref JobExtendedLimits information, uint length);
        [DllImport("kernel32.dll", SetLastError = true)]
        [return: MarshalAs(UnmanagedType.Bool)]
        public static extern bool QueryInformationJobObject(SafeKernelHandle job, int informationClass, out JobAccounting information, uint length, IntPtr returnedLength);
        [DllImport("kernel32.dll", SetLastError = true)]
        [return: MarshalAs(UnmanagedType.Bool)]
        public static extern bool QueryInformationJobObject(SafeKernelHandle job, int informationClass, IntPtr information, uint length, IntPtr returnedLength);
        [DllImport("kernel32.dll", SetLastError = true)]
        [return: MarshalAs(UnmanagedType.Bool)]
        public static extern bool TerminateJobObject(SafeKernelHandle job, uint exitCode);
        [DllImport("kernel32.dll", SetLastError = true)]
        [return: MarshalAs(UnmanagedType.Bool)]
        public static extern bool IsProcessInJob(SafeKernelHandle process, SafeKernelHandle job, [MarshalAs(UnmanagedType.Bool)] out bool result);
        [DllImport("kernel32.dll", SetLastError = true)]
        public static extern SafeKernelHandle OpenProcess(uint access, [MarshalAs(UnmanagedType.Bool)] bool inherit, uint pid);
        [DllImport("kernel32.dll", SetLastError = true)]
        [return: MarshalAs(UnmanagedType.Bool)]
        public static extern bool CreatePipe(out SafeFileHandle read, out SafeFileHandle write, ref SecurityAttributes attributes, uint size);
        [DllImport("kernel32.dll", SetLastError = true)]
        [return: MarshalAs(UnmanagedType.Bool)]
        public static extern bool SetHandleInformation(SafeFileHandle handle, uint mask, uint flags);
        [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
        public static extern SafeFileHandle CreateFileW(string name, uint access, uint share, ref SecurityAttributes attributes, uint disposition, uint flags, IntPtr template);
        [DllImport("kernel32.dll", SetLastError = true)]
        [return: MarshalAs(UnmanagedType.Bool)]
        public static extern bool InitializeProcThreadAttributeList(IntPtr list, int count, uint flags, ref IntPtr size);
        [DllImport("kernel32.dll", SetLastError = true)]
        [return: MarshalAs(UnmanagedType.Bool)]
        public static extern bool UpdateProcThreadAttribute(IntPtr list, uint flags, IntPtr attribute, IntPtr value, IntPtr size, IntPtr previous, IntPtr returnedSize);
        [DllImport("kernel32.dll")]
        public static extern void DeleteProcThreadAttributeList(IntPtr list);
        [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
        [return: MarshalAs(UnmanagedType.Bool)]
        public static extern bool CreateProcessW(string application, StringBuilder command, IntPtr processAttributes, IntPtr threadAttributes,
            [MarshalAs(UnmanagedType.Bool)] bool inherit, uint flags, IntPtr environment, string directory, ref StartupInfoEx startup, out ProcessInformation information);
        [DllImport("kernel32.dll", SetLastError = true)]
        public static extern uint ResumeThread(SafeKernelHandle thread);
        [DllImport("kernel32.dll", SetLastError = true)]
        public static extern uint GetCurrentThreadId();
        [DllImport("kernel32.dll", SetLastError = true)]
        public static extern SafeKernelHandle OpenThread(uint access, [MarshalAs(UnmanagedType.Bool)] bool inherit, uint id);
        [DllImport("kernel32.dll", SetLastError = true)]
        [return: MarshalAs(UnmanagedType.Bool)]
        public static extern bool WriteFile(SafeFileHandle file, byte[] buffer, uint count, out uint written, IntPtr overlapped);
        [DllImport("kernel32.dll", SetLastError = true)]
        public static extern uint GetProcessIdOfThread(SafeKernelHandle thread);
        [DllImport("kernel32.dll", SetLastError = true)]
        [return: MarshalAs(UnmanagedType.Bool)]
        public static extern bool TerminateProcess(SafeKernelHandle process, uint exitCode);
        [DllImport("kernel32.dll", SetLastError = true)]
        public static extern uint WaitForSingleObject(SafeKernelHandle handle, uint milliseconds);
        [DllImport("kernel32.dll", SetLastError = true)]
        [return: MarshalAs(UnmanagedType.Bool)]
        public static extern bool GetExitCodeProcess(SafeKernelHandle process, out uint exitCode);
        [DllImport("kernel32.dll", SetLastError = true)]
        [return: MarshalAs(UnmanagedType.Bool)]
        public static extern bool ReadFile(SafeFileHandle file, [Out] byte[] buffer, uint count, out uint read, IntPtr overlapped);
        [DllImport("kernel32.dll", SetLastError = true)]
        [return: MarshalAs(UnmanagedType.Bool)]
        public static extern bool CloseHandle(IntPtr handle);
    }
}
