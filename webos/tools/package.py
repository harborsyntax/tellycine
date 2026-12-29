#!/usr/bin/env python3
"""Packs the app into an IPK, the package webOS installs: package.py <program> <output.ipk>

An IPK is an "ar" archive of a version, a description and the files, as Debian's packages are.
"""
import gzip
import io
import json
import pathlib
import sys
import tarfile

ROOT = pathlib.Path(__file__).resolve().parent.parent


def tar(entries):
    """A .tar.gz of (name, contents, mode), with their folders. The same input gives the same bytes."""
    raw = io.BytesIO()
    folders = set()
    with tarfile.open(fileobj=raw, mode="w", format=tarfile.USTAR_FORMAT) as archive:
        for name, contents, mode in entries:
            for folder in reversed(pathlib.PurePosixPath(name).parents):
                if str(folder) != "." and folder not in folders:
                    folders.add(folder)
                    info = tarfile.TarInfo(f"{folder}/")
                    info.type, info.mode = tarfile.DIRTYPE, 0o755
                    archive.addfile(info)
            info = tarfile.TarInfo(name)
            info.size, info.mode = len(contents), mode
            archive.addfile(info, io.BytesIO(contents))
    return gzip.compress(raw.getvalue(), mtime=0)


def ar(members):
    out = bytearray(b"!<arch>\n")
    for name, contents in members:
        out += f"{name:<16}{0:<12}{0:<6}{0:<6}{'100644':<8}{len(contents):<10}`\n".encode()
        out += contents + b"\n" * (len(contents) % 2)
    return bytes(out)


def main(program, output):
    app = json.loads((ROOT / "ipk/appinfo.json").read_text())
    version = next(l for l in (ROOT / "Cargo.toml").read_text().splitlines() if l.startswith("version"))
    if version.split('"')[1] != app["version"]:
        sys.exit("The version in ipk/appinfo.json isn't the one in Cargo.toml")

    folder = f"usr/palm/applications/{app['id']}"
    files = [(f"{folder}/{app['main']}", pathlib.Path(program).read_bytes(), 0o755)]
    files += [(f"{folder}/{f.name}", f.read_bytes(), 0o644) for f in sorted((ROOT / "ipk").iterdir())]
    package = {"id": app["id"], "version": app["version"], "app": app["id"]}
    files.append((f"usr/palm/packages/{app['id']}/packageinfo.json", json.dumps(package).encode(), 0o644))

    control = "\n".join([
        f"Package: {app['id']}",
        f"Version: {app['version']}",
        "Section: misc",
        "Priority: optional",
        "Architecture: arm",
        f"Installed-Size: {sum(len(contents) for _, contents, _ in files)}",
        "Maintainer: Tellycine",
        f"Description: {app['title']}, {app['appDescription']}",
        "webOS-Package-Format-Version: 2",
        "webOS-Packager-Version: x.y.x",
        "",
    ])
    output = pathlib.Path(output)
    output.parent.mkdir(parents=True, exist_ok=True)
    output.write_bytes(ar([
        ("debian-binary", b"2.0\n"),
        ("control.tar.gz", tar([("control", control.encode(), 0o644)])),
        ("data.tar.gz", tar(files)),
    ]))
    print(f"{output}: {app['title']} {app['version']}, {output.stat().st_size / 1024:.0f} KB")


main(*sys.argv[1:])
