"""Build the SLKTR display fonts. Requires fonttools and skia-pathops."""

from pathlib import Path

import pathops
from fontTools.feaLib.builder import addOpenTypeFeaturesFromString
from fontTools.fontBuilder import FontBuilder
from fontTools.pens.cu2quPen import Cu2QuPen
from fontTools.pens.transformPen import TransformPen
from fontTools.pens.ttGlyphPen import TTGlyphPen
from fontTools.svgLib.path import parse_path

SIDE_BEARING = 43

# Centerlines in font coordinates. The rounded stroke is expanded into an
# outline so the installed font does not depend on stroke support.
LETTERS = {
    "A": "M65 58 260 642 455 58 M119 232 401 253",
    "B": "M79 58V642H273C483 642 489 366 282 366H79 M282 366C524 366 517 58 288 58H79",
    "C": "M459 536C415 608 353 648 269 648 127 648 65 542 65 350S127 52 269 52C353 52 415 92 459 164",
    "D": "M79 58V642H225C401 642 466 541 466 350S401 58 225 58Z",
    "E": "M410 642H79V58H410 M79 338C190 339 287 357 383 367",
    "F": "M410 642H79V58 M79 338C190 339 287 357 383 367",
    "G": "M451 539C413 610 351 648 265 648 128 648 65 542 65 350S128 52 274 52C395 52 463 128 463 245V322H305",
    "H": "M79 58V642 M447 58V642 M79 329C201 330 326 369 447 370",
    "I": "M80 58V642",
    "J": "M393 642V227C393 111 330 52 221 52 143 52 88 91 64 149",
    "K": "M79 58V642 M435 642 79 285 M225 431 451 58",
    "L": "M79 642V58H396",
    "M": "M79 58V642L315 284 551 642V58",
    "N": "M79 58V642L453 58V642",
    "O": "M270 648C122 648 65 541 65 350S122 52 270 52 475 159 475 350 418 648 270 648Z",
    "P": "M79 58V642H272C398 642 450 579 450 474S398 307 272 307H79",
    "Q": "M270 648C122 648 65 541 65 350S122 52 270 52 475 159 475 350 418 648 270 648Z M337 211 490 41",
    "R": "M79 58V642H272C398 642 450 579 450 474S398 307 272 307H79 M267 307 455 58",
    "S": "M432 594C392 631 337 648 260 648 139 648 75 592 75 500 75 408 146 371 260 349 371 327 450 293 450 195 450 103 381 52 255 52 167 52 101 82 59 127",
    "T": "M58 642H474 M266 642V58",
    "U": "M75 642V245C75 114 139 52 268 52S461 114 461 245V642",
    "V": "M60 642 256 58 452 642",
    "W": "M60 642 184 58 347 459 510 58 634 642",
    "X": "M69 642 439 58 M439 642 69 58",
    "Y": "M62 642 252 336 442 642 M252 336V58",
    "Z": "M71 642H439L64 58H445",
}

DIGITS = {
    "0": LETTERS["O"],
    "1": "M94 508 256 642V58 M114 58H399",
    "2": "M72 533C102 605 163 648 263 648 391 648 452 583 452 480 452 370 337 305 240 226 155 157 94 106 68 58H462",
    "3": "M75 582C122 627 179 648 265 648 383 648 445 585 445 498 445 416 394 365 294 357H222 M294 357C393 352 455 299 455 204S387 52 261 52C168 52 107 80 60 127",
    "4": "M343 642 56 237H475 M343 642V58",
    "5": "M435 642H128L93 353C145 387 205 394 260 394 392 394 453 330 453 228S393 52 267 52C175 52 104 86 61 135",
    "6": "M414 599C382 632 334 648 275 648 128 648 67 533 67 331V228C67 115 126 52 258 52 378 52 455 125 455 223 455 331 387 394 267 394 166 394 88 331 67 247",
    "7": "M60 642H461L191 58",
    "8": "M263 648C147 648 86 593 86 507S148 363 263 363 440 421 440 507 379 648 263 648Z M263 363C138 363 64 301 64 205S135 52 263 52 462 109 462 205 388 363 263 363Z",
    "9": "M107 101C139 68 187 52 246 52 393 52 454 167 454 369V472C454 585 395 648 263 648 143 648 66 575 66 477 66 369 134 306 254 306 355 306 433 369 454 453",
}

PUNCTUATION = {
    ".": "M68 58h2",
    ",": "M91 89 57 -32",
    ":": "M68 58h2 M68 381h2",
    ";": "M91 89 57 -32 M89 381h2",
    "!": "M68 642V256 M68 58h2",
    "?": "M65 540C86 606 150 648 242 648 349 648 410 593 410 505 410 414 347 378 284 336 245 310 224 287 224 243 M224 58h2",
    "'": "M68 642V528",
    '"': "M68 642V528 M230 642V528",
    "-": "M66 300H276",
    "/": "M64 58 348 642",
    "+": "M66 350H416 M241 175V525",
    "&": "M477 58 113 467C47 545 111 648 220 648 303 648 345 580 312 513 290 468 222 430 144 376 35 301 30 171 109 97 196 15 346 45 402 140 427 182 439 239 444 298",
}

