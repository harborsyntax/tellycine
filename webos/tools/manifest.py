#!/usr/bin/env python3
"""Writes what webOS Homebrew Channel reads to install and update the app: manifest.py <package> <its
address> <file>. The rest comes from ipk/appinfo.json."""

import hashlib
import json
import sys
from pathlib import Path

REPOSITORY = "harborsyntax/tellycine"

package, address, to = Path(sys.argv[1]), sys.argv[2], Path(sys.argv[3])
app = json.loads((Path(__file__).resolve().parents[1] / "ipk/appinfo.json").read_text(encoding="utf-8"))
content = package.read_bytes()
manifest = {
    "id": app["id"],
    "version": app["version"],
    "type": app["type"],
    "title": app["title"],
    "appDescription": app["appDescription"],
    "iconUri": f"https://raw.githubusercontent.com/{REPOSITORY}/main/webos/ipk/{app['largeIcon']}",
    "sourceUrl": f"https://github.com/{REPOSITORY}",
    "rootRequired": True,
    "ipkUrl": address,
    "ipkHash": {"sha256": hashlib.sha256(content).hexdigest()},
    "ipkSize": len(content),
}
to.write_text(json.dumps(manifest, indent=2) + "\n", encoding="utf-8")
