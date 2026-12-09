using System.Windows;
using System.Windows.Controls;
using System.Windows.Controls.Primitives;
using System.Windows.Input;
using DynamicNotch.Services;

namespace DynamicNotch;

/// <summary>Preferences → Sounds: which kinds play, how loud, the set and the face's voice, and every sound on its own.</summary>
public partial class PreferencesWindow
{
    /// <summary>Every interface sound the user can hear (Sfx's cues, and the two ticks), with what it's for.</summary>
    static readonly (string Key, string Name, string Desc)[] UiSoundList =
    {
        ("Tap", "Tap", "Most buttons"),
        ("Press", "Press", "A page's main button"),
        ("Pick", "Pick", "Choosing something"),
        ("On", "Switch on", "Something turned on"),
        ("Off", "Switch off", "Something turned off"),
        ("Copy", "Copy", "Something copied"),
        ("Pin", "Pin", "Something pinned"),
        ("Unpin", "Unpin", "Something unpinned"),
        ("Eat", "Delete", "One thing removed"),
        ("Clear", "Clear all", "A whole list removed"),
        ("Done", "Done", "Something finished"),
        ("Oops", "Oops", "Something went wrong"),
        ("Nothing", "Nothing found", "A search with no result"),
        ("Snap", "Screenshot", "A picture of the screen"),
        ("Open", "Open", "A link or a window opened"),
        ("Love", "Love", "A favourite, a colour you like"),
        ("Spin", "New look", "A new theme or look"),
        ("Hush", "Hush", "Alerts quiet, a mute"),
        ("Start", "Timer start", "The timer starts"),
        ("Pause", "Timer pause", "The timer pauses"),
        ("Reset", "Timer reset", "The timer goes back to zero"),
        ("Timer", "Timer done", "The timer's alarm"),
        ("Wheel", "Wheel", "Turning a value"),
        ("Scroll", "Scroll", "Moving through a list"),
    };

    /// <summary>The face's feelings that have a sound (FaceSound's words), with their names.</summary>
    static readonly Dictionary<string, string> FaceSoundNames = new()
    {
        ["hello"] = "Hello", ["happy"] = "Happy", ["love"] = "Love", ["surprised"] = "Surprised", ["proud"] = "Proud",
        ["done"] = "Done", ["annoyed"] = "Annoyed", ["tired"] = "Tired", ["wink"] = "Wink", ["dizzy"] = "Dizzy",
        ["yawn"] = "Yawn", ["poke"] = "Poke", ["think"] = "Thinking", ["sleep"] = "Asleep", ["sad"] = "Sad",
        ["alert"] = "Alert", ["excited"] = "Excited", ["gulp"] = "Gulp", ["overload"] = "Overload",
    };

    void SoundsSection()
    {
        void Apply() { _notch.ApplySounds(); }

        Label(Loc.T("What plays"));
        Card(Rows().Where(r => r.Sec == Sec.Sounds));

        Label(Loc.T("How loud"));
        var loud = new StackPanel();
        loud.Children.Add(PercentSlider(Loc.T("Interface sounds"), 0, 200, _s.UiVolume, n => { _s.UiVolume = n; Apply(); }));
        loud.Children.Add(Divider());
        loud.Children.Add(PercentSlider(Loc.T("Face sounds"), 0, 200, _s.FaceVolume, n => { _s.FaceVolume = n; Apply(); }));
        loud.Children.Add(Divider());
        loud.Children.Add(PercentSlider(Loc.T("Typing sounds"), 0, 200, _s.TypingVolume, n => { _s.TypingVolume = n; Apply(); }));
        _content.Children.Add(CardOf(loud));

        Label(Loc.T("Their sound"));
        Choice(Loc.T("Sound set"), new[] { ("theme", Loc.T("Theme's")), ("soft", Loc.T("Soft")), ("warm", Loc.T("Warm")), ("synth", Loc.T("Synth")) },
            () => _s.SoundKit, v => { _s.SoundKit = v; Apply(); _notch.PrefPreviewSound("Pick"); },
            desc: Loc.T("Soft: recorded taps and bells. Warm: mallets and bells made by Pixo. Synth: an 80s synth. Theme's: Synth with Dusk, Soft with the others"));
        Choice(Loc.T("Face's voice"), new[] { ("look", Loc.T("Its look's")), ("warm", Loc.T("Warm")), ("robot", Loc.T("Robot")) },
            () => _s.FaceVoice, v => { _s.FaceVoice = v; Apply(); _notch.PrefPreviewSound("face:hello"); },
            desc: Loc.T("Its look's: Robot with Neon, Warm with the others"));
        Choice(Loc.T("Alert sound"), NotificationSoundService.Choices.Select(c => (c.Key, Loc.T(c.Name))).ToArray(),
            () => _s.AlertSound, v => { _s.AlertSound = v; _notch.PrefPlayAlert(v); }, desc: Loc.T("Messages, reminders and finished answers"));

        Label(Loc.T("Each sound"));
        Note(Loc.T("Play one to hear it. Switch off the ones you'd rather not hear"), top: -4);
        _content.Children.Add(CardOf(SoundGrid(UiSoundList.Select(x => (x.Key, x.Name, x.Desc)))));
        Label(Loc.T("The face's sounds"));
        _content.Children.Add(CardOf(SoundGrid(FaceSound.Feelings.Where(FaceSoundNames.ContainsKey).Select(w => ("face:" + w, FaceSoundNames[w], "")))));
    }

