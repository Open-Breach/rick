"""Makes the fonts the tests read, with fontTools and brotli:

    python make.py

Every glyph is a frame around a few bars, the bits of its character code, so
each looks different and none is anybody's work.
"""

import copy
import struct

from fontTools.fontBuilder import FontBuilder
from fontTools.misc.psCharStrings import T2CharString
from fontTools.pens.t2CharStringPen import T2CharStringPen
from fontTools.pens.ttGlyphPen import TTGlyphPen
from fontTools.ttLib import TTCollection, TTFont
from fontTools.ttLib.tables._g_l_y_f import Glyph
from fontTools.ttLib.tables.DefaultTable import DefaultTable

LATIN = [chr(c) for c in range(0x21, 0x7F)]
GREEK = [chr(c) for c in [*range(0x391, 0x3A2), *range(0x3A3, 0x3AA), *range(0x3B1, 0x3CA)]] + list("ήά")
STAMP = 3849984000


def box(pen, x, y, w, h):
    pen.moveTo((x, y))
    pen.lineTo((x, y + h))
    pen.lineTo((x + w, y + h))
    pen.lineTo((x + w, y))
    pen.closePath()


def draw(pen, code, curved):
    height = 480 if chr(code).islower() else 700
    box(pen, 60, 0, 60, height)
    if curved:
        pen.moveTo((420, 0))
        pen.lineTo((420, 140))
        pen.qCurveTo((560, 140), (560, 0), (420, 0))
        pen.closePath()
    for bit in range(7):
        if code >> bit & 1:
            box(pen, 160, bit * height // 7 + 10, 240 + 20 * bit, height // 14)


def font(chars, names, *, cff=False, symbol=False, axis=False, fs_type=4):
    order = [".notdef", "space"] + [f"g{ord(c):04X}" for c in chars]
    cmap = {0x20: "space"} | {ord(c): f"g{ord(c):04X}" for c in chars}
    builder = FontBuilder(1000, isTTF=not cff)
    glyphs = {}
    for name in order:
        pen = T2CharStringPen(600, None) if cff else TTGlyphPen(None)
        if name == ".notdef":
            box(pen, 50, 0, 500, 700)
        elif name != "space":
            draw(pen, int(name[1:], 16), not cff)
        glyphs[name] = pen.getCharString() if cff else pen.glyph()
    if "gluedAE" in names:
        pen = TTGlyphPen(glyphs)
        pen.addComponent("g0041", (0.5, 0, 0, 0.5, 0, 0))
        pen.addComponent("g0045", (0.5, 0, 0, 0.5, 300, 0))
        order.append("AE")
        cmap[0xC6] = "AE"
        glyphs["AE"] = pen.glyph()
    names = {k: v for k, v in names.items() if k != "gluedAE"}
    builder.setupGlyphOrder(order)
    if symbol:
        builder.setupCharacterMap({})
        from fontTools.ttLib.tables._c_m_a_p import CmapSubtable

        table = CmapSubtable.newSubtable(4)
        table.platformID, table.platEncID, table.language = 3, 0, 0
        table.cmap = {0xF000 + code: name for code, name in cmap.items()}
        builder.font["cmap"].tables = [table]
    else:
        builder.setupCharacterMap(cmap)
    if cff:
        builder.setupCFF("RickTest", {"FullName": "Rick Test"}, glyphs, {})
    else:
        builder.setupGlyf(glyphs)
    builder.setupHorizontalMetrics({name: (600, 0 if name == "space" else 60) for name in order})
    builder.setupHorizontalHeader(ascent=800, descent=-200)
    builder.setupNameTable(names)
    builder.setupOS2(sTypoAscender=800, sTypoDescender=-200, usWinAscent=800, usWinDescent=200, fsType=fs_type)
    if axis:
        builder.setupFvar([("wght", 100, 400, 900, "Weight")], [])
        builder.setupGvar({name: [] for name in order})
    builder.setupPost()
    builder.setupHead(unitsPerEm=1000, created=STAMP, modified=STAMP)
    builder.font.recalcTimestamp = False
    return builder.font


def save(made, name, flavor=None):
    made = copy.deepcopy(made)
    made.flavor = flavor
    made.save(name)


names = {
    "familyName": "Rick Test",
    "styleName": "Regular",
    "fullName": "Rick Test Regular",
    "psName": "RickTest-Regular",
    "version": "Version 1.002",
    "designer": "Nobody in particular",
    "licenseDescription": "Free for any use.",
    "gluedAE": True,
}
sans = font(LATIN, names)
save(sans, "latin.ttf")
save(TTFont("latin.ttf", recalcTimestamp=False), "latin.woff", "woff")
save(TTFont("latin.ttf", recalcTimestamp=False), "latin.woff2", "woff2")
medium = {k: v for k, v in names.items() if k != "gluedAE"} | {"styleName": "Medium"}
save(font(LATIN, medium, cff=True, fs_type=0), "latin.otf")
save(font(LATIN[32:58], medium | {"familyName": "Rick Weights"}, axis=True), "variable.ttf")
save(font(LATIN[:40], {"familyName": "Rick Signs", "styleName": "Regular"}, symbol=True, fs_type=2), "symbol.ttf")
greek = font(GREEK, {"familyName": {"en": "Rick Greek", "el": "Δοκιμή"}, "styleName": "Regular"})
save(greek, "greek.ttf")
both = TTCollection()
both.fonts = [TTFont("latin.ttf", recalcTimestamp=False), TTFont("greek.ttf", recalcTimestamp=False)]
both.save("two.ttc")


# Two fonts of a few kilobytes with a glyph no computer finishes: every part
# of it is made of eight more, and so on, and the last ones draw nothing.
bomb = font(LATIN[:60], {"familyName": "Rick Bomb", "styleName": "Regular"})
order = bomb.getGlyphOrder()
for i, name in enumerate(order[2:]):
    pen = TTGlyphPen(bomb["glyf"].glyphs)
    following = order[i + 3] if i % 14 < 13 and i + 3 < len(order) else "space"
    for _ in range(8):
        pen.addComponent(following, (1, 0, 0, 1, 0, 0))
    glyph = bomb["glyf"].glyphs[name] = pen.glyph()
    glyph.xMin = glyph.yMin = glyph.xMax = glyph.yMax = 0
bomb["glyf"].glyphs["space"] = TTGlyphPen(None).glyph()
bomb.recalcBBoxes = False
bomb.save("parts.ttf")

bomb = font(LATIN[32:58], {"familyName": "Rick Bomb", "styleName": "Regular"}, cff=True)
top = bomb["CFF "].cff
for level in range(9):
    # A number, then the call of the subroutine that has it; the numbers of
    # so few start at -107.
    calls = [level + 1 - 107, "callgsubr"] * 40 if level < 8 else []
    top.GlobalSubrs.append(T2CharString(program=[*calls, "return"], globalSubrs=top.GlobalSubrs))
strings = top.topDictIndex[0].CharStrings
for name in strings.keys():
    if name.startswith("g"):
        strings[name].program = [-107, "callgsubr", "endchar"]
bomb.recalcBBoxes = False
bomb.save("calls.otf")


# PostScript outlines written by hand, for what fontTools does not write.


def number(value):
    return b"\x1d" + struct.pack(">i", value)


def index(items, count):
    offsets = [1]
    for item in items:
        offsets.append(offsets[-1] + len(item))
    if not items:
        return struct.pack(count, 0)
    offsets = b"".join(struct.pack(">I", offset) for offset in offsets)
    return struct.pack(count, len(items)) + b"\x04" + offsets + b"".join(items)


def cff2(axes, regions):
    """A box for each glyph, whose corner moves with `regions` regions."""
    n = regions
    corner = number_t2(60) + number_t2(0) + (number_t2(10) + number_t2(0)) * n
    glyph = corner + number_t2(2) + b"\x10\x15"
    glyph += number_t2(480) + number_t2(700) + number_t2(-480) + b"\x06"
    region = struct.pack(">HH", axes, 1) + struct.pack(">hhh", 0, 0x4000, 0x4000) * axes
    data = struct.pack(">HHH", 0, 0, n) + struct.pack(">H", 0) * n
    store = struct.pack(">HIHI", 1, 12, 1, 12 + len(region)) + region + data
    charstrings = index([glyph] * 28, ">I")

    def table(at):
        part = number(0) + number(0) + b"\x12"
        parts = index([part], ">I")
        top = number(at) + b"\x11"
        top += number(at + len(charstrings)) + b"\x0c\x24"
        top += number(at + len(charstrings) + len(parts)) + b"\x18"
        head = struct.pack(">BBBH", 2, 0, 5, len(top)) + top + index([], ">I")
        return head, parts + struct.pack(">H", len(store) & 0xFFFF) + store

    head, _ = table(0)
    head, rest = table(len(head))
    return head + charstrings + rest


def number_t2(value):
    return b"\x1c" + struct.pack(">h", value)


def cff(private, accents=0, names=None):
    """The same box, in a font whose private dictionary is `private`.

    The last glyph is an *A* with `accents` accents, *A* as well, if there
    are any. `names` are those of the glyphs; *A* is the name 34.
    """
    glyph = number_t2(60) + number_t2(0) + b"\x15"
    glyph += number_t2(480) + number_t2(700) + number_t2(-480) + b"\x06\x0e"
    accented = (number_t2(50) + number_t2(0) + number_t2(65) * 2 + b"\x0c\x06") * accents
    charstrings = index([glyph] * 27 + [accented + b"\x0e" if accents else glyph], ">H")
    charset = b"\0" + (names or struct.pack(">27H", *range(34, 61)))

    def table(at):
        top = number(at) + b"\x11"
        top += number(len(private)) + number(at + len(charstrings)) + b"\x12"
        top += number(at + len(charstrings) + len(private)) + b"\x0f"
        return b"\x01\0\x04\x04" + index([b"Rick"], ">H") + index([top], ">H") + index([], ">H") * 2

    return table(len(table(0))) + charstrings + private + charset


def by_hand(tag, data, name, flavor=None):
    made = font(LATIN[32:58], {"familyName": "Rick By Hand", "styleName": "Regular"}, cff=True)
    del made["CFF "]
    made[tag] = DefaultTable(tag)
    made[tag].data = data
    made.recalcBBoxes = False
    save(made, name, flavor)


by_hand("CFF2", cff2(1, 1), "cff2.otf")
by_hand("CFF ", cff(b""), "cff.otf")
by_hand("CFF ", cff(b"", 1), "accent.otf")
# A number that depends on ten thousand axes, a value that is given three
# hundred thousand times over, and a glyph of parts with thirty thousand
# empty contours: each a few kilobytes, packed.
by_hand("CFF2", cff2(10000, 1), "axes.woff", "woff")
by_hand("CFF ", cff(b"\x8b\x0a" * 300000), "dictionary.woff", "woff")
# A long number that is read a hundred thousand times, and a name that is
# looked up four thousand times and stands behind half a million others.
matrix = b"\x1e" + b"\0" * 200000 + b"\xff" + b"\x0c\x07" * 100000
by_hand("CFF ", cff(matrix), "matrix.woff", "woff")
by_hand("CFF ", cff(b"", 2000, b"\0" * 1000000 + struct.pack(">H", 34)), "names.woff", "woff")
bomb = font(LATIN[32:58], {"familyName": "Rick Bomb", "styleName": "Regular"})
glyphs = bomb["glyf"].glyphs
name = bomb.getGlyphOrder()[-1]
glyphs[name] = Glyph(struct.pack(">hhhhh", 30000, 0, 0, 1, 1) + b"\0\0" * 30000 + b"\0\0\x01\0\0\0\0")
for other in bomb.getGlyphOrder()[2:-1]:
    pen = TTGlyphPen(glyphs)
    for _ in range(8):
        pen.addComponent(name, (1, 0, 0, 1, 0, 0))
    glyphs[other] = pen.glyph()
    glyphs[other].xMin = glyphs[other].yMin = glyphs[other].xMax = glyphs[other].yMax = 0
bomb.recalcBBoxes = False
save(bomb, "contours.woff", "woff")
