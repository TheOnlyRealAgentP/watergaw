# Speed limits

Posted speed limits on roads in the United States, for the car view of the Watergaw app. Made from
[OpenStreetMap](https://www.openstreetmap.org/copyright) by `tools/speed` in this repository.

**© OpenStreetMap contributors.** This database is available under the
[Open Database License (ODbL) 1.0](https://opendatacommons.org/licenses/odbl/1-0/), not the AGPL that covers the code.

- Made from Geofabrik's United States extract of 24 December 2026.
- Many roads have no limit here, and some limits are out of date. The sign beside the road is always right.
- Found a wrong one? Fix it on [openstreetmap.org](https://www.openstreetmap.org) and it will be right here after the next refresh.

`v1/<row>/<col>.bin` covers a quarter of a degree: `row = floor((latitude + 90) * 4)`,
`col = floor((longitude + 180) * 4)`. The format is described in `core/src/speed.rs`.
