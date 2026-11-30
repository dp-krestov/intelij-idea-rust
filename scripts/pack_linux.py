"""Упаковка Linux-сборки в .tar.gz с корректными правами (на Windows tar не знает о флаге исполнения).

Использование:  py -3 scripts/pack_linux.py dist/ferrite-0.1.0-linux-x86_64
"""
import os
import sys
import tarfile

src = sys.argv[1].rstrip("/\\")
root = os.path.basename(src)
out = src + ".tar.gz"
EXECUTABLES = {"ferrite"}


def fix(info: tarfile.TarInfo) -> tarfile.TarInfo:
    info.uid = info.gid = 0
    info.uname = info.gname = "root"
    if info.isdir() or os.path.basename(info.name) in EXECUTABLES:
        info.mode = 0o755
    else:
        info.mode = 0o644
    return info


with tarfile.open(out, "w:gz", compresslevel=9) as tar:
    tar.add(src, arcname=root, filter=fix)
print(out)
