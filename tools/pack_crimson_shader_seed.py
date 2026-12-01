#!/usr/bin/env python3
"""Attach the shaders read by a verified Crimson scan to a Windows client build."""

import argparse
import hashlib
from pathlib import Path
import re
import shutil
import struct
from tempfile import NamedTemporaryFile
import zlib

FOOTER = b"CRSEED1\n"
HEADER = b"CRDXIL2\n"
CACHE_LINE = re.compile(
    r"shader (?:from the cache|translated and cached) path=[^\r\n]*"
    r"[\\/]shaders[\\/]([0-9a-f]{2})[\\/]([0-9a-f]{62})"
)


def cache_keys(inventory):
    log = inventory.read_text(encoding="utf-8-sig")
    keys = sorted({"".join(parts) for parts in CACHE_LINE.findall(log)})
    total = re.findall(r"^(\d+) shaders in the cache, \d+ do not translate,", log, re.M)
    if len(total) != 1 or not keys or int(total[0]) != len(keys):
        raise ValueError(f"The inventory does not cover every successful cache entry ({len(keys)} found).")
    return keys


def attach(executable, inventory, cache, archive, output):
    if executable.resolve() == output.resolve():
        raise ValueError("Supply a separate output path for the portable client.")
    keys = cache_keys(inventory)
    groups = {}
    byte_count = 0
    for key in keys:
        file = cache / key[:2] / key[2:]
        data = file.read_bytes()
        if not data.startswith(b"VSH1") or not 12 <= len(data) <= 16 * 1024**2:
            raise ValueError(f"Invalid translated shader cache entry {key}")
        digest = hashlib.sha256(data).digest()
        order = (struct.unpack_from("<I", data, 4)[0], len(data), digest)
        group = groups.setdefault(order, [])
        group.append(key)
        byte_count += len(data)

    output.parent.mkdir(parents=True, exist_ok=True)
    with executable.open("rb") as source:
        if source.read(2) != b"MZ":
            raise ValueError("The base client must be a Windows executable.")
        if source.seek(-56, 2) > 0 and source.read(8) == FOOTER:
            raise ValueError("Use the regular build before attaching the cache.")
        source.seek(0)
        with NamedTemporaryFile(dir=output.parent, prefix=".crimsonrun-", suffix=".tmp", delete=False) as target:
            temporary = Path(target.name)
            try:
                shutil.copyfileobj(source, target, 1024**2)
                start = target.tell()
                hasher = hashlib.sha256()
                encoder = zlib.compressobj(6)

                def write(data):
                    encoded = encoder.compress(data)
                    target.write(encoded)
                    hasher.update(encoded)

                write(HEADER + struct.pack("<II", len(keys), len(groups)))
                for (_, size, digest), group in sorted(groups.items()):
                    key = group[0]
                    data = (cache / key[:2] / key[2:]).read_bytes()
                    if len(data) != size or hashlib.sha256(data).digest() != digest:
                        raise ValueError(f"Cache entry changed while packaging {key}")
                    write(struct.pack("<II", size, len(group)))
                    write(data)
                    write(b"".join(bytes.fromhex(key) for key in group))
                tail = encoder.flush()
                target.write(tail)
                hasher.update(tail)
                compressed = target.tell() - start
                target.write(FOOTER + struct.pack("<QQ", compressed, archive.stat().st_size) + hasher.digest())
                target.close()
                temporary.replace(output)
            finally:
                target.close()
                temporary.unlink(missing_ok=True)
    print(
        f"{len(keys)} cache entries, {len(groups)} distinct translations, "
        f"{compressed / 2**20:.1f} MiB attached ({byte_count / 2**20:.1f} MiB restored)."
    )
    print(output.resolve())


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("executable", "inventory", "shader_cache", "archive", "output"):
        parser.add_argument(name, type=Path)
    args = parser.parse_args()
    attach(args.executable, args.inventory, args.shader_cache, args.archive, args.output)


if __name__ == "__main__":
    main()
