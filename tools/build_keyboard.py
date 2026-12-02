"""Rebuild the embedded BC7 mips from the launcher's SVG. Requires Pillow, numpy and Playwright/Edge."""
from pathlib import Path
from io import BytesIO
from PIL import Image
from playwright.sync_api import sync_playwright
import numpy as np

def blocks(im):
    # BC7 mode 6: two shared-parity RGBA endpoints, 4-bit indices.
    a = np.asarray(im, dtype=np.float32)
    a = np.pad(a, ((0, -im.height % 4), (0, -im.width % 4), (0, 0)), mode='edge')
    a = a.reshape(a.shape[0] // 4, 4, a.shape[1] // 4, 4, 4).transpose(0, 2, 1, 3, 4).reshape(-1, 16, 4)
    n = np.arange(len(a))
    v = a[n, :, a.var(axis=1).argmax(axis=1)]
    e0, e1 = a[n, v.argmin(axis=1)], a[n, v.argmax(axis=1)]
    direction = e1 - e0
    dist = ((a - e0[:,None,:]) * direction[:,None,:]).sum(axis=2)
    idx = np.rint((15 * dist / np.maximum(1, (direction**2).sum(axis=1))[:,None]).clip(0, 15)).astype(int)
    for l, r, row in zip(e0.astype(int), e1.astype(int), idx):
        if row[0] > 7:
            l, r, row = r, l, 15 - row
        bits = 64 | (int(l[3] & 1) << 63) | (int(r[3] & 1) << 64)
        for j, c in enumerate(zip(l, r)):
            bits |= (int(c[0]) >> 1) << (7 + 14*j)
            bits |= (int(c[1]) >> 1) << (14 + 14*j)
        for j, value in enumerate(row):
            bits |= int(value) << (65 if j == 0 else 64 + 4*j)
        yield bits.to_bytes(16, 'little')

root = Path(__file__).resolve().parents[1]
svg = (root/'src/assets/keyboard.svg').read_text('utf-8')
# The title stretches the 2:1 texture to 1.46:1. Center it in that space.
with sync_playwright() as pv:
    b = pv.chromium.launch(channel='msedge')
    page = b.new_page(viewport={'width': 2048, 'height': 1396})
    page.set_content('<style>body{margin:0}svg{width:100%;height:100%}</style>' + svg)
    im = Image.open(BytesIO(page.screenshot(omit_background=True))).convert('RGBA')
    b.close()
out = root/'engine/crates/victory-gpu/src/keyboard.bc7'
with out.open('wb') as f:
    for mip in range(11):
        size = (1024 >> mip, max(1, 512 >> mip))
        f.write(b''.join(blocks(im.resize(size, Image.Resampling.LANCZOS))))
