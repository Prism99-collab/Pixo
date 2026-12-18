using System.IO;
using System.IO.Compression;
using System.Text.Json;
using System.Text.Json.Nodes;
using System.Windows.Media;
using System.Windows.Media.Imaging;
using System.Xml.Linq;
using DynamicNotch;
using DynamicNotch.Services;
using static DynamicNotch.Interop.Native;

internal static class CreationChecks
{
    internal static void Run(Action<bool, string> check)
    {
        static PowerService.Reading Read(byte level, byte ac, byte flags, byte saver = 0) =>
            PowerService.Reading.From(new SYSTEM_POWER_STATUS { BatteryLifePercent = level, ACLineStatus = ac, BatteryFlag = flags, SystemStatusFlag = saver });
        check(Read(44, 0, 1) is { Level: 44, Charging: false, Status: "On battery" }, "battery level from Windows");
        check(Read(80, 1, 1) is { Charging: false, Status: "Plugged in, not charging" }, "charge limit is not full");
        check(Read(100, 1, 1).Status == "Fully charged", "full battery");
        check(Read(75, 1, 9).Charging && !Read(75, 0, 9).Charging, "charge flag and AC state");
        check(Read(0, 0, 4, 1) is { Level: 0, Saver: true }, "zero is a reading");
        check(Read(100, 1, 128) is { Level: null, Absent: true }, "no fake battery on desktop");
        check(Read(255, 255, 255) is { Level: null, Absent: false, Charging: false }, "unknown battery data");
        check(Read(50, 1, 255).Status == "Plugged in" && Read(50, 255, 1).Status == "Power source unknown", "unknown flags cannot assert charging");
        check(new Settings() is { PageSlide: false, ShowBatteryTile: true, FaceHints: true, CallButtons: true, MusicCoverBg: true }, "new profile visibility defaults");
        var saved = JsonSerializer.Deserialize<Settings>("""{"PageSlide":true,"ShowBatteryTile":false,"FaceHints":false,"CallButtons":false,"MusicCoverBg":false}""");
        check(saved is { PageSlide: true, ShowBatteryTile: false, FaceHints: false, CallButtons: false, MusicCoverBg: false }, "saved choices win");
        check(CreationRequest.Target("Report.txt", "Export to Word", true) == "Report.docx" &&
              CreationRequest.Target("Budget", "Make an Excel workbook", true) == "Budget.xlsx" &&
              CreationRequest.Target("Pitch.ppt", "create a slide deck", true) == "Pitch.pptx", "Office format selection");
        check(CreationRequest.Target("Report", "convert this PDF to Word", true) == "Report.docx", "choose conversion destination");
        check(CreationRequest.Target("Guide.md", "write a markdown guide to Excel", true) == "Guide.md" &&
              CreationRequest.Target("Log.txt", "write an Excel file", false) == "Log.txt", "keep explicit text and replacement targets");
        check(CreationRequest.IsCreation("Crée une présentation") && CreationRequest.ClaimsSaved("I've saved it.") &&
              !CreationRequest.ClaimsSaved("I couldn't save the file."), "detect unverified creation claims");
        bool Throws<T>(Action act) where T : Exception { try { act(); return false; } catch (T) { return true; } }
        check(Throws<ArgumentException>(() => CreationRequest.Target("wrong.png", "save image", true)), "reject text disguised as PNG");
        check(GeneratedPicture.Size("", "9:16 phone wallpaper") == (864, 1536) &&
              GeneratedPicture.Size("square", "desktop wallpaper") == (1024, 1024), "aspect ratio priority");
        const string source = "data:image/png;base64,AAAA";
        var messages = JsonNode.Parse("""[{"role":"user","content":[{"type":"image_url","image_url":{"url":"data:image/png;base64,AAAA"}}]},{"role":"assistant","content":[{"type":"image_url","image_url":{"url":"data:image/jpeg;base64,BBBB"}}]}]""")!.AsArray();
        check(GeneratedPicture.Attachment(messages) == source && GeneratedPicture.Attachment(null) == null, "edits use original user attachment");

        var dir = Directory.CreateTempSubdirectory("pixo-output-");
        try
        {
            string Write(string name, string content)
            {
                string file = Path.Combine(dir.FullName, name);
                DocWriter.Write(file, content, false, default);
                using var package = ZipFile.OpenRead(file);
                foreach (var entry in package.Entries.Where(e => e.Name.EndsWith(".xml") || e.Name.EndsWith(".rels")))
                {
                    using var stream = entry.Open();
                    XDocument.Load(stream);
                }
                return file;
            }
            string Part(string file, string path)
            {
                using var package = ZipFile.OpenRead(file);
                using var reader = new StreamReader(package.GetEntry(path)!.Open());
                return reader.ReadToEnd();
            }
            string book = Write("Budget.xlsx", "## Budget\n|Item|Units|Unit|Amount|\n|---|---|---|---|\n|A|2|3|=B2*C2*2|\n|B|1|5|=B3*C3|\n|Total|||=SUM(D2:D3)|\nchart: column Sales");
            string sheet = Part(book, "xl/worksheets/sheet1.xml");
            check(sheet.Contains("B4*C4*2") && sheet.Contains("SUM(D4:D5)") && sheet.Contains("autoFilter ref=\"A3:D5\""), "Excel formulas and filter exclude total");
            check(Part(book, "xl/charts/chart1.xml").Contains("$D$4:$D$5"), "formula column available to chart");
            string word = Write("Brief.docx", "# Project plan\nWinter\n\n|Name|A|B|C|D|E|F|\n|---|---|---|---|---|---|---|\n|Sample||1|2|3|4|5|");
            check(Part(word, "word/document.xml").Contains("landscape") && Part(word, "word/footer1.xml").Contains("Project plan"), "wide Word table and named footer");
            string deck = Write("Pitch.pptx", "# Launch\nSpring\n\n## Metrics\n\n|Name|Value|\n|---|---|\n" +
                string.Join("\n", Enumerable.Range(1, 19).Select(i => $"|Product {i}|{i}|")) + "\n\nSpeaker notes: Discuss margin.");
            check(Part(deck, "ppt/notesSlides/notesSlide2.xml").Contains("Discuss margin.") && !Part(deck, "ppt/slides/slide2.xml").Contains("Discuss margin."), "native presenter notes");
            check(Part(deck, "ppt/slides/slide4.xml").Contains("Product 19") && Part(deck, "ppt/slides/slide4.xml").Contains("Name"), "PowerPoint repeats headings");
            byte[] original = File.ReadAllBytes(book);
            check(Throws<IOException>(() => DocWriter.Write(book, "Other", false, default)) &&
                  Throws<OperationCanceledException>(() => DocWriter.Write(book, "Test", true, new CancellationToken(true))) &&
                  Throws<InvalidDataException>(() => DocWriter.Write(book, "  ", true, default)) &&
                  original.SequenceEqual(File.ReadAllBytes(book)) && !dir.EnumerateFiles("*.tmp").Any(), "cancel, collision and empty document preserve original");

            var png = new PngBitmapEncoder();
            png.Frames.Add(BitmapFrame.Create(BitmapSource.Create(8, 96, 96, 96, PixelFormats.Bgra32, null, new byte[8 * 96 * 4], 8 * 4)));
            using var buffer = new MemoryStream();
            png.Save(buffer);
            var bytes = buffer.ToArray();
            var first = GeneratedPicture.Save(dir.FullName, @"..\sample.png", bytes, default);
            var next = GeneratedPicture.Save(dir.FullName, "sample.png", bytes, default);
            check(first.Height == 96 && first.Width == 8 && first.Path == Path.Combine(dir.FullName, "sample.png") &&
                  first.Path != next.Path && File.ReadAllBytes(first.Path).SequenceEqual(bytes), "retain full image, constrain filename and avoid collisions");
            var jpg = GeneratedPicture.Save(dir.FullName, "CON.jpg", bytes, default);
            check(Path.GetFileName(jpg.Path) == "_CON.jpg" && File.ReadAllBytes(jpg.Path)[0] == 0xff, "image conversion matches file type");
            check(Throws<Exception>(() => GeneratedPicture.Save(dir.FullName, "error.png", "invalid"u8.ToArray(), default)) &&
                  !File.Exists(Path.Combine(dir.FullName, "error.png")), "never publish invalid response as image");
        }
        finally { dir.Delete(true); }
    }
}
