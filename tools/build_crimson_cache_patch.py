"""Export the reusable parts of the local Crimson graphics cache to the game folder."""

from argparse import ArgumentParser
from hashlib import sha256
import json
from pathlib import Path
import struct
from tempfile import TemporaryDirectory
import zlib

from pack_crimson_shader_seed import FOOTER, HEADER

FOLDER = "crimson-graphics-cache"
BLOCK = 1024 * 1024


def inspect_recipe_books(pipelines):
    shaders = set()
    source = pipelines / "known-shaders.bin"
    size = source.stat().st_size
    with source.open("rb") as stream:
        while stream.tell() < size:
            head = stream.read(37)
            if len(head) != 37 or head[0] >= 8:
                raise ValueError("Invalid shader journal record.")
            length, = struct.unpack_from("<I", head, 33)
            if length == 0 or stream.tell() + length > size:
                raise ValueError("Incomplete shader journal record.")
            shaders.add(head[1:33])
            stream.seek(length, 1)

    recipes = set()
    with (pipelines / "known-pipelines.bin").open("rb") as stream:
        while prefix := stream.read(4):
            if len(prefix) != 4:
                raise ValueError("Incomplete pipeline journal length.")
            length, = struct.unpack("<I", prefix)
            if not 51 <= length <= 1024 * 1024:
                raise ValueError("Invalid pipeline journal length.")
            row = stream.read(length)
            if len(row) != length:
                raise ValueError("Incomplete pipeline journal record.")
            count = row[16]
            end = 17 + 33 * count
            if not 1 <= count <= 8 or end >= length or row[end] > 1:
                raise ValueError("Invalid pipeline recipe.")
            for start in range(17, end, 33):
                if row[start] >= 8 or row[start + 1:start + 33] not in shaders:
                    raise ValueError("A recorded pipeline is missing its shader container.")
            recipes.add(row[:16])
    if not recipes:
        raise ValueError("There are no recorded pipelines to export.")
    return len(shaders), len(recipes)


def pack_record(source, directory):
    encoder = zlib.compressobj(6)
    checksum = sha256()
    destination = directory / f"{source.name}.zlib"
    with source.open("rb") as data, destination.open("wb") as packed:
        length = 0
        for block in iter(lambda: data.read(BLOCK), b""):
            length += len(block)
            checksum.update(block)
            packed.write(encoder.compress(block))
        packed.write(encoder.flush())
    return {"size": length, "sha256": checksum.hexdigest()}


def extract_shaders(launcher, game, destination):
    with launcher.open("rb") as stream:
        stream.seek(-56, 2)
        footer = stream.read(56)
        if footer[:8] != FOOTER:
            raise ValueError("The launcher has no verified portable shader seed.")
        size, archive_size = struct.unpack_from("<QQ", footer, 8)
        base = launcher.stat().st_size - 56 - size
        if base <= 0 or (game / "shaders.rpf").stat().st_size != archive_size:
            raise ValueError("The shader seed belongs to a different game archive.")
        stream.seek(base)
        header = zlib.decompressobj().decompress(stream.read(min(size, 65536)), 16)
        if len(header) != 16 or header[:8] != HEADER:
            raise ValueError("Unknown shader seed format.")
        count, groups = struct.unpack_from("<II", header, 8)
        if not 0 < groups <= count:
            raise ValueError("Invalid shader seed index.")
        stream.seek(base)
        checksum = sha256()
        with destination.open("wb") as patch:
            patch.write(b"CRPATCH1\n")
            remaining = size
            while remaining:
                data = stream.read(min(BLOCK, remaining))
                if not data:
                    raise ValueError("Incomplete shader seed.")
                checksum.update(data)
                patch.write(data)
                remaining -= len(data)
            if checksum.digest() != footer[24:]:
                raise ValueError("The shader seed failed verification.")
            patch.write(footer)
    return count


def main():
    parser = ArgumentParser(description=__doc__)
    parser.add_argument("game", type=Path)
    parser.add_argument("cache", type=Path)
    parser.add_argument("launcher", type=Path)
    args = parser.parse_args()
    game = args.game.resolve(strict=True)
    cache = args.cache.resolve(strict=True) / "pipelines"
    launcher = args.launcher.resolve(strict=True)
    output = (game / FOLDER).resolve()
    if output.parent != game or output.exists():
        raise ValueError(f"The patch destination must be a new folder in the game: {output}")
    files = {
        "shaders": cache / "known-shaders.bin",
        "pipelines": cache / "known-pipelines.bin",
        "early": cache / "early-pipelines.txt",
    }
    snapshots = {p: (p.stat().st_size, p.stat().st_mtime_ns) for p in files.values()}
    shader_containers, recipes = inspect_recipe_books(cache)
    title = game / "game_scarlett_master.exe"
    with title.open("rb") as stream:
        digest = sha256()
        for block in iter(lambda: stream.read(BLOCK), b""):
            digest.update(block)
    with TemporaryDirectory(prefix=".crimson-cache-", dir=game) as temporary:
        staging = Path(temporary).resolve()
        if staging.parent != game:
            raise ValueError("The patch staging directory is outside the game.")
        shader_count = extract_shaders(launcher, game, staging / "shaders.seed")
        manifest = {
            "version": 1,
            "titleSha256": digest.hexdigest(),
            "recordedPipelines": recipes,
            "translatedShaders": shader_count,
            "recordedShaderContainers": shader_containers,
            **{name: pack_record(path, staging) for name, path in files.items()},
        }
        if any((p.stat().st_size, p.stat().st_mtime_ns) != stamp for p, stamp in snapshots.items()):
            raise ValueError("The source pipeline cache changed during export.")
        (staging / "manifest.json").write_text(json.dumps(manifest, indent=2) + "\n", encoding="utf-8")
        staging.rename(output)

    size = sum(path.stat().st_size for path in output.iterdir() if path.is_file())
    print(f"{recipes:,} recorded pipeline recipes, {shader_count:,} translated shader entries")
    print(f"{shader_containers:,} recorded shader containers, {size / 2**20:.1f} MiB total")
    print(output)


if __name__ == "__main__":
    main()
