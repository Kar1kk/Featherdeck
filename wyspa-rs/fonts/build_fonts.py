"""Builds the static font files that Atoll embeds.

    pip install fonttools==4.69.1
    python build_fonts.py <GoogleSansFlex.ttf> <MaterialSymbolsRounded.ttf> <MaterialSymbolsRounded.codepoints> <out dir>

Sources (official repos, files as downloaded 2026-12-22):
  google/fonts @ fa826bb2a3e2, ofl/googlesansflex/GoogleSansFlex[ROND,opsz,slnt,wdth,wght].ttf   (SIL OFL 1.1)
  google/material-design-icons @ 10ecc1479061, variablefont/MaterialSymbolsRounded[FILL,GRAD,opsz,wght].ttf   (Apache 2.0)
"""
import hashlib, pathlib, sys
from fontTools import subset
from fontTools.ttLib import TTFont
from fontTools.varLib import instancer

SHA256 = {
    "text": "a9ac770798857d5e8ac593ced42b22e40a7c08cec98319f92b0eccc2783a77ba",
    "icons": "7e74e36533ccee12c2b81e75bfcf3ccf123d3bb7e7e46d65d94445f23db0c97c",
}
DIGITS = "zero one two three four five six seven eight nine".split()
TEXT_AXES = dict(opsz=18, wdth=100, ROND=0, slnt=0)
# The look of the end-4 screenshot; ROND=100 would be the rounded Material 3 Expressive cut.
CLOCK_AXES = dict(opsz=144, wdth=104, wght=800, ROND=0, slnt=0)
TEXT_CHARS = [*range(0x20, 0x7F), *range(0xA0, 0x180), *range(0x218, 0x21C), *range(0x2010, 0x2028), 0x2030, 0x2032, 0x2033,
              0x2039, 0x203A, 0x2044, *range(0x2070, 0x20A0), 0x20AC, 0x2122, *range(0x2190, 0x2200), *range(0x2200, 0x2300),
              *range(0x391, 0x3CA)]  # code points the font does not have are skipped
ICONS = """music_note play_arrow pause skip_next skip_previous lyrics volume_up volume_down volume_mute volume_off mic mic_off timer
hourglass_top coffee checklist task_alt check add remove close delete edit content_paste content_copy folder folder_open draft smart_toy
robot_2 auto_awesome neurology forum send stop arrow_upward tune settings power_settings_new lock bedtime restart_alt logout wifi wifi_off
wifi_1_bar wifi_2_bar signal_wifi_0_bar lan bluetooth bluetooth_disabled bluetooth_connected notifications notifications_active
notifications_off do_not_disturb_on dark_mode light_mode nightlight contrast blur_on coffee_maker visibility visibility_off desktop_windows
dock_to_bottom search calendar_month event chevron_left chevron_right expand_more expand_less arrow_back more_horiz more_vert memory
memory_alt monitoring developer_board thermostat speed eco balance bolt rocket_launch battery_full battery_5_bar battery_3_bar battery_1_bar
battery_charging_full battery_alert clear_day partly_cloudy_day partly_cloudy_night cloud foggy rainy rainy_heavy weather_snowy thunderstorm
water_drop air humidity_percentage download upload arrow_downward open_in_new refresh history apps home widgets push_pin drag_indicator
attach_file image person keyboard language schedule alarm pending circle radio_button_unchecked check_circle error info keep clear_all sync
playlist_add equalizer graphic_eq sports_esports terminal code wallpaper palette screenshot_region side_navigation right_panel_open
left_panel_open headphones mouse smartphone watch computer print""".split()


def open_checked(path, key):
    if hashlib.sha256(pathlib.Path(path).read_bytes()).hexdigest() != SHA256[key]:
        sys.exit(f"{path}: not the file this script was written for; review it, then update SHA256")
    return TTFont(path, recalcTimestamp=False)  # same input, same bytes


def lookups(font, tag):
    t = font["GSUB"].table
    ids = {i for r in t.FeatureList.FeatureRecord if r.FeatureTag == tag for i in r.Feature.LookupListIndex}
    for i in sorted(ids):
        for st in t.LookupList.Lookup[i].SubTable:
            yield getattr(st, "ExtSubTable", st)


def single_subst(font, tag):
    return {a: b for st in lookups(font, tag) if hasattr(st, "mapping") for a, b in st.mapping.items()}


def remap(font, mapping):
    for t in font["cmap"].tables:
        t.cmap = {c: mapping.get(g, g) for c, g in t.cmap.items()}


def cut(font, unicodes, features):
    o = subset.Options()
    o.layout_features, o.name_IDs, o.name_languages, o.notdef_outline = features, ["*"], ["*"], True
    o.drop_tables += ["STAT", "BASE"] + ([] if features else ["GSUB", "GPOS", "GDEF"])
    s = subset.Subsetter(o)
    s.populate(unicodes=unicodes)
    s.subset(font)


def rename(font, family, style, weight):
    n, bold = font["name"], weight == 700
    ribbi = style in ("Regular", "Bold")
    full = family if style == "Regular" else f"{family} {style}"
    ps = f"{family.replace(' ', '')}-{style}"
    for i in (1, 2, 3, 4, 6, 16, 17, 21, 22, 25):
        n.removeNames(nameID=i)
    ids = {1: family if ribbi else full, 2: style if ribbi else "Regular", 3: f"{ps};Atoll", 4: full, 6: ps}
    if not ribbi:
        ids |= {16: family, 17: style}
    for i, s in ids.items():
        n.setName(s, i, 3, 1, 0x409)
    os2 = font["OS/2"]
    os2.usWeightClass, os2.usWidthClass = weight, 5
    os2.fsSelection = os2.fsSelection & ~0b1100001 | (0b100000 if bold else 0b1000000)
    font["head"].macStyle = int(bold)


