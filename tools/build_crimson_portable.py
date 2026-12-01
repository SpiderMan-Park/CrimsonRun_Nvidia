"""Embed the verified Crimson executor and default keyboard bindings."""

from argparse import ArgumentParser
from hashlib import sha256
import json
from pathlib import Path
from zipfile import ZipFile
import zlib


def verified(data, file):
    if len(data) != file["size"] or sha256(data).hexdigest() != file["sha256"]:
        raise ValueError(f'This is not the expected portable file: {file["name"]}')
    return data


def main():
    parser = ArgumentParser(description=__doc__)
    parser.add_argument("source", type=Path, help="Verified portable ZIP, its extracted folder, or a locally built Crimson executable")
    parser.add_argument("--local-engine", action="store_true", help="Bundle the Crimson executable you just built from engine/")
    args = parser.parse_args()
    source = args.source.resolve(strict=True)
    assets = Path(__file__).resolve().parents[1] / "src-tauri/assets/crimson-portable"
    manifest = json.loads((assets / "manifest.json").read_text(encoding="utf-8"))
    files = (manifest["engine"], manifest["bindings"])
    if args.local_engine:
        engine = source.read_bytes()
        if source.suffix.lower() != ".exe" or not engine.startswith(b"MZ"):
            parser.error("--local-engine requires the Windows executable built from engine/")
        bindings = verified((assets / "bindings.ini").read_bytes(), manifest["bindings"])
        manifest["engine"] = {
            "name": "Crimson.exe",
            "size": len(engine),
            "sha256": sha256(engine).hexdigest(),
        }
    elif source.is_dir():
        engine, bindings = (verified((source / file["name"]).read_bytes(), file) for file in files)
    else:
        with ZipFile(source) as archive:
            engine, bindings = (verified(archive.read(file["name"]), file) for file in files)

    compressor = zlib.compressobj(level=9, wbits=-15)
    payload = compressor.compress(engine) + compressor.flush()
    (assets / "engine.deflate").write_bytes(payload)
    (assets / "bindings.ini").write_bytes(bindings)
    if args.local_engine:
        (assets / "manifest.json").write_text(json.dumps(manifest, indent=2) + "\n", encoding="utf-8")
    print(f"Embedded the executor and bindings in {len(payload) + len(bindings):,} bytes.")


if __name__ == "__main__":
    main()
