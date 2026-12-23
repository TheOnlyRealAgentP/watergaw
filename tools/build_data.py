"""Build the small static data files the app ships with.

    python tools/build_data.py sites      # docs/data/sites.json from api.weather.gov
    python tools/build_data.py counties   # docs/data/counties.geojson from Census
    python tools/build_data.py tides      # docs/data/tides.json from NOAA CO-OPS

Counties need geopandas and shapely. Both outputs are committed, so this only
needs rerunning when a radar is added or county lines change.
"""
import io
import json
import re
import sys
import urllib.request
import zipfile
from pathlib import Path

OUT = Path(__file__).resolve().parent.parent / 'docs' / 'data'
UA = {'User-Agent': 'watergaw-radar data build'}


def get(url):
    with urllib.request.urlopen(urllib.request.Request(url, headers=UA), timeout=120) as r:
        return r.read()


def sites():
    d = json.loads(get('https://api.weather.gov/radar/stations?stationType=WSR-88D'))
    out = []
    for f in d['features']:
        p = f['properties']
        lon, lat = f['geometry']['coordinates'][:2]
        sid = p['id']
        out.append({
            'id': sid,
            # Level III files are keyed by the last three letters (KTLX -> TLX).
            'l3': sid[1:],
            'name': p['name'],
            'lat': round(lat, 4),
            'lon': round(lon, 4),
            'elev_m': p['elevation']['value'],
        })
    out.sort(key=lambda s: s['id'])
    (OUT / 'sites.json').write_text(json.dumps(out, separators=(',', ':')))
    print(len(out), 'sites')


def tides():
    """Every place NOAA predicts tides for: [id, name, state, lat, lon].

    Shipped with the page so the nearest one is picked on the device and only
    its ID is ever sent.
    """
    url = 'https://api.tidesandcurrents.noaa.gov/mdapi/prod/webapi/stations.json?type=tidepredictions'
    out = []
    for s in json.loads(get(url))['stations']:
        name = ' '.join(s['name'].split())
        # Some names shout, whole or in part ("GALVESTON, Galveston Channel").
        name = re.sub(r"[A-Z][A-Z'.]{3,}", lambda m: m[0].title().replace("'S", "'s"), name)
        out.append([s['id'], name, s['state'] or '', round(s['lat'], 3), round(s['lng'], 3)])
    out.sort()
    (OUT / 'tides.json').write_text(json.dumps(out, separators=(',', ':'), ensure_ascii=False))
    print(len(out), 'tide stations')


def counties():
    import geopandas as gpd
    from shapely.geometry import mapping
    from shapely.ops import unary_union
    raw = get('https://www2.census.gov/geo/tiger/GENZ2024/shp/cb_2024_us_county_20m.zip')
    tmp = Path('/tmp') if not (OUT.parent.parent / 'tmp').exists() else OUT.parent.parent / 'tmp'
    z = zipfile.ZipFile(io.BytesIO(raw))
    folder = tmp / 'cb_county'
    z.extractall(folder)
    g = gpd.read_file(next(folder.glob('*.shp'))).to_crs(4326)
    # One line per shared edge: county outlines merged so no border is drawn twice.
    lines = unary_union(list(g.boundary))
    geom = mapping(lines)

    def rnd(c):
        return [round(c[0], 4), round(c[1], 4)]
    coords = [[rnd(c) for c in part] for part in geom['coordinates']] if geom['type'] == 'MultiLineString' else [[rnd(c) for c in geom['coordinates']]]
    fc = {'type': 'FeatureCollection', 'features': [{'type': 'Feature', 'properties': {}, 'geometry': {'type': 'MultiLineString', 'coordinates': coords}}]}
    (OUT / 'counties.geojson').write_text(json.dumps(fc, separators=(',', ':')))
    print(len(g), 'counties ->', (OUT / 'counties.geojson').stat().st_size // 1024, 'KB')


if __name__ == '__main__':
    {'sites': sites, 'counties': counties, 'tides': tides}[sys.argv[1]]()
