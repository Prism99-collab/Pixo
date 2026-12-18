using System.IO;
using System.Text.RegularExpressions;

namespace DynamicNotch.Services;

internal static class CreationRequest
{
    const RegexOptions Match = RegexOptions.IgnoreCase | RegexOptions.CultureInvariant;
    static readonly Regex Verb = new(@"\b(make|build|draft|write|generate|design|edit|restyle|draw|paint|illustrate|prepare|create|export|convert|save|turn|put|give me|i need|cr[ée]e|fais|dessine|g[ée]n[ée]re|exporte|enregistre)\b", Match);
    static readonly Regex Format = new(@"\b(?:(?<word>word document|(?<=to )word|(?<=in )word|(?<=as )word|(?<=into )word|word file|ms word|docx?)|(?<book>excel|xlsx?|spreadsheet|workbook)|(?<deck>pptx?|power\s*point|slide\s*deck|slides|pr[ée]sentation)|(?<pdf>pdf)|(?<image>images?|pictures?|photos?|wallpapers?|drawings?|posters?|illustrations?|logos?|png|jpe?g|affiche|dessin))\b", Match);

    internal static bool IsCreation(string request) => Verb.IsMatch(request) && Format.IsMatch(request);

    internal static string Target(string path, string request, bool creating)
    {
        if (string.IsNullOrWhiteSpace(path)) throw new ArgumentException("Give the file a name.");
        var ext = Path.GetExtension(path).ToLowerInvariant();
        if (ext is ".png" or ".jpg" or ".jpeg" or ".gif" or ".webp" or ".bmp" or ".tif" or ".tiff")
            throw new ArgumentException("Use create_image for pictures. Text cannot be saved as image data.");
        if (ext is ".doc" or ".ppt" or ".xls")
        {
            if (!creating) throw new ArgumentException("Save a new copy in the modern Office format.");
            return Path.ChangeExtension(path, ext + "x");
        }
        if (creating && (ext is "" or ".txt" or ".md") && Verb.IsMatch(request) &&
            !Regex.IsMatch(request, @"\b(txt|plain text|markdown|md|csv|code|script)\b", Match))
        {
            // "Convert this PDF to Word" names both the input and the requested output.
            var destination = Regex.Match(request, @"\b(?:convert|turn|export|save)\b.*\b(?:to|into|as)\s+(?:an?\s+)?(?<target>.+)", Match);
            var formats = Format.Matches(destination.Success ? "to " + destination.Groups["target"].Value : request).Select(m => m.Groups["book"].Success ? ".xlsx" :
                m.Groups["deck"].Success ? ".pptx" : m.Groups["word"].Success ? ".docx" :
                m.Groups["pdf"].Success ? ".pdf" : "image").Distinct().ToArray();
            if (formats.Length > 1) throw new ArgumentException("Specify the output extension for each file.");
            if (formats.Length == 1)
            {
                if (formats[0] == "image") throw new ArgumentException("Use create_image for pictures.");
                return Path.ChangeExtension(path, formats[0]);
            }
        }
        return ext == "" ? path + ".txt" : path;
    }

    internal static bool ClaimsSaved(string answer) => Regex.IsMatch(answer,
        @"\b(?:i(?:['’]ve| have)?\s+(?:made|saved|created|generated|exported|attached)|(?:file|document|workbook|deck|presentation|picture|image) (?:is (?:now )?ready|(?:was |has been )?(?:saved|created|attached))|download (?:your|the)|saved (?:to|as))\b|^\s*done[.!]", Match);
}
