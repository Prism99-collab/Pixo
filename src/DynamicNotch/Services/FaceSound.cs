namespace DynamicNotch.Services;

/// <summary>
/// The face's little voice. Every feeling it shows has its own sound, said in tiny syllables with real vowel colour
/// (a voice-like tone shaped by two formants, the way a mouth shapes "a", "i", "o"):
///  hello "hi-ii!", happy "he-he-he", love a warm "awww", surprised "oh!", proud / done "ta-daa", annoyed "hmph",
///  tired a breathy sigh, wink "tsk", dizzy a wobbly "wooo", a yawn, a poke ("eep!", "oof", "bip"), thinking "hmm".
/// Each time it's said a little differently (pitch and pace vary), so it never sounds like a recording.
/// Neon says the same things in the same voice with a synth tint and a light digital grain.
/// Its voice is small and bright: a round tone whose upper harmonics colour each vowel, a soft tick of air to start
/// each syllable, then the same finish as the interface sounds (nothing below ~250 Hz, a little room). Made in code
/// (no sound files), ahead of time on a background thread, and mixed with the other sounds (<see cref="SoundOut"/>).
/// </summary>
public static class FaceSound
{
    /// <summary>Off in the preferences ("Face sounds").</summary>
    public static bool Enabled { get; set; } = true;

    /// <summary>Preferences → Sounds: how loud (1 = as made), its voice ("look" follows the face's look, "warm" always
    /// the round one, "robot" always Neon's), and the feelings it keeps quiet about.</summary>
    public static float Volume { get; set; } = 1f;
    public static string Voice { get; set; } = "look";
    public static HashSet<string> Off { get; set; } = new();

    /// <summary>The feelings it has a sound for, in the order the preferences list them.</summary>
    public static IReadOnlyList<string> Feelings => All;

    const int Rate = SoundOut.Rate, Variants = 3;
    static readonly Dictionary<(string, bool, int), short[]> Made = new();
    static readonly object Gate = new();
    static readonly Random Rand = new();

    record struct Syl(char V, double F0, double F1, double Ms, double Mid = 0, double Vib = 0, double VibHz = 6, double Breath = 0, double Gap = 0, double Vol = 1, char V2 = '\0');

    static Syl[] Words(string what, int variant) => what switch
    {
        "hello" or "wave" => new Syl[] { new('i', 560, 760, 85, Gap: 26), new('i', 760, 900, 175, Mid: 1040, Vib: .02, VibHz: 7) },
        "happy" => new Syl[] { new('e', 720, 740, 48, Gap: 22), new('e', 800, 820, 48, Gap: 22), new('e', 880, 980, 72) },
        "love" => new Syl[] { new('a', 560, 520, 430, Mid: 780, Vib: .035, VibHz: 6, V2: 'o') },
        "surprised" => new Syl[] { new('o', 420, 920, 135) },
        "proud" => new Syl[] { new('a', 520, 540, 80, Gap: 32), new('a', 700, 820, 230, Mid: 880, Vib: .02, V2: 'i') },
        "done" => new Syl[] { new('a', 640, 660, 70, Gap: 26), new('i', 960, 1120, 170, Vib: .015) },
        "annoyed" => new Syl[] { new('u', 300, 210, 150, Breath: .18, Gap: 10), new('m', 210, 190, 70, Vol: .7) },
        "tired" => new Syl[] { new('a', 400, 240, 380, Breath: .4) },
        "wink" => new Syl[] { new('i', 1000, 1320, 62) },
        "dizzy" => new Syl[] { new('o', 640, 300, 640, Vib: .09, VibHz: 8) },
        "yawn" => new Syl[] { new('a', 330, 260, 780, Mid: 560, Breath: .28, V2: 'o') },
        "poke" => (variant % 3) switch
        {
            0 => new Syl[] { new('i', 900, 1220, 70) },               // eep!
            1 => new Syl[] { new('o', 430, 320, 95, Breath: .1) },    // oof
            _ => new Syl[] { new('e', 760, 920, 58) },                // bip
        },
        "sad" => new Syl[] { new('o', 440, 300, 360, Vib: .03, VibHz: 5) },                                  // "aww…"
        "alert" => new Syl[] { new('a', 620, 940, 95) },                                                      // "ah!"
        "excited" => new Syl[] { new('i', 760, 780, 55, Gap: 26), new('i', 900, 920, 55, Gap: 26), new('i', 1060, 1180, 90) }, // "wee-ee-ee"
        "gulp" => new Syl[] { new('u', 300, 220, 70, Gap: 45), new('m', 280, 300, 110, Vol: .7) },            // "gulp. mm"
        "overload" => new Syl[] { new('o', 700, 260, 680, Vib: .11, VibHz: 9, Breath: .15) },                  // a sparking wobble
        "think" => new Syl[] { new('m', 260, 270, 320, Mid: 300, Vol: .6) },
        "sleep" => new Syl[] { new('m', 200, 170, 420, Breath: .3, Vol: .45) },
        _ => Array.Empty<Syl>(),
    };

