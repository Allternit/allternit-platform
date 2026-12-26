"""Read a Linux x64 Bun ELF without executing it. Writes one JSON object."""
import json
import mmap
import struct
import sys
from pathlib import Path


def inspect(path):
    with path.open("rb") as fp, mmap.mmap(fp.fileno(), 0, access=mmap.ACCESS_READ) as image:
        if image[:6] != b"\x7fELF\x02\x01":
            raise ValueError("expected little-endian ELF64")
        table, = struct.unpack_from("<Q", image, 40)
        stride, count, index = struct.unpack_from("<HHH", image, 58)
        if stride != 64 or index >= count or table + count * stride > len(image):
            raise ValueError("invalid ELF section table")

        def section(i):
            return struct.unpack_from("<IIQQQQIIQQ", image, table + stride * i)

        names, length = section(index)[4:6]
        sizes = {}
        encoding = "unknown"
        for i in range(count):
            name, kind, _, _, start, size = section(i)[:6]
            if kind in (0, 8):  # NULL and NOBITS consume no file bytes
                continue
            end = image.find(b"\0", names + name, names + length)
            if end < 0 or start + size > len(image):
                raise ValueError("invalid ELF section")
            key = image[names + name:end].decode("ascii")
            sizes[key] = sizes.get(key, 0) + size
            if key == ".bun":
                # Identify known single-entry Bun source prefixes. Never infer
                # the encoding of arbitrary binary assets or AOT code.
                prefix = image[start:start + min(size, 512)]
                if "// @bun".encode("utf-16le") in prefix:
                    encoding = "utf-16le"
                elif b"// @bun" in prefix:
                    encoding = "8-bit"
        return dict(file=path.name, executable_bytes=len(image),
                    outside_bun_section_bytes=len(image) - sizes.get(".bun", 0),
                    source_prefix=encoding, sections=sizes)


if __name__ == "__main__":
    print(json.dumps(inspect(Path(sys.argv[1])), sort_keys=True))
