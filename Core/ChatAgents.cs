using System.Net;
using System.Net.Http;
using System.Net.Sockets;
using System.Runtime.InteropServices;
using System.Text;
using System.Text.Json;
using System.Text.Json.Nodes;

namespace Wyspa.Core;

/// <summary>Agenci czatu: porządkowanie listy, adresy serwerów i sprawdzanie połączenia. Zasady i wartości domyślne te same co w featherdeck-rs/src/chat/agent.rs.</summary>
public static class ChatAgents
{
    public static List<ChatAgent> Defaults() => new()
    {
        new() { Id = "gemma", Name = "Gemma", Kind = "ollama", Model = "gemma4:12b" },
        new() { Id = "claude", Name = "Claude", Kind = "claude", Model = "haiku" },
    };

    public static List<ChatAgent> Normalize(List<ChatAgent> list)
    {
        static string Cut(string s, int max) => string.Concat(s.Trim().EnumerateRunes().Take(max));
        var all = new List<ChatAgent>();
        foreach (var a in list)
        {
            string? label = Label(a.Kind = a.Kind.Trim());
            if (label == null) continue;
            bool Used(string id) => all.Any(o => o.Id == id);
            if (a.Id.Length is 0 or > 40 || !a.Id.All(c => char.IsAsciiLetterOrDigit(c) || c == '-') || Used(a.Id))
                a.Id = Enumerable.Range(all.Count + 1, 1000).Select(n => $"agent-{n}").First(n => !Used(n));
            a.Model = Cut(a.Model, 200);
            a.Name = new[] { Cut(a.Name, 40), Cut(a.Model, 40), label }.First(n => n != "");
            a.Url = Base(Cut(Address(a.Url), 500));
            a.Prompt = Cut(a.Prompt, 2000);
            all.Add(a);
        }
        return all.Count > 0 ? all : Defaults();
    }

    public static string? Label(string kind) => kind switch { "ollama" => "Ollama", "claude" => "Claude", "openai" => "OpenAI", _ => null };

    /// <summary>Adres, który wolno zapisać: po „?”, „#” albo przed „@” bywa wklejony klucz, a ten nie może trafić do settings.json.</summary>
    public static string Address(string url) => url.IndexOfAny(['?', '#', '@']) >= 0 ? "" : url.Trim();

    /// <summary>Adres bazowy także wtedy, gdy ktoś wkleił pełny adres zapytania.</summary>
    static string Base(string url)
    {
        const string tail = "/chat/completions";
        url = url.TrimEnd('/');
        return (url.EndsWith(tail, StringComparison.Ordinal) ? url[..^tail.Length] : url).TrimEnd('/');
    }

    /// <summary>Serwer z adresu bazowego albo null i powód. Bez szyfrowania tylko do tego komputera i sieci domowej, i to po adresie IP.</summary>
    public static ChatServer? Server(string url, out string error)
    {
        error = Loc.T("Enter a full address, for example https://api.openai.com/v1.");
        if (!Uri.TryCreate(Base(url.Trim()), UriKind.Absolute, out var u) || u.Scheme is not ("http" or "https") || u.Host == "" || !u.Host.All(char.IsAscii)) return null;
        error = Loc.T("The address can't contain a password, “@”, “?” or “#”. The API key has its own field.");
        if (Address(url) == "") return null;
        bool here = u.Host == "localhost", near = here;
        if (IPAddress.TryParse(u.DnsSafeHost, out var ip))
        {
            if (ip.IsIPv4MappedToIPv6) ip = ip.MapToIPv4();
            here = IPAddress.IsLoopback(ip);
            var b = ip.GetAddressBytes();
            near = here || (ip.AddressFamily == AddressFamily.InterNetwork
                ? b[0] == 10 || b[0] == 172 && b[1] is >= 16 and < 32 || b[0] == 192 && b[1] == 168 || b[0] == 169 && b[1] == 254
                : ip.IsIPv6UniqueLocal || ip.IsIPv6LinkLocal);
        }
        error = Loc.T("Use https:// for servers on the internet. Plain http:// works only on this PC and in your home network (IP address).");
        if (u.Scheme == "http" && !near) return null;
        error = "";
        return new(u, here, near);
    }

    /// <summary>Gdzie trafiają wiadomości, jednym zdaniem.</summary>
    public static string About(ChatAgent a) => a.Kind switch
    {
        "ollama" when a.Model.EndsWith("cloud", StringComparison.Ordinal) => Loc.T("Runs on Ollama's servers, not on this PC."),
        "ollama" => Loc.T("Runs on this PC. Nothing leaves it."),
        "claude" => Loc.T("Messages go to Anthropic through Claude Code and use your subscription."),
        _ => Server(a.Url, out string error) is not { } s ? error
            : s.Here ? Loc.F("Runs on this PC ({0}:{1}).", s.Uri.Host, s.Uri.Port)
            : s.Near ? Loc.F("Messages go to {0} in your home network.", s.Uri.Host)
            : Loc.F("Messages go to {0}.", s.Uri.Host),
    };

