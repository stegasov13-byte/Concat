#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
# SPDX-FileCopyrightText: 2026 Jareer Abdullah and Concat contributors
"""What a Tarvelo Studio release says of itself.

    own-release.py VERSION REPO DMG FOLDER

Writes FOLDER/manifest.json, which the program reads to offer the update
(concat-host's updates.rs), and FOLDER/notes.md for the release's page.
What is new comes from release-notes.json, to be rewritten with each
version.
"""

import datetime
import hashlib
import json
import pathlib
import sys


def main() -> None:
    version, repo, dmg, folder = sys.argv[1:]
    package = pathlib.Path(dmg)
    out = pathlib.Path(folder)
    root = pathlib.Path(__file__).resolve().parents[2]
    notes = json.loads((root / "release-notes.json").read_text(encoding="utf-8"))
    manifest = {
        "version": version,
        "published": datetime.datetime.now(datetime.timezone.utc).date().isoformat(),
        "notes": notes,
        "binaries": {
            "macos": {
                "x86_64": {
                    "dmg": {
                        "file": package.name,
                        "url": f"https://github.com/{repo}/releases/download/v{version}/{package.name}",
                        "bytes": package.stat().st_size,
                        "sha256": hashlib.sha256(package.read_bytes()).hexdigest(),
                    }
                }
            }
        },
    }
    out.mkdir(parents=True, exist_ok=True)
    (out / "manifest.json").write_text(
        json.dumps(manifest, ensure_ascii=False, indent=2) + "\n", encoding="utf-8"
    )
    page = "\n".join(f"- {line}" for line in notes["ru"])
    page += "\n\nmacOS, Intel. Сделано на основе Concat (AGPL-3.0).\n"
    (out / "notes.md").write_text(page, encoding="utf-8")


main()