    /// <summary>Sounds two to a row: a play button, the name (and what it's for), a switch.</summary>
    UIElement SoundGrid(IEnumerable<(string Key, string Name, string Desc)> sounds)
    {
        var grid = new UniformGrid { Columns = 2, Margin = new Thickness(0, 4, 0, 4) };
        foreach (var (key, name, desc) in sounds)
        {
            var g = new Grid { MinHeight = desc.Length > 0 ? 52 : 44, Background = System.Windows.Media.Brushes.Transparent, Cursor = Cursors.Hand };
            g.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(48) });
            g.ColumnDefinitions.Add(new ColumnDefinition());
            g.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
            var play = IconButton("", "Play", () => _notch.PrefPreviewSound(key));
            play.HorizontalAlignment = HorizontalAlignment.Center;
            play.VerticalAlignment = VerticalAlignment.Center;
            AutomationName(play, Loc.T("Play") + " " + Loc.T(name));
            g.Children.Add(play);
            var text = new StackPanel { VerticalAlignment = VerticalAlignment.Center, Margin = new Thickness(0, 6, 12, 6) };
            text.Children.Add(new TextBlock { Text = Loc.T(name), FontSize = 13, FontWeight = FontWeights.Medium, TextTrimming = TextTrimming.CharacterEllipsis });
            if (desc.Length > 0) text.Children.Add(new TextBlock { Text = Loc.T(desc), FontSize = 11.5, Foreground = Dim, TextTrimming = TextTrimming.CharacterEllipsis, Margin = new Thickness(0, 2, 0, 0) });
            Grid.SetColumn(text, 1);
            g.Children.Add(text);
            var sw = new ToggleButton { Style = _switch, IsChecked = !_s.SoundsOff.Contains(key), VerticalAlignment = VerticalAlignment.Center, Margin = new Thickness(0, 0, 14, 0) };
            AutomationName(sw, Loc.T(name));
            sw.Click += (_, _) =>
            {
                _s.SoundsOff.Remove(key);
                if (sw.IsChecked != true) _s.SoundsOff.Add(key);
                _s.Save();
                _notch.ApplySounds();
                if (sw.IsChecked == true) _notch.PrefPreviewSound(key); // back on: heard once
                Saved();
            };
            Grid.SetColumn(sw, 2);
            g.Children.Add(sw);
            g.MouseLeftButtonUp += (_, e) =>
            {
                if (e.OriginalSource is DependencyObject d && (FindUp<ToggleButton>(d) || FindUp<Button>(d))) return;
                sw.IsChecked = !(sw.IsChecked == true);
                sw.RaiseEvent(new RoutedEventArgs(ButtonBase.ClickEvent));
            };
            grid.Children.Add(g);
        }
        return grid;
    }
}