def line_box(font, ascent, descent):
    h, o = font["hhea"], font["OS/2"]
    h.ascent = o.sTypoAscender = o.usWinAscent = ascent
    h.descent = o.sTypoDescender = -descent
    o.usWinDescent = descent
    h.lineGap = o.sTypoLineGap = 0


def text_font(src, style, weight):
    f = instancer.instantiateVariableFont(open_checked(src, "text"), TEXT_AXES | dict(wght=weight))
    # The original tnum also gives space, comma, period and colon the width of a digit, which ruins running text.
    for st in lookups(f, "tnum"):
        st.mapping = {a: b for a, b in st.mapping.items() if a in DIGITS}
    # calt raises the colon between digits (23:33) but only knows the proportional ones.
    for st in lookups(f, "calt"):
        if type(st).__name__ == "ChainContextSubst" and st.InputCoverage[0].glyphs == ["colon"]:
            for c in (st.BacktrackCoverage[0], st.LookAheadCoverage[0]):
                c.glyphs = sorted(c.glyphs + [d + ".tf" for d in DIGITS], key=f.getGlyphID)
    cut(f, TEXT_CHARS, ["ccmp", "locl", "calt", "liga", "tnum", "kern", "mark", "mkmk"])
    rename(f, "Atoll Sans", style, weight)
    return f


def clock_font(src):
    f = instancer.instantiateVariableFont(open_checked(src, "text"), CLOCK_AXES)
    remap(f, {d: d + ".tf" for d in DIGITS} | {"colon": "colon.time"})  # tabular digits and raised colon without OpenType features
    cut(f, [ord(c) for c in "0123456789:%° "], [])
    rename(f, "Atoll Clock", "Regular", 800)
    line_box(f, f["OS/2"].sCapHeight, 0)  # line box == digit box, so centring and stacking need no correction
    return f


def icon_font(src, codepoints, family, fill):
    f = instancer.instantiateVariableFont(open_checked(src, "icons"), dict(FILL=fill, wght=400, opsz=24, GRAD=0))
    remap(f, single_subst(f, "rclt"))  # at FILL=1 some glyphs are swapped through GSUB, which is dropped below
    cut(f, codepoints, [])
    rename(f, family, "Regular", 400)
    line_box(f, 960, 0)  # line box == the 24x24 icon square
    return f


def main(text_src, icon_src, codepoints_src, out):
    out = pathlib.Path(out)
    table = dict(l.split() for l in pathlib.Path(codepoints_src).read_text().splitlines())
    missing = [n for n in ICONS if n not in table]
    codes = {n: int(table[n], 16) for n in ICONS if n in table}
    fonts = {
        "AtollSans-Regular.ttf": text_font(text_src, "Regular", 400),
        "AtollSans-Medium.ttf": text_font(text_src, "Medium", 500),
        "AtollSans-Bold.ttf": text_font(text_src, "Bold", 700),
        "AtollClock.ttf": clock_font(text_src),
        "AtollIcons.ttf": icon_font(icon_src, codes.values(), "Atoll Icons", 0),
        "AtollIconsFill.ttf": icon_font(icon_src, codes.values(), "Atoll Icons Fill", 1),
    }
    for name, f in fonts.items():
        f.save(out / name)
    with open(out / "icons.rs", "w", encoding="utf-8", newline="\n") as r:
        r.write("// Generated by build_fonts.py: Material Symbols Rounded, families \"Atoll Icons\" and \"Atoll Icons Fill\".\n")
        r.writelines(f'pub const {n.upper()}: &str = "\\u{{{c:X}}}";\n' for n, c in codes.items())
    check(out, codes, missing)


def check(out, codes, missing):
    for w, name in ((400, "Regular"), (500, "Medium"), (700, "Bold")):
        f = TTFont(out / f"AtollSans-{name}.ttf")
        cmap, adv = f.getBestCmap(), f["hmtx"]
        assert all(ord(c) in cmap for c in "ąćęłńóśźżĄĆĘŁŃÓŚŹŻ„”–—…≤≥≠±×÷·√²³¹⁰⁴⁵⁶⁷⁸⁹°€"), name
        tnum = single_subst(f, "tnum")  # glyph names are gone here, so go through the cmap
        assert set(tnum) == {cmap[ord(d)] for d in "0123456789"} and len({adv[g][0] for g in tnum.values()}) == 1, name
        assert f["OS/2"].usWeightClass == w and "fvar" not in f
    f = TTFont(out / "AtollClock.ttf")
    assert len({f["hmtx"][f.getBestCmap()[ord(d)]][0] for d in "0123456789"}) == 1
    a, b = (TTFont(out / f"AtollIcons{s}.ttf") for s in ("", "Fill"))
    for f in (a, b):
        assert set(f.getBestCmap()) == set(codes.values())
    for p in sorted(out.glob("*.ttf")):
        print(f"{p.name:24}{p.stat().st_size:8}  {len(TTFont(p).getGlyphOrder()):4} glyphs")
    print("icons:", len(codes), "missing:", missing or "none")


if __name__ == "__main__":
    main(*sys.argv[1:])
