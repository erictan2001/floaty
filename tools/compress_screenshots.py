"""Compress documentation screenshots while checking visual error bounds.

Checks whether alpha is actually used, flattens opaque captures to RGB, and
compares lossless PNG against 256-colour median-cut quantization (with and
without Floyd-Steinberg dithering), reporting worst/mean/p99 pixel deltas.
"""

import argparse
import pathlib
import shutil
import tempfile

from PIL import Image, ImageChops, ImageStat


def kb(path: pathlib.Path) -> float:
    return path.stat().st_size / 1024


def stats(orig: Image.Image, cand: Image.Image) -> tuple[int, float, int, float]:
    """Return worst channel delta, mean delta, 99th percentile, and % pixels off by >8."""
    diff = ImageChops.difference(orig.convert("RGB"), cand.convert("RGB"))
    worst = max(ch[1] for ch in diff.getextrema())
    mean = sum(ImageStat.Stat(diff).mean) / 3
    hist = diff.convert("L").histogram()
    total = sum(hist) or 1
    running = 0
    p99 = 0
    for level, count in enumerate(hist):
        running += count
        if running >= total * 0.99:
            p99 = level
            break
    big = sum(hist[9:]) / total * 100
    return worst, mean, p99, big


def compress_file(
    src: pathlib.Path,
    dest: pathlib.Path,
    scratch: pathlib.Path,
    max_mean_delta: float,
) -> None:
    im = Image.open(src)
    im.load()
    alpha = im.convert("RGBA").getchannel("A").getextrema()
    opaque = alpha == (255, 255)
    print(
        f"\n{src.name}  {im.size[0]}x{im.size[1]} {im.mode}  {kb(src):.0f} KB  "
        f'alpha range {alpha} {"(opaque)" if opaque else "(has transparency)"}'
    )

    base = im.convert("RGB") if opaque else im.convert("RGBA")
    cands: dict[str, pathlib.Path] = {}

    flat = scratch / f"{src.name}-rgb-lossless.png"
    base.save(flat, format="PNG", optimize=True, compress_level=9)
    cands["rgb lossless"] = flat

    if opaque:
        q = base.quantize(colors=256, method=Image.MEDIANCUT)
        p1 = scratch / f"{src.name}-q256-median.png"
        q.save(p1, format="PNG", optimize=True)
        cands["q256 median-cut"] = p1

        p2 = scratch / f"{src.name}-q256-median-dither.png"
        base.quantize(
            colors=256,
            method=Image.MEDIANCUT,
            dither=Image.Dither.FLOYDSTEINBERG,
        ).save(p2, format="PNG", optimize=True)
        cands["q256 median + dither"] = p2

    best: tuple[str, pathlib.Path] | None = None
    for label, cand_path in cands.items():
        cand = Image.open(cand_path)
        cand.load()
        worst, mean, p99, big = stats(base, cand)
        print(
            f"  {label:<24} {kb(cand_path):>7.1f} KB   worst {worst:>3}  mean {mean:>5.2f}  "
            f"p99 {p99:>3}  pixels off by >8: {big:>4.1f}%"
        )
        if label.startswith("q256") and mean < max_mean_delta and (best is None or kb(cand_path) < kb(best[1])):
            best = (label, cand_path)

    dest.parent.mkdir(parents=True, exist_ok=True)
    if best:
        before = kb(dest) if dest.exists() else kb(src)
        shutil.copy2(best[1], dest)
        saved = 100 - (kb(dest) / before * 100) if before > 0 else 0
        print(
            f'  -> shipped "{best[0]}": {before:.0f} KB -> {kb(dest):.0f} KB '
            f"({saved:.0f}% smaller)"
        )
    else:
        shutil.copy2(flat, dest)
        print("  -> kept the lossless version (no quantised candidate was clean enough)")


def main() -> int:
    parser = argparse.ArgumentParser(description="Compress PNG screenshots with visual delta checks.")
    parser.add_argument(
        "files",
        nargs="+",
        help="Screenshot filenames or paths to compress",
    )
    parser.add_argument(
        "--source-dir",
        type=pathlib.Path,
        default=pathlib.Path("screenshots"),
        help="Directory containing source screenshots when relative names are given",
    )
    parser.add_argument(
        "--out-dir",
        type=pathlib.Path,
        default=pathlib.Path("screenshots"),
        help="Output directory for compressed screenshots",
    )
    parser.add_argument(
        "--max-mean-delta",
        type=float,
        default=2.5,
        help="Maximum mean RGB delta allowed for 256-colour quantization",
    )
    args = parser.parse_args()

    with tempfile.TemporaryDirectory(prefix="floaty-shots-") as tmp:
        scratch = pathlib.Path(tmp)
        for item in args.files:
            raw = pathlib.Path(item)
            src = raw if raw.is_absolute() or raw.exists() else args.source_dir / raw
            if not src.exists():
                raise SystemExit(f"compress_screenshots: file not found: {src}")
            compress_file(src, args.out_dir / src.name, scratch, args.max_mean_delta)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
