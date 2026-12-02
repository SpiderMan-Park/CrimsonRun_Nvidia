"""Stage only pinned Microsoft redistribution inputs. Never use DLLs from System32."""
from argparse import ArgumentParser
from hashlib import sha256
import json
from pathlib import Path
import shutil
import struct
import zlib

def main():
    parser = ArgumentParser(description=__doc__)
    parser.add_argument("webview_cab", type=Path)
    parser.add_argument("vc_redist_crt", type=Path)
    args = parser.parse_args()
    assets = Path(__file__).resolve().parents[1] / "src-tauri/assets"
    spec = json.loads((assets / "webview2-x64.json").read_bytes())["archive"]
    with args.webview_cab.open('rb') as src:
        digest = sha256()
        for block in iter(lambda: src.read(1024 * 1024), b''):
            digest.update(block)
    if args.webview_cab.stat().st_size != spec["size"] or digest.hexdigest() != spec["sha256"]:
        raise ValueError("Unexpected WebView2 Fixed Version x64 CAB")
    dlls = bytearray()
    for f in json.loads((assets / "vc-runtime.json").read_bytes()):
        data = (args.vc_redist_crt / f["name"]).read_bytes()
        if len(data) != f["size"] or sha256(data).hexdigest() != f["sha256"]:
            raise ValueError("Unexpected Microsoft redistributable: " + f["name"])
        encoder = zlib.compressobj(9, zlib.DEFLATED, -15)
        compressed = encoder.compress(data) + encoder.flush()
        dlls += struct.pack("<I", len(compressed)) + compressed
    (assets / "vc-runtime.bin").write_bytes(dlls)
    if args.webview_cab.resolve() != (assets / spec["name"]).resolve():
        shutil.copyfile(args.webview_cab, assets / spec["name"])
    print("Staged the verified WebView2 Runtime and Microsoft x64 VC libraries.")

if __name__ == "__main__":
    main()
