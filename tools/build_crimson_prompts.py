"""Embed the keyboard prompt changes from the current, locally installed overlay."""

from argparse import ArgumentParser
from hashlib import sha256
import json
from pathlib import Path
import struct

BLOCK = 64 * 1024
ORIGINALS = ("data.rpf", "data/ttdb/ui/platform.ttpf")


def digest(path):
    with path.open("rb") as stream:
        return hashlib_file(stream)


def hashlib_file(stream):
    state = sha256()
    for data in iter(lambda: stream.read(1024 * 1024), b""):
        state.update(data)
    return state.hexdigest()


def difference(base, patch, destination):
    length = base.stat().st_size
    if not length or patch.stat().st_size != length:
        raise ValueError(f"Incompatible files: {base} and {patch}")
    before = sha256()
    after = sha256()
    with base.open("rb") as source, patch.open("rb") as overlay, destination.open("wb") as delta:
        for position in range(0, length, BLOCK):
            original = source.read(BLOCK)
            changed = overlay.read(BLOCK)
            if not original or len(original) != len(changed):
                raise ValueError(f"The overlay changed while reading: {patch}")
            before.update(original)
            after.update(changed)
            if original != changed:
                delta.write(struct.pack("<QI", position, len(original)))
                delta.write(bytes(x ^ y for x, y in zip(original, changed)))
    return {"size": length, "base_sha256": before.hexdigest(), "installed_sha256": after.hexdigest()}


def main():
    parser = ArgumentParser(description=__doc__)
    parser.add_argument("game", type=Path)
    args = parser.parse_args()
    game = args.game.resolve(strict=True)
    assets = Path(__file__).resolve().parents[1] / "src-tauri/assets/crimson-prompts"
    assets.mkdir(parents=True, exist_ok=True)
    overlays = game / "crimson-pc-action-prompts"
    if not all((overlays / Path(source).name).is_file() for source in ORIGINALS):
        overlays = game / "scarlett-pc-action-prompts"
    items = []
    for source in ORIGINALS:
        name = Path(source).name
        items.append(difference(game / source, overlays / name, assets / f"{name}.xor"))
    manifest = {"title_sha256": digest(game / "game_scarlett_master.exe"), "overlays": items}
    (assets / "manifest.json").write_text(json.dumps(manifest, indent=2) + "\n", encoding="utf-8")


if __name__ == "__main__":
    main()
