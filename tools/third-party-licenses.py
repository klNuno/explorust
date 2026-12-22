#!/usr/bin/env python3
"""Writes the notices of every third-party part the installer ships.

Usage: third-party-licenses.py <output.txt>

The crates come from Cargo.lock through `cargo tree` (what the shipped programs link, for Windows),
their texts from the crates themselves. A crate offered under several licences is taken under one,
MIT first. Fails when a shipped crate has no text, so that a new dependency cannot be forgotten.
"""

import json
import pathlib
import re
import subprocess
import sys

ROOT = pathlib.Path(__file__).resolve().parent.parent
TARGET = "x86_64-pc-windows-gnu"
SHIPPED = ["shell", "keys", "guard", "explorust-switch", "files", "inject", "notify", "viewer", "taskman", "fsindex",
           "settings", "setup"]
# Parts that are not crates from the registry: name, licence, text.
OTHERS = [
    ("nickel-uwu (the UWP host is based on it)", "MIT", "crates/uwp-host/LICENSE-MIT"),
    ("Unicode emoji data and CLDR names", "Unicode-3.0", "crates/panels/data/LICENSE-UNICODE.txt"),
    ("Rust standard library", "MIT", "tools/licenses/rust.txt"),
    ("mingw-w64 runtime", "see the text", "tools/licenses/mingw-w64-runtime.txt"),
]
PREFERRED = ["MIT", "ISC", "BSD", "ZLIB", "APACHE"]


def cargo(*args):
    return subprocess.run(["cargo", *args], cwd=ROOT, check=True, capture_output=True, text=True, encoding="utf-8").stdout


def shipped():
    """(name, version) of every crate the shipped programs link."""
    picked = [a for name in SHIPPED for a in ("-p", name)]
    tree = cargo("tree", "--locked", *picked, "-e", "normal,no-proc-macro", "--target", TARGET, "--prefix", "none", "-f", "{p}")
    return {(m[1], m[2]) for m in re.finditer(r"^(\S+) v(\S+)", tree, re.M)}


def texts(package):
    """The licence files that apply to `package`."""
    folder = pathlib.Path(package["manifest_path"]).parent
    found = sorted(f for f in folder.iterdir() if f.is_file() and re.match(r"(un)?licen[cs]e|copying|notice", f.name, re.I))
    licence = package["license"] or ""
    if " AND " not in licence and re.search(r" OR |/", licence):
        for wanted in PREFERRED:
            named = [f for f in found if wanted in f.name.upper()]
            if named:
                return named
    return found


def main(out):
    wanted = shipped()
    packages = json.loads(cargo("metadata", "--locked", "--format-version", "1", "--filter-platform", TARGET))["packages"]
    crates = [p for p in packages if p["source"] and (p["name"], p["version"]) in wanted]
    parts = [(f"{p['name']} {p['version']}", p["license"], p.get("repository"), texts(p)) for p in crates]
    parts += [(name, licence, None, [ROOT / path]) for name, licence, path in OTHERS]
    missing = [name for name, _, _, files in parts if not files]
    if missing:
        sys.exit(f"no licence text for: {', '.join(missing)}")
    # One copy of each text, with every part it covers.
    covers = {}
    for name, licence, url, files in parts:
        text = "\n\n".join("\n".join(l.rstrip() for l in f.read_text("utf-8").strip("\ufeff\n").splitlines()) for f in files)
        covers.setdefault(text, []).append(f"{name} ({licence})" + (f" {url}" if url else ""))
    rule = "=" * 80
    blocks = ["\n".join([rule, *names, rule, "", text, ""]) for text, names in covers.items()]
    head = "explorust contains the third-party software listed below, under these licenses.\n"
    pathlib.Path(out).write_text("\n".join([head, *blocks]), "utf-8", newline="\n")
    print(f"{out}: {len(parts)} parts, {len(covers)} texts")


if __name__ == "__main__":
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    main(sys.argv[1])
