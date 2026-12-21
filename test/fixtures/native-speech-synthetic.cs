using System;
using System.IO;
using System.Globalization;
using System.Speech.Synthesis;

// Create an offline deterministic input for the original helper and native SAPI.
class SyntheticSpeech {
    static int Main(string[] args) {
        if (args.Length != 1 || !Path.IsPathRooted(args[0]) || File.Exists(args[0])) return 2;
        using (var speaker = new SpeechSynthesizer()) {
            var voices = speaker.GetInstalledVoices(new CultureInfo("en-US"));
            if (voices.Count == 0) return 3;
            speaker.SelectVoice(voices[0].VoiceInfo.Name);
            speaker.SetOutputToWaveFile(args[0]);
            speaker.Speak("The red folder is on the table.");
        }
        return 0;
    }
}