    static readonly string[] All = { "hello", "happy", "love", "surprised", "proud", "done", "annoyed", "tired", "wink", "dizzy", "yawn", "poke", "think", "sleep", "sad", "alert", "excited", "gulp", "overload" };

    /// <summary>Makes every sound ahead of time (a fraction of a second, off the screen's thread), and opens the device.</summary>
    /// <summary>
    /// Its sounds made ahead of time, only for the look in use (the other look's are made the first time they're needed),
    /// a while after start and on one quiet low-priority thread: the PC is busiest just after it starts.
    /// </summary>
    public static void Warm(bool neon, int afterMs = 12_000) => Services.Quiet.Later(afterMs, () =>
    {
        neon = VoiceOf(neon);
        foreach (var w in All)
            for (int v = 0; v < Variants; v++) Get(w, neon, v);
    });

    /// <summary>Says how it feels (a feeling's name: "happy", "love", "poke"...). Nothing for one it has no sound for.</summary>
    public static void Say(string what, bool neon)
    {
        if (!Enabled) return;
        string w = what.ToLowerInvariant() == "wave" ? "hello" : what.ToLowerInvariant();
        if (Off.Contains(w)) return;
        neon = VoiceOf(neon);
        long now = Environment.TickCount64;
        lock (Gate)
        {
            // the same feeling twice within a breath is said once (two different ones both play, mixed)
            if (w == _lastWord && now - _lastAt < 120) return;
            _lastWord = w;
            _lastAt = now;
        }
        int variant = Rand.Next(Variants);
        short[]? ready;
        lock (Gate) Made.TryGetValue((w, neon, variant), out ready);
        if (ready != null) { SoundOut.Play(ready, Volume); return; } // made ahead: it starts right now
        Task.Run(() => { try { var pcm = Get(w, neon, variant); if (pcm.Length > 0) SoundOut.Play(pcm, Volume); } catch { } });
    }

    static bool VoiceOf(bool neon) => Voice switch { "warm" => false, "robot" => true, _ => neon };

    /// <summary>A feeling said from the preferences to hear it, whatever is on or off.</summary>
    public static void Preview(string what, bool neon)
    {
        neon = VoiceOf(neon);
        int variant = Rand.Next(Variants);
        Task.Run(() => { try { var pcm = Get(what, neon, variant); if (pcm.Length > 0) SoundOut.Play(pcm, Volume); } catch { } });
    }

    static string _lastWord = "";
    static long _lastAt;

    static short[] Get(string what, bool neon, int variant)
    {
        lock (Gate) if (Made.TryGetValue((what, neon, variant), out var have)) return have;
        var made = Make(Words(what, variant), neon, variant);
        lock (Gate) Made[(what, neon, variant)] = made;
        return made;
    }

    // the vowels as two resonances of the mouth (formants, in Hz), a small creature's: a little higher than a person's
    static (double F1, double F2) Formants(char v) => v switch
    {
        'a' => (980, 1500), 'e' => (640, 2250), 'i' => (420, 2700), 'o' => (620, 1050), 'u' => (430, 900), _ => (330, 1400), // 'm': a hum
    };