    /// <summary>Modele zainstalowane w Ollamie; null, gdy Ollama nie odpowiada.</summary>
    public static async Task<List<string>?> OllamaModels()
    {
        try
        {
            using var http = Client(near: true, seconds: 5);
            var list = JsonNode.Parse(await http.GetStringAsync("http://127.0.0.1:11434/api/tags"))?["models"]?.AsArray();
            return list?.Select(m => m?["name"]?.GetValue<string>()).OfType<string>().Order(StringComparer.OrdinalIgnoreCase).ToList() ?? new();
        }
        catch (Exception ex) when (Expected(ex)) { return null; }
    }

    /// <summary>Czy agent odpowie, z powodem, gdy nie. Serwer dostaje krótką wiadomość próbną, bo lista modeli bywa jawna i nie sprawdza klucza.</summary>
    public static async Task<(bool Ok, string Text)> Check(ChatAgent a)
    {
        string model = a.Model.Trim();
        if (a.Kind == "claude") return await CheckClaude();
        if (model == "") return (false, Loc.T("Choose a model first."));
        if (a.Kind == "ollama")
        {
            var models = await OllamaModels();
            if (models == null) return (false, Loc.T("Ollama is not running. Start it and try again."));
            return models.Contains(model) || models.Contains(model + ":latest") ? (true, Loc.T("Ollama is running and has this model."))
                : (false, Loc.F("Ollama is running, but it doesn't have {0}. Get it with: ollama pull {0}", model));
        }
        return Server(a.Url, out string error) is { } s ? await CheckServer(s, model, ChatKeys.Read(a.Id, s.Origin)) : (false, error);
    }

    internal static async Task<(bool Ok, string Text)> CheckServer(ChatServer s, string model, string? key)
    {
        string host = s.Uri.Host;
        // Serwer potrafi powtórzyć w błędzie klucz, który dostał.
        string Hide(string text) => key == null ? text : text.Replace(key, "•••");
        try
        {
            using var http = Client(s.Near, seconds: 60);
            var body = new JsonObject { ["model"] = model, ["messages"] = new JsonArray(new JsonObject { ["role"] = "user", ["content"] = "Reply with OK." }) };
            using var ask = new HttpRequestMessage(HttpMethod.Post, s.Uri.AbsoluteUri.TrimEnd('/') + "/chat/completions")
            {
                Content = new StringContent(body.ToJsonString(), Encoding.UTF8, "application/json"),
            };
            if (key != null) ask.Headers.TryAddWithoutValidation("Authorization", "Bearer " + key);
            using var answer = await http.SendAsync(ask);
            string text = await answer.Content.ReadAsStringAsync();
            int code = (int)answer.StatusCode;
            JsonNode? json = null;
            try { json = JsonNode.Parse(text); } catch (JsonException) { /* np. strona HTML */ }
            if (json is JsonArray { Count: > 0 } list) json = list[0]; // Gemini
            var o = json as JsonObject;
            string said = ((o?["error"] as JsonObject)?["message"] ?? o?["error"]) is JsonValue v && v.TryGetValue(out string? m) ? m : "";
            said = Hide(said); // przed ucięciem, bo uciętego klucza nie dałoby się rozpoznać
            if (said.Length > 300) said = said[..300];
            if (code == 200 && o?["choices"] is JsonArray) return (true, Loc.F("{0} answered.", host));
            return (false, code switch
            {
                401 or 403 when key == null => Loc.F("{0} needs an API key.", host),
                401 => Loc.F("{0} rejected the API key.", host),
                200 => Loc.F("{0} answered, but not like an OpenAI-compatible server. Check the address; it usually ends with /v1.", host),
                404 when said == "" => Loc.F("{0} doesn't know this address or model. The address usually ends with /v1.", host),
                _ => said == "" ? Loc.F("{0}: error {1}", host, code) : $"{host}: {said}",
            });
        }
        catch (TaskCanceledException) { return (false, Loc.F("{0} is not answering.", host)); }
        catch (Exception ex) when (Expected(ex)) { return (false, Hide(Loc.F("Can't connect to {0}: {1}", host, (ex.InnerException ?? ex).Message))); }
    }

