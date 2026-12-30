#!/usr/bin/env python3
"""Writes the licences of everything that's built into the app: licences.py <file>. Run after building,
which is what downloads the libraries' source."""

import json
import os
import subprocess
import sys
from pathlib import Path

TARGET = "armv7-unknown-linux-gnueabi"
NAMES = ("licen", "copying", "notice", "unlicense", "copyright")


def cargo(*arguments):
    return subprocess.run(["cargo", *arguments, "--locked"], check=True, capture_output=True, text=True).stdout


def texts(folder):
    files = (f for f in sorted(folder.iterdir()) if f.is_file() and f.name.lower().startswith(NAMES))
    return [f.read_text(encoding="utf-8", errors="replace").strip() for f in files]


def heading(source):
    """The licence some libraries only have at the top of their code."""
    comment = source.read_text(encoding="utf-8").partition("*/")[0] if source.is_file() else ""
    lines = [line.strip().lstrip("/*").strip() for line in comment.splitlines()]
    return ["\n".join(lines).strip()] if "Copyright" in comment and "Permission is hereby granted" in comment else []


# Only what's in the app, and not what builds or tests it.
tree = cargo("tree", "-p", "tellycine", "-e", "normal", "--target", TARGET, "--prefix", "none", "-f", "{p}")
used = {tuple(line.split()[:2]) for line in tree.splitlines() if line.strip()}
packages = json.loads(cargo("metadata", "--format-version", "1", "--filter-platform", TARGET))["packages"]

packages = [p for p in packages if p["source"] and (p["name"], "v" + p["version"]) in used]
packages.sort(key=lambda p: p["name"])

# Some come without their project's licence, when others from the same project have it.
projects = {}
for package in packages:
    found = texts(Path(package["manifest_path"]).parent)
    if found and package["repository"]:
        projects.setdefault((package["repository"], package["license"]), found)

# Each text once, with everything it's for.
shared, listed = {}, []
for package in packages:
    name = f"{package['name']} {package['version']}"
    listed.append(f"{name}: {package['license']}, {package['repository'] or 'https://crates.io/crates/' + package['name']}")
    folder = Path(package["manifest_path"]).parent
    found = texts(folder) or heading(folder / "src/lib.rs") or projects.get((package["repository"], package["license"]))
    if not found:
        sys.exit(f"{name} comes without its licence: find it, and add it here")
    for text in found:
        shared.setdefault(text, []).append(name)

sdk = Path(os.environ.get("WEBOS_SDK", Path.home() / "webos-sdk"))
for text in texts(sdk / "sdl-webos/share/licenses/SDL2"):
    shared.setdefault(text, []).append("SDL for webOS")
listed.append("SDL for webOS: Zlib, https://github.com/webosbrew/SDL-webOS")
listed.append("SQLite: public domain, https://sqlite.org")
listed.append("The Rust standard library: MIT OR Apache-2.0, https://github.com/rust-lang/rust")
rust = subprocess.run(["rustc", "--print", "sysroot"], check=True, capture_output=True, text=True).stdout.strip()
terms = (Path(rust) / "share/doc/rust/licenses/MIT.txt").read_text(encoding="utf-8")
terms = "Copyright (c) The Rust Project Contributors\n\n" + terms[terms.index("Permission is hereby granted"):].strip()
shared.setdefault(terms, []).append("The Rust standard library")

line = "\n\n" + "-" * 80 + "\n"
own = (Path(__file__).resolve().parents[2] / "LICENSE").read_text(encoding="utf-8").strip()
with open(sys.argv[1], "w", encoding="utf-8") as out:
    out.write("Tellycine for webOS\n\n" + own + line)
    out.write("It's made with these libraries. Their licences follow.\n\n" + "\n".join(listed))
    for text, names in shared.items():
        out.write(line + ", ".join(names) + "\n\n" + text)
    out.write("\n")