    static short[] Make(Syl[] syls, bool neon, int variant)
    {
        if (syls.Length == 0) return Array.Empty<short>();
        // close to its natural pitch (warm, not chipmunk), each variant a hair different in pitch and pace
        double pitch = variant switch { 0 => 1.0, 1 => 1.06, _ => 0.95 }, pace = variant switch { 0 => 1.0, 1 => .95, _ => 1.06 };
        var buf = new List<float>();
        var noise = new Random(variant * 31 + 7);
        double ph = 0, drift = 0, lastF = 0;
        for (int si = 0; si < syls.Length; si++)
        {
            var s = syls[si];
            int n = (int)(s.Ms * pace / 1000 * Rate);
            var (a1, a2) = Formants(s.V);
            var (b1, b2) = Formants(s.V2 == '\0' ? s.V : s.V2);
            double prevNoise = 0, lp = 0;
            for (int i = 0; i < n; i++)
            {
                double t = (double)i / n;
                double f = s.Mid > 0
                    ? (t < 0.5 ? s.F0 * Math.Pow(s.Mid / s.F0, t / 0.5) : s.Mid * Math.Pow(s.F1 / s.Mid, (t - 0.5) / 0.5))
                    : s.F0 * Math.Pow(s.F1 / s.F0, t);
                // legato: the first few ms glide from where the last syllable ended
                if (lastF > 0 && i < Rate * .018) f = lastF + (f - lastF) * (i / (Rate * .018));
                // a living voice: a slow tiny drift, and vibrato that blooms only in the second half
                drift += (noise.NextDouble() - .5) * .0004; drift *= .999;
                double vib = s.Vib * Math.Clamp((t - .35) / .4, 0, 1);
                f *= pitch * (1 + drift + vib * Math.Sin(2 * Math.PI * s.VibHz * i / Rate));
                ph += 2 * Math.PI * f / Rate;
                double v = 0;
                // Neon: the same warm voice with a touch of synth under it (a soft square, odd harmonics) and a light grain
                // at the end; a small robot, never a harsh one
                if (neon)
                    for (int k = 1; k <= 7; k += 2) if (k * f < 6000) v += .3 * Math.Sin(k * ph) / (k * 1.5);
                {
                    // a round source (harmonics falling gently) shaped by the mouth's two resonances
                    double F1 = a1 + (b1 - a1) * t, F2 = a2 + (b2 - a2) * t, B1 = 150, B2 = 260;
                    for (int k = 1; k <= 12; k++)
                    {
                        double fk = k * f;
                        if (fk > 6000) break;
                        double g = 1 / Math.Pow(k, 1.15) * (0.25 + 1 / (1 + Math.Pow((fk - F1) / B1, 2)) + .6 / (1 + Math.Pow((fk - F2) / B2, 2)));
                        v += g * Math.Sin(k * ph);
                    }
                    v *= .7;
                }
                // breath: soft, low-passed air (warm, never a hiss), a little in every sound and more where it sighs
                double x = noise.NextDouble() * 2 - 1;
                lp += (x - lp) * .18;
                v += (s.Breath * .9 + .04) * (lp - prevNoise * .6);
                prevNoise = lp;
                double env = Math.Pow(Math.Min(1, i / (Rate * 0.014)), 1.3) * (t < 0.62 ? 1 : Math.Pow((1 - t) / 0.38, 1.5)); // a soft start, a gentle fade
                buf.Add((float)(v * env * s.Vol));
                lastF = f / pitch;
            }
            // a short breath between syllables (shorter than before: they flow into each other)
            for (int i = 0; i < (int)(s.Gap * .7 * pace / 1000 * Rate); i++) buf.Add(0);
        }
        if (neon) for (int i = 0; i < buf.Count; i++) buf[i] = (float)(buf[i] * .6 + Math.Round(buf[i] * 64) / 64 * .4); // its fine grain, blended in
        return SoundOut.Finish(buf.ToArray(), neon ? 0.12 : 0.14);
    }
}