STRAIGHT_BARS = {
    "A": "M65 58 260 642 455 58 M155 244H365",
    "E": "M410 642H79V58H410 M79 350H383",
    "F": "M410 642H79V58 M79 350H383",
    "H": "M79 58V642 M447 58V642 M79 350H447",
}

CONSOLE_CUTS = {
    "A": "M65 58 239 642H281L455 58 M155 244H365",
    "C": "M444 565 367 642H161L68 549V151L161 58H367L444 135",
    "D": "M79 58V642H348L466 524V176L348 58Z",
    "G": "M444 565 367 642H161L68 549V151L161 58H364L463 157V329H303",
    "J": "M393 642V151L300 58H155L64 149",
    "O": "M166 642H374L475 541V159L374 58H166L65 159V541Z",
    "P": "M79 58V642H351L450 543V409L351 310H79",
    "Q": "M166 642H374L475 541V159L374 58H166L65 159V541Z M337 211 490 41",
    "R": "M79 58V642H351L450 543V409L351 310H79 M276 310 455 58",
    "S": "M440 642H158L77 561V434L158 353H365L450 268V143L365 58H65",
    "U": "M75 642V155L172 58H364L461 155V642",
    "0": "M166 642H374L475 541V159L374 58H166L65 159V541Z M145 165 395 535",
}


def outline(drawing, stroke, cap, join, width_scale):
    path = pathops.Path()
    parse_path(drawing, path.getPen())
    if stroke is None:
        path.fillType = pathops.FillType.EVEN_ODD
    else:
        path.stroke(stroke, cap, join, 4)
        path.convertConicsToQuads(0.25)
    path.simplify(clockwise=True)
    left, _, right, _ = path.bounds
    advance = round((right - left) * width_scale) + 2 * SIDE_BEARING
    pen = TTGlyphPen(None)
    quadratic = Cu2QuPen(pen, max_err=0.75)
    path.draw(TransformPen(quadratic, (width_scale, 0, 0, 1, SIDE_BEARING - left * width_scale, 0)))
    return pen.glyph(), (advance, SIDE_BEARING)


def build_font(
    family, overrides,
    *,
    stroke=116,
    cap=pathops.LineCap.ROUND_CAP,
    join=pathops.LineJoin.ROUND_JOIN,
    width_scale=1,
    revision=1.0,
):
    drawings = {**LETTERS, **DIGITS, **PUNCTUATION}
    names = {char: char if char in LETTERS else f"uni{ord(char):04X}" for char in drawings}
    cmap = {ord(char): name for char, name in names.items()}
    cmap.update({ord(char.lower()): names[char] for char in LETTERS})
    cmap[ord(" ")] = "space"
    glyphs = {"space": TTGlyphPen(None).glyph()}
    metrics = {"space": (round(300 * width_scale), 0)}
    drawings[".notdef"] = "M70 58V642H400V58Z"
    drawings.update(overrides)
    for char, drawing in drawings.items():
        name = names.get(char, char)
        glyphs[name], metrics[name] = outline(drawing, stroke, cap, join, width_scale)

    font = FontBuilder(1000, isTTF=True)
    font.setupGlyphOrder([".notdef", "space", *names.values()])
    font.setupCharacterMap(cmap)
    font.setupGlyf(glyphs)
    font.setupHorizontalMetrics(metrics)
    font.setupHorizontalHeader(ascent=820, descent=-180)
    postscript_name = f"{family.replace(' ', '')}-Bold"
    font.setupNameTable({
        "familyName": family,
        "styleName": "Bold",
        "uniqueFontIdentifier": f"{postscript_name} {revision:.1f}",
        "fullName": f"{family} Bold",
        "psName": postscript_name,
        "version": f"Version {revision:.3f}",
    })
    font.setupOS2(
        sTypoAscender=820, sTypoDescender=-180, usWinAscent=820, usWinDescent=180,
        version=4, sCapHeight=700, sxHeight=700, usWeightClass=700,
        fsSelection=0xA0, fsType=0,
    )
    font.setupPost()
    font.font["head"].macStyle = 1
    font.font["head"].fontRevision = revision
    addOpenTypeFeaturesFromString(font.font, """
        feature kern {
            pos L T -45;
            pos T A -55;
            pos V A -42;
            pos W A -35;
            pos Y A -50;
            pos A [T V W Y] -42;
            pos L [V W Y] -38;
            pos F A -38;
        } kern;
    """)
    font.font.recalcTimestamp = False
    font.font["head"].created = font.font["head"].modified = 3879648000
    font.save(
        Path(__file__).resolve().parents[1]
        / "assets"
        / "fonts"
        / f"{postscript_name}.ttf"
    )


def main():
    build_font("SLKTR Display", {})
    build_font(
        "SLKTR Console", {**STRAIGHT_BARS, **CONSOLE_CUTS},
        stroke=112, cap=pathops.LineCap.SQUARE_CAP, join=pathops.LineJoin.BEVEL_JOIN,
    )


if __name__ == "__main__":
    main()