    static async Task<(bool, string)> CheckClaude()
    {
        string exe = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.UserProfile), @".local\bin\claude.exe");
        var start = new System.Diagnostics.ProcessStartInfo(File.Exists(exe) ? exe : "claude.exe", "auth status") { UseShellExecute = false, CreateNoWindow = true, RedirectStandardOutput = true };
        try
        {
            using var p = System.Diagnostics.Process.Start(start)!;
            using var limit = new System.Threading.CancellationTokenSource(TimeSpan.FromSeconds(20));
            try
            {
                string text = await p.StandardOutput.ReadToEndAsync(limit.Token);
                return JsonNode.Parse(text)?["loggedIn"]?.GetValue<bool>() == true ? (true, Loc.T("Claude Code is installed and signed in."))
                    : (false, Loc.T("Claude Code is installed, but not signed in. Open a terminal and run: claude"));
            }
            catch (OperationCanceledException) { p.Kill(true); return (false, Loc.T("Claude Code is not answering.")); }
        }
        catch (System.ComponentModel.Win32Exception) { return (false, Loc.T("Claude Code is not installed (claude.exe not found).")); }
        catch (Exception ex) when (Expected(ex)) { return (false, Loc.T("Claude Code answered in an unknown way. Try updating it.")); }
    }

    // Bez przekierowań: klucz z nagłówka poszedłby pod inny adres.
    static HttpClient Client(bool near, int seconds) => new(new HttpClientHandler { AllowAutoRedirect = false, UseCookies = false, UseProxy = !near })
        { Timeout = TimeSpan.FromSeconds(seconds), MaxResponseContentBufferSize = 1 << 20 };

    static bool Expected(Exception ex) => ex is HttpRequestException or TaskCanceledException or JsonException or InvalidOperationException or FormatException;
}

/// <param name="Here">Ten komputer.</param>
/// <param name="Near">Ten komputer albo sieć domowa.</param>
public sealed record ChatServer(Uri Uri, bool Here, bool Near)
{
    /// <summary>Właściciel klucza API; ten sam zapis ma wyspa (`Server::origin`).</summary>
    public string Origin => $"{Uri.Scheme}://{Uri.DnsSafeHost}:{Uri.Port}";
}

/// <summary>Klucze API w Menedżerze poświadczeń Windows. Nigdy nie trafiają do settings.json ani do dziennika.</summary>
public static class ChatKeys
{
    static string Target(string id) => $"Featherdeck.Chat{Store.Suffix}:{id}";

    /// <summary>Klucz tylko dla serwera, dla którego go podano: po zmianie adresu agenta nie może pójść gdzie indziej.</summary>
    public static string? Read(string id, string origin)
    {
        if (!CredRead(Target(id), 1, 0, out nint found)) return null;
        try
        {
            var c = Marshal.PtrToStructure<CREDENTIAL>(found);
            return c.UserName == origin && c.Size > 0 ? Marshal.PtrToStringUni(c.Blob, (int)c.Size / 2) : null;
        }
        finally { CredFree(found); }
    }

    /// <summary>false = Windows odmówił albo klucz ma znaki, których nie wolno wstawić do nagłówka.</summary>
    public static bool Save(string id, string origin, string key)
    {
        if (key.Length is 0 or > 1000 || !key.All(c => c is > ' ' and < (char)127)) return false;
        nint blob = Marshal.StringToCoTaskMemUni(key);
        try
        {
            var c = new CREDENTIAL
            {
                Type = 1 /*GENERIC*/, TargetName = Target(id), UserName = origin, Blob = blob, Size = (uint)key.Length * 2,
                Persist = Store.Suffix == "" ? 2u /*LOCAL_MACHINE*/ : 1u /*SESSION*/,
            };
            return CredWrite(ref c, 0);
        }
        finally { Marshal.ZeroFreeCoTaskMemUnicode(blob); }
    }

    public static void Delete(string id) => CredDelete(Target(id), 1, 0);

    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
    struct CREDENTIAL
    {
        public uint Flags, Type;
        public string TargetName;
        public string? Comment;
        public System.Runtime.InteropServices.ComTypes.FILETIME LastWritten;
        public uint Size;
        public nint Blob;
        public uint Persist, AttributeCount;
        public nint Attributes;
        public string? TargetAlias, UserName;
    }

    [DllImport("advapi32.dll", EntryPoint = "CredReadW", CharSet = CharSet.Unicode)] static extern bool CredRead(string target, uint type, uint flags, out nint credential);
    [DllImport("advapi32.dll", EntryPoint = "CredWriteW", CharSet = CharSet.Unicode)] static extern bool CredWrite(ref CREDENTIAL credential, uint flags);
    [DllImport("advapi32.dll", EntryPoint = "CredDeleteW", CharSet = CharSet.Unicode)] static extern bool CredDelete(string target, uint type, uint flags);
    [DllImport("advapi32.dll")] static extern void CredFree(nint buffer);
}
