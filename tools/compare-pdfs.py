"""Compares DN Invoicing's PDFs with the original app's, page by page.

    python tools/compare-pdfs.py <out dir>

For every <name>.reference.pdf / <name>.rust.pdf pair in <out dir> it renders both pages at
2x and writes <name>-p<N>.png: reference | Rust | differences (red = pixels that differ).
It prints how many pixels differ on each page. Needs PyMuPDF and Pillow.
"""
import sys
from pathlib import Path

import pymupdf as fitz
from PIL import Image, ImageChops

THRESHOLD = int(sys.argv[2]) if len(sys.argv) > 2 else 40
out = Path(sys.argv[1] if len(sys.argv) > 1 else "pdf-compare")


def pages(path):
    doc = fitz.open(path)
    for page in doc:
        pix = page.get_pixmap(matrix=fitz.Matrix(2, 2), alpha=False)
        yield Image.frombytes("RGB", (pix.width, pix.height), pix.samples)


for ref in sorted(out.glob("*.reference.pdf")):
    name = ref.name[: -len(".reference.pdf")]
    rust = out / f"{name}.rust.pdf"
    if not rust.exists():
        print(f"{name}: no Rust PDF")
        continue
    a, b = list(pages(ref)), list(pages(rust))
    if len(a) != len(b):
        print(f"{name}: {len(a)} reference pages, {len(b)} Rust pages")
    for i, (pa, pb) in enumerate(zip(a, b), 1):
        diff = ImageChops.difference(pa, pb).convert("L").point(lambda v: 255 if v > THRESHOLD else 0)
        changed = sum(1 for v in diff.get_flattened_data() if v)
        total = pa.width * pa.height
        red = Image.new("RGB", pa.size, (255, 255, 255))
        red.paste((220, 0, 0), mask=diff)
        sheet = Image.new("RGB", (pa.width * 3, pa.height), "white")
        for j, im in enumerate((pa, pb, red)):
            sheet.paste(im, (pa.width * j, 0))
        sheet.save(out / f"{name}-p{i}.png")
        print(f"{name} page {i}: {changed} of {total} pixels differ ({100 * changed / total:.3f}%)")
