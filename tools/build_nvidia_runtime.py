"""Embed the verified x64 DLSS and frame generation DLLs from NVIDIA Streamline 2.14.16."""

from argparse import ArgumentParser
from hashlib import sha256
import json
from pathlib import Path
import struct
import zlib

NAME = "nvidia-streamline-2.14.16"


def main():
    parser = ArgumentParser(description=__doc__)
    parser.add_argument("streamline_directory", type=Path)
    args = parser.parse_args()
    directory = args.streamline_directory.resolve(strict=True)
    assets = Path(__file__).resolve().parents[1] / "src-tauri/assets"
    items = json.loads((assets / f"{NAME}.json").read_text(encoding="utf-8"))
    result = bytearray()
    for item in items:
        file = directory / item["name"]
        data = file.read_bytes()
        if len(data) != item["size"] or sha256(data).hexdigest() != item["sha256"]:
            raise ValueError(f"This is not the expected NVIDIA release file: {file}")
        compressor = zlib.compressobj(level=9, wbits=-15)
        compressed = compressor.compress(data) + compressor.flush()
        result += struct.pack("<I", len(compressed)) + compressed
    (assets / f"{NAME}.bin").write_bytes(result)
    print(f"Embedded {len(items)} verified components in {len(result):,} bytes.")


if __name__ == "__main__":
    main()
