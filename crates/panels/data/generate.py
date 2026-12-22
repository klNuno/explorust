#!/usr/bin/env python3
"""Writes emoji.txt and symbols.txt from Unicode's emoji-test.txt and CLDR's annotations.

Usage: python3 -I generate.py <directory>, which holds emoji-test.txt (unicode.org/Public/17.0.0/emoji)
and, from github.com/unicode-org/cldr-json, annotations-{en,fr}-annotations.json and
annotationsDerived-{en,fr}-annotations.json.

One line per emoji: text, tones, English name, French name, search words of both languages. The
search words are lower case, without accents, and leave out the ones the two names already hold.
Tones: 0 none, 1 a skin tone goes after the first character, 2 after the first and the last one.
"""
import json
import pathlib
import sys
import unicodedata

HERE = pathlib.Path(__file__).parent
TONES = [chr(c) for c in range(0x1F3FB, 0x1F400)]
VS16 = "\ufe0f"
GROUPS = {
    "Smileys & Emotion": "smileys", "People & Body": "people", "Animals & Nature": "animals", "Food & Drink": "food",
    "Travel & Places": "travel", "Activities": "activities", "Objects": "objects", "Symbols": "signs", "Flags": "flags",
}
SYMBOLS = (
    "\u2013\u2014•·\u2026‘’“”«»‹›„¡¿§¶†‡°©®™№ªº′″"
    "€£$¥¢₿₹₽₩₺₴₫₪"
    "←↑→↓↔↕↖↗↘↙⇐⇒⇔↩↪↵↻"
    "+−×÷=≠≈≡±≤≥<>∞√∑∏∫∂∆∇∈∉∋∩∪⊂⊃⊆⊇∅∀∃¬∧∨∝∠⊥∥%‰"
    "½⅓⅔¼¾⅛⁰¹²³⁴⁵⁶⁷⁸⁹ⁿ₀₁₂₃₄₅₆₇₈₉"
    "αβγδεζηθικλμνξοπρστυφχψωΓΔΘΛΞΠΣΦΨΩ"
    "ÀÂÆÇÉÈÊËÎÏÔŒÙÛÜŸàâæçéèêëîïôœùûüÿñßøåÅØÑ"
    "■□▪▫▲△▶▷▼▽◀◁◆◇○●◎★☆♠♣♥♦♪♫✓✗✦"
)

# Common symbols CLDR has no French name for. The others have an empty one.
FRENCH = {"✓": "coche", "✗": "croix", "✦": "étoile à quatre branches", "‰": "pour mille", "¬": "négation"}


def fold(text):
    text = text.lower().replace("œ", "oe").replace("æ", "ae").replace("’", "'")
    return "".join(c for c in unicodedata.normalize("NFD", text) if not unicodedata.combining(c))


def words(text):
    return ["".join(w) for w in "".join(c if c.isalnum() else " " for c in fold(text)).split()]


def load(source, lang):
    table = {}
    for kind in ("annotationsDerived", "annotations"):
        data = json.loads((source / f"{kind}-{lang}-annotations.json").read_text("utf-8"))
        table.update(data[kind]["annotations"])
    return table


def line(text, tones, tables, fallbacks):
    names, extra = [], []
    for table, fallback in zip(tables, fallbacks):
        entry = table.get(text) or table.get(text.replace(VS16, "")) or {}
        names.append((entry.get("tts") or [fallback])[0].replace("\t", " "))
        extra += [w for phrase in entry.get("default", []) for w in words(phrase)]
    known = set(words(" ".join(names)))
    extra = [w for w in dict.fromkeys(extra) if w not in known]
    return "\t".join([text, str(tones), *names, " ".join(extra)])


def toned(text, tone, both):
    chars = [c for c in text]
    if len(chars) > 1 and chars[1] == VS16:
        del chars[1]
    chars.insert(1, tone)
    return "".join(chars) + (tone if both else "")


def main():
    source = pathlib.Path(sys.argv[1])
    tables = [load(source, "en"), load(source, "fr")]
    rows, group = [], None
    for raw in (source / "emoji-test.txt").read_text("utf-8").splitlines():
        if raw.startswith("# group: "):
            group = GROUPS.get(raw[9:])
        elif "; fully-qualified" in raw and group:
            text = "".join(chr(int(c, 16)) for c in raw.split(";")[0].split())
            rows.append((group, text, raw.split("#", 1)[1].split(" ", 3)[3]))
    every = {text for _, text, _ in rows}
    out, last, missing = [], None, 0
    for group, text, name in rows:
        if any(t in text for t in TONES):
            continue
        if group != last:
            out.append(f"#{group}")
            last = group
        tones = next((n for n, both in ((1, False), (2, True)) if all(toned(text, t, both) in every for t in TONES)), 0)
        missing += not any(tables[1].get(k) for k in (text, text.replace(VS16, "")))
        out.append(line(text, tones, tables, (name, name)))
    (HERE / "emoji.txt").write_text("\n".join(out) + "\n", "utf-8")
    symbols = [line(c, 0, tables, (unicodedata.name(c).lower(), FRENCH.get(c, ""))) for c in dict.fromkeys(SYMBOLS)]
    (HERE / "symbols.txt").write_text("\n".join(symbols) + "\n", "utf-8")
    print(len(out) - len(GROUPS), "emojis,", missing, "without a French name,", len(symbols), "symbols")


main()
