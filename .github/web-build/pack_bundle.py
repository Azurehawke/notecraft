#!/usr/bin/env python3
"""Packs NoteCraft's web build (the folder Trunk writes) into one file for the Obsidian plugin.

Usage: python3 pack_bundle.py <build-folder> <out.bin> [--version V] [--commit SHA]

Layout: the 13 bytes "NOTECRAFTAPP1", a 4-byte little-endian header length, the header (UTF-8 JSON:
version, commit, entry js and wasm, the page's styles, and each file's path and size), then each
file's bytes in header order. The plugin checks the file's SHA-256 before using it.
"""
import argparse
import hashlib
import json
import re
import struct
import sys
from pathlib import Path

MAGIC = b"NOTECRAFTAPP1"


def clean(path: str) -> str:
    return re.sub(r"^/?(\./)+", "", path).lstrip("/")


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("build", type=Path)
    parser.add_argument("out", type=Path)
    parser.add_argument("--version", default="")
    parser.add_argument("--commit", default="")
    parser.add_argument("--exclude", action="append", default=[], help="a file to leave out, by name")
    args = parser.parse_args()

    index = (args.build / "index.html").read_text(encoding="utf-8")
    js = re.search(r"""from\s*['"]([^'"]+\.js)['"]""", index)
    wasm = re.search(r"""module_or_path\s*:\s*['"]([^'"]+\.wasm)['"]""", index) or re.search(
        r"""href=["']([^"']+_bg\.wasm)["']""", index
    )
    if not js or not wasm:
        print("Couldn't find the app's .js and .wasm in index.html; is this Trunk's output?", file=sys.stderr)
        return 1
    css = "\n".join(m.strip() for m in re.findall(r"<style[^>]*>(.*?)</style>", index, re.S | re.I))

    files = []
    for path in sorted(p for p in args.build.rglob("*") if p.is_file()):
        rel = path.relative_to(args.build).as_posix()
        if rel != "index.html" and rel not in args.exclude:
            files.append((rel, path.read_bytes()))
    names = {name for name, _ in files}
    entry = {"js": clean(js.group(1)), "wasm": clean(wasm.group(1))}
    for needed in entry.values():
        if needed not in names:
            print(f"index.html names {needed}, which isn't in {args.build}", file=sys.stderr)
            return 1

    header = json.dumps(
        {
            "version": args.version,
            "commit": args.commit,
            "entry": entry,
            "css": css,
            "files": [{"path": name, "size": len(data)} for name, data in files],
        }
    ).encode("utf-8")
    bundle = MAGIC + struct.pack("<I", len(header)) + header + b"".join(data for _, data in files)
    args.out.write_bytes(bundle)
    print(f"{len(files)} files, entry {entry['js']} + {entry['wasm']}")
    print(f"{args.out}: {len(bundle) / 1048576:.1f} MB")
    print(f"sha256 {hashlib.sha256(bundle).hexdigest()}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
