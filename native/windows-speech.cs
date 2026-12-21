using System;
using System.Diagnostics;
using System.Globalization;
using System.Runtime.InteropServices;
using System.Speech.Recognition;
using System.Threading;
using System.Web.Script.Serialization;

// Fixed-purpose local dictation. No network, workspace access, or audio storage.
class MuseBenchSpeech {
  [DllImport("user32.dll")] static extern IntPtr GetForegroundWindow();
  [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr window, out uint processId);
  static bool NativeForeground(long window, uint owner) {
    if (window <= 0 || owner == 0) return false;
    IntPtr hwnd = new IntPtr(window); uint actual;
    return GetForegroundWindow() == hwnd && GetWindowThreadProcessId(hwnd, out actual) != 0 && actual == owner;
  }
  static readonly object outputLock = new object();
  static void Emit(object value) { lock(outputLock) { Console.WriteLine(new JavaScriptSerializer().Serialize(value)); Console.Out.Flush(); } }
  static int Main(string[] args) {
    Console.OutputEncoding = new System.Text.UTF8Encoding(false);
    var installed = SpeechRecognitionEngine.InstalledRecognizers();
    if (installed.Count == 0) { Emit(new {kind="error",code="language"}); return 1; }
    var info = installed[0];
    foreach(var candidate in installed) if(candidate.Culture.Equals(CultureInfo.CurrentUICulture)) { info=candidate; break; }
    if(args.Length==1 && args[0]=="--probe") { Emit(new {available=true,language=info.Culture.Name}); return 0; }
    bool wave=args.Length==2 && args[0]=="--wave";
    bool native=args.Length==5 && args[0]=="--native-parent" && args[2]=="--native-window";
    int parentId=0; uint windowOwner=0; long window=0;
    if(native && (!int.TryParse(args[1],out parentId) || parentId<=0 || !uint.TryParse(args[3],out windowOwner) || !long.TryParse(args[4],out window) || window<=0)) return 2;
    if(!wave && !native && (args.Length!=2 || args[0]!="--parent" || !int.TryParse(args[1],out parentId) || parentId<=0)) return 2;
    if(!wave) {
      var parent=Process.GetProcessById(parentId);
      var watcher=new Thread(()=>{try{parent.WaitForExit();}catch{} Environment.Exit(0);});watcher.IsBackground=true;watcher.Start();
    }
    try {
      using(var engine=new SpeechRecognitionEngine(info)) using(var done=new ManualResetEvent(false)) {
        engine.LoadGrammar(new DictationGrammar());
        engine.SpeechRecognized+=(s,e)=>{ if(!string.IsNullOrWhiteSpace(e.Result.Text)) Emit(new {kind="text",text=e.Result.Text}); };
        engine.RecognizeCompleted+=(s,e)=>done.Set();
        if(wave) engine.SetInputToWaveFile(args[1]);
        else {
          if(native && !NativeForeground(window,windowOwner)) { Emit(new {kind="error",code="foreground"}); return 1; }
          engine.SetInputToDefaultAudioDevice();
        }
        engine.RecognizeAsync(RecognizeMode.Multiple);
        Emit(new {kind="listening",language=info.Culture.Name});
        if(!wave) {
          var input=new Thread(()=>{try{Console.ReadLine();engine.RecognizeAsyncStop();}catch{} });input.IsBackground=true;input.Start();
        }
        if(!done.WaitOne(TimeSpan.FromSeconds(90))) { engine.RecognizeAsyncStop(); done.WaitOne(2500); }
        engine.RecognizeAsyncCancel();
        Emit(new {kind="done"});
      }
      return 0;
    } catch { Emit(new {kind="error",code="microphone"}); return 1; }
  }
}
