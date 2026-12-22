# Tłumaczenia interfejsu.
#   .\make-loc.ps1 -Extract   – zbiera teksty z kodu do Assets\loc\strings.json
#   .\make-loc.ps1            – z strings.json + en.json generuje Core\Loc.En.cs
# en.json to tablica tej samej długości i w tej samej kolejności co strings.json (null = bez tłumaczenia).
param([switch]$Extract)
$root = Split-Path $PSScriptRoot -Parent
$locDir = Join-Path $PSScriptRoot 'loc'
$stringsPath = Join-Path $locDir 'strings.json'
$enPath = Join-Path $locDir 'en.json'
$utf8 = New-Object System.Text.UTF8Encoding $false

function Get-Literals([string]$line) {
    # zwykłe literały "..." poza komentarzami; pomija @"..." (ścieżki rejestru) i $"..." (wzorce składane w kodzie)
    $out = @(); $i = 0; $n = $line.Length
    while ($i -lt $n) {
        $c = $line[$i]
        if ($c -eq '/' -and $i + 1 -lt $n -and $line[$i + 1] -eq '/') { break }
        if ($c -eq "'") { $i += ($(if ($i + 1 -lt $n -and $line[$i + 1] -eq '\') { 4 } else { 3 })); continue }
        if ($c -ne '"') { $i++; continue }
        $prefix = if ($i -gt 0) { $line[$i - 1] } else { ' ' }
        $sb = New-Object System.Text.StringBuilder; $i++
        if ($prefix -eq '@') {
            while ($i -lt $n) { if ($line[$i] -eq '"') { if ($i + 1 -lt $n -and $line[$i + 1] -eq '"') { $i += 2; continue } else { break } }; $i++ }
            $i++; continue
        }
        while ($i -lt $n -and $line[$i] -ne '"') {
            if ($line[$i] -eq '\' -and $i + 1 -lt $n) {
                $e = $line[$i + 1]
                switch ($e) { 'n' { [void]$sb.Append("`n") } 't' { [void]$sb.Append("`t") } default { [void]$sb.Append($e) } }
                $i += 2
            } else { [void]$sb.Append($line[$i]); $i++ }
        }
        $i++
        if ($prefix -ne '$') { $out += $sb.ToString() }
    }
    return $out
}

if ($Extract) {
    $skipFiles = 'Native.cs', 'Loc.En.cs', 'Loc.Pl.cs', 'GlobalUsings.cs'
    $found = New-Object System.Collections.Generic.List[string]
    $seen = New-Object System.Collections.Generic.HashSet[string]
    Get-ChildItem $root -Recurse -Filter *.cs | Where-Object { $_.FullName -notmatch '\\(obj|bin|dist)\\' -and $skipFiles -notcontains $_.Name } | Sort-Object FullName | ForEach-Object {
        foreach ($line in [IO.File]::ReadAllLines($_.FullName)) {
            if ($line -match 'Log\.Write\(|DllImport|Guid\(|RegisterWindowMessage|TryFindResource|Fl\.Bind\(|SetResourceReference|GetProperty\(|TryGetProperty\(') { continue }
            foreach ($s in (Get-Literals $line)) {
                if ($s.Trim().Length -lt 2) { continue }
                $polish = $s -cmatch '[ąćęłńóśźżĄĆĘŁŃÓŚŹŻ„”…–—]'
                $phrase = $s -match '\p{L}{3,}' -and $s.Trim() -match '\s' -and $s -notmatch '^[#\\]|\\|^Software|^Control Panel|https?:|^\w+://|\{[0-9a-f]{8}-'
                $word = $s -cmatch '^[A-ZŁŚŻŹĆ][a-ząćęłńóśźż]{2,}[.:…]?$'
                $unit = $s -cmatch '^ [a-zł./]{1,6}$'
                if (-not ($polish -or $phrase -or $word -or $unit)) { continue }
                if ($s -match '^(Segoe|Cascadia|Consolas)|, Segoe|^[A-Za-z]+(,\s*[A-Za-z ]+)+ (UI|Mono|Assets|Icons)') { continue }
                if ($seen.Add($s)) { $found.Add($s) }
            }
        }
    }
    # teksty, których wzorce nie łapią (same wielkie litery)
    foreach ($extra in 'PRZERWA', 'SKUPIENIE', 'INNE') { if ($seen.Add($extra)) { $found.Add($extra) } }
    New-Item -ItemType Directory -Force $locDir | Out-Null
    # istniejące tłumaczenia przenosimy po treści tekstu, więc zmiana kolejności w kodzie niczego nie psuje
    $known = @{}
    if ((Test-Path $stringsPath) -and (Test-Path $enPath)) {
        $oldS = Get-Content $stringsPath -Raw -Encoding utf8 | ConvertFrom-Json
        $oldE = Get-Content $enPath -Raw -Encoding utf8 | ConvertFrom-Json
        if ($oldS.Count -eq $oldE.Count) { for ($i = 0; $i -lt $oldS.Count; $i++) { $known[[string]$oldS[$i]] = $oldE[$i] } }
    }
    $fresh = @($found | Where-Object { -not $known.ContainsKey($_) })
    $enOut = @($found | ForEach-Object { if ($known.ContainsKey($_)) { $known[$_] } else { $null } })
    [IO.File]::WriteAllText($stringsPath, (ConvertTo-Json -InputObject @($found) -Depth 3), $utf8)
    if ($known.Count -gt 0) { [IO.File]::WriteAllText($enPath, (ConvertTo-Json -InputObject $enOut -Depth 3), $utf8) }
    "Zebrano $($found.Count) tekstów -> $stringsPath"
    if ($known.Count -gt 0 -and $fresh.Count -gt 0) { "Nowe teksty bez tłumaczenia ($($fresh.Count)):"; $fresh | ForEach-Object { "  $_" } }
    return
}

$strings = Get-Content $stringsPath -Raw -Encoding utf8 | ConvertFrom-Json
$en = Get-Content $enPath -Raw -Encoding utf8 | ConvertFrom-Json
if ($strings.Count -ne $en.Count) { throw "strings.json ma $($strings.Count) pozycji, a en.json $($en.Count) – muszą być równe." }

function Esc([string]$s) { '"' + $s.Replace('\', '\\').Replace('"', '\"').Replace("`r", '').Replace("`n", '\n').Replace("`t", '\t') + '"' }
$sb = New-Object System.Text.StringBuilder
[void]$sb.AppendLine('namespace Wyspa.Core;')
[void]$sb.AppendLine()
[void]$sb.AppendLine('/// <summary>Słownik angielski – plik generowany skryptem Assets\make-loc.ps1 (nie edytować ręcznie).</summary>')
[void]$sb.AppendLine('internal static class LocEn')
[void]$sb.AppendLine('{')
[void]$sb.AppendLine('    public static readonly Dictionary<string, string> Map = new(StringComparer.Ordinal)')
[void]$sb.AppendLine('    {')
$count = 0
for ($i = 0; $i -lt $strings.Count; $i++) {
    $pl = [string]$strings[$i]; $t = $en[$i]
    if ($null -eq $t -or [string]$t -ceq $pl) { continue }
    [void]$sb.AppendLine("        [$(Esc $pl)] = $(Esc ([string]$t)),")
    $count++
}
[void]$sb.AppendLine('    };')
[void]$sb.AppendLine('}')
[IO.File]::WriteAllText((Join-Path $root 'Core\Loc.En.cs'), $sb.ToString(), $utf8)
"Wygenerowano Core\Loc.En.cs: $count tłumaczeń z $($strings.Count) tekstów"
