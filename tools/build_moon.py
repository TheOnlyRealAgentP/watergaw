"""Real moon pictures for every 10 degrees of its phase, from NASA.

NASA's Scientific Visualization Studio publishes the moon for every hour of
2026, made from Lunar Reconnaissance Orbiter photos and heights with that
hour's sunlight on them (https://svs.gsfc.nasa.gov/5587, public domain; credit
"NASA's Scientific Visualization Studio"). This takes one month of them, turns
each so the moon's north is up, and cuts out the disc.

    python tools/build_moon.py [folder ...]

Writes 00.webp (new) to 35.webp (350 degrees, thin waning crescent) into
docs/moon, and any other folders given. Needs Pillow and NumPy.
"""
import io
import math
import sys
import urllib.request
from concurrent.futures import ThreadPoolExecutor
from datetime import datetime, timedelta, timezone
from pathlib import Path

import numpy as np
from PIL import Image, ImageDraw

FRAMES = 'https://svs.gsfc.nasa.gov/vis/a000000/a005500/a005587/frames/730x730_1x1_30p/moon.%04d.jpg'
START = datetime(2026, 1, 1, tzinfo=timezone.utc)
SIZE = 240
sin = lambda d: math.sin(math.radians(d))
cos = lambda d: math.cos(math.radians(d))


def sky(t):
    """(phase angle, position angle of the moon's north pole) in degrees; Meeus, main terms only."""
    T = ((t - datetime(2000, 1, 1, 12, tzinfo=timezone.utc)).total_seconds() / 86400) / 36525
    L = 218.3164477 + 481267.88123421 * T
    D = 297.8501921 + 445267.1114034 * T
    M = 357.5291092 + 35999.0502909 * T
    N = 134.9633964 + 477198.8675055 * T
    F = 93.2720950 + 483202.0175233 * T
    node = 125.0445479 - 1934.1362891 * T
    lon = (L + 6.289 * sin(N) + 1.274 * sin(2 * D - N) + 0.658 * sin(2 * D) + 0.214 * sin(2 * N) - 0.185 * sin(M) - 0.114 * sin(2 * F)
           + 0.059 * sin(2 * D - 2 * N) + 0.057 * sin(2 * D - M - N) + 0.053 * sin(2 * D + N) + 0.046 * sin(2 * D - M))
    lat = 5.128 * sin(F) + 0.281 * sin(N + F) + 0.278 * sin(N - F) + 0.173 * sin(2 * D - F)
    sun = 280.46646 + 36000.76983 * T + 1.9146 * sin(M) + 0.02 * sin(2 * M)
    eps, tilt = 23.4393, 1.54242
    ra = math.degrees(math.atan2(sin(lon) * cos(eps) - math.tan(math.radians(lat)) * sin(eps), cos(lon)))
    b = math.degrees(math.asin(-sin(lon - node) * cos(lat) * sin(tilt) - sin(lat) * cos(tilt)))
    x, y = sin(tilt) * sin(node), sin(tilt) * cos(node) * cos(eps) - cos(tilt) * sin(eps)
    w = math.degrees(math.atan2(x, y))
    pole = math.degrees(math.asin(max(-1, min(1, math.hypot(x, y) * cos(ra - w) / cos(b)))))
    return (lon - sun) % 360, pole


def main():
    month = [START + timedelta(hours=h) for h in range(24 * 250, 24 * 282)]
    sky_at = [(t, *sky(t)) for t in month]
    picks = [min(sky_at, key=lambda s: abs((s[1] - a + 180) % 360 - 180)) for a in range(0, 360, 10)]

    def get(p):
        n = round((p[0] - START).total_seconds() / 3600) + 1
        req = urllib.request.Request(FRAMES % n, headers={'User-Agent': 'Mozilla/5.0'})
        return Image.open(io.BytesIO(urllib.request.urlopen(req, timeout=60).read())).convert('RGB')

    with ThreadPoolExecutor(6) as pool:
        frames = list(pool.map(get, picks))

    folders = [Path(__file__).resolve().parent.parent / 'docs/moon', *map(Path, sys.argv[1:])]
    for i, (img, (t, angle, pole)) in enumerate(zip(frames, picks)):
        # The disc is centred; its width follows the distance that hour. Measure it
        # along the axis, which is lit at every phase except around new moon.
        img = img.rotate(-pole, Image.BICUBIC)
        a = np.asarray(img.convert('L')).astype(int)
        rows = np.flatnonzero((a > 24).sum(axis=1) > 0)
        r = (rows[-1] - rows[0] + 1) / 2 if len(rows) and 30 <= angle <= 330 else None
        frames[i] = (img, r)
        print(f'{i:02d} {t:%b %d %H}h phase {angle:5.1f} pole {pole:6.1f} radius {r}')
    known = [(i, r) for i, (_, r) in enumerate(frames) if r]
    for i, (img, r) in enumerate(frames):
        r = r or np.interp(i if i > 17 else i + 36, [k for k, _ in known] + [k + 36 for k, _ in known], [v for _, v in known] * 2)
        c = img.width / 2
        disc = img.crop((round(c - r), round(c - r), round(c + r), round(c + r))).resize((SIZE, SIZE), Image.LANCZOS)
        mask = Image.new('L', (SIZE * 4, SIZE * 4), 0)
        ImageDraw.Draw(mask).ellipse((3, 3, SIZE * 4 - 4, SIZE * 4 - 4), fill=255)
        disc.putalpha(mask.resize((SIZE, SIZE), Image.LANCZOS))
        for f in folders:
            f.mkdir(parents=True, exist_ok=True)
            disc.save(f / f'{i:02d}.webp', quality=84, method=6)


if __name__ == '__main__':
    main()
