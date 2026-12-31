# Empirical inputs

Verified on 2026-12-31 UTC. Row counts exclude CSV headers. Hashes cover the exact file bytes, including compression. The benchmark reads the committed snapshots offline.

| File | Records | Columns | SHA-256 |
|---|---:|---:|---|
| [stations.csv.gz](stations.csv.gz) | 133,041 | 3 | `0bae9f0da994ffe2ce90993b58e5ae82615b0af5d4f8c831154a4e2f9e508bb7` |
| [banks.csv](banks.csv) | 4,267 | 6 | `966c2a4df554842cf72f8798588be6687810cd2f4887a8c43148df7acc987f14` |
| [countries.shp](../benchmarks/countries.shp) | 177 | Geometry only | `08e341606e8391e458c3f08deb312de664b56bfae376064c5aa0aee6681a5f55` |

## NOAA GHCN-Daily stations

Menne et al. (2012), [Global Historical Climatology Network Daily, version 3](https://doi.org/10.7289/V5D21VHZ), NOAA National Climatic Data Center. The [station metadata](https://www.ncei.noaa.gov/pub/data/ghcn/daily/ghcnd-stations.txt) response carried a Last-Modified timestamp of 2026-12-11 12:05:17 UTC and SHA-256 `c0269123866a93632092b211a78aa8263a48ebcf8636e361b80351d1b6822056`.

Read the fixed-width [station layout](https://www.ncei.noaa.gov/pub/data/ghcn/daily/readme.txt) in file order. Write station ID (columns 1–11), longitude (22–30) and latitude (13–20) as trimmed strings, in that order. Coordinates use decimal degrees. Retain all 133,041 records, including identical coordinates. Write LF line endings and gzip with no filename and mtime zero. These are station metadata records. The inventory alone cannot establish which stations operated on a particular date.

## FDIC certificate cohort and location snapshot

The staged `/tmp/sota-data/fdic_call_2026q3.csv` contains 4,267 rows and 65 fields, SHA-256 `fefcfe6c3dc66a1372f05e7043cce60dcf2e94c190dac19b9bf28d6f773e4ea8`. Keep only CERT, REPDTE and STALP in source order. Every report date is 2026-09-30. All 4,267 triples occur in the [FDIC BankFind financials query](https://api.fdic.gov/banks/financials?filters=REPDTE%3A20260930&fields=CERT,REPDTE,STALP&limit=10000&format=csv). That response contained 4,284 rows and 4 fields including ID, SHA-256 `77c9f652a462c18b60d3fca280cf9f53f4e93cb96da559ac5c560b0fe2a2c4d0`. The staged subset omits 17 rows. Its original selection rule could not be confirmed.

Left join on CERT to the [FDIC active institutions snapshot](https://api.fdic.gov/banks/institutions?fields=CERT,STALP,LATITUDE,LONGITUDE&filters=ACTIVE%3A1&limit=10000&format=csv) retrieved 2026-12-31. The response contained 4,190 rows and 5 fields including ID, SHA-256 `adeba99427e9ba7549de5cd079f5b4bf8ccbf7b54a4326281ae182430e8b9ac1`. Both certificate keys were unique. Append STALP as location_state, LONGITUDE and LATITUDE in decimal degrees. Use lowercase headers and LF line endings. Preserve 95 unmatched rows with blank location fields.

The 4,172 matched coordinates represent the December lookup. For certificate 3182 the report state is OK and the lookup state is TX. Preserve both. The file cannot establish historical locations, branch coverage or why a match was absent.

## Natural Earth country polygons

[Admin 0 countries at 1:110 million](https://naturalearth.s3.amazonaws.com/110m_cultural/ne_110m_admin_0_countries.zip), version 5.1.1 per the archive's VERSION.txt, [public domain](https://www.naturalearthdata.com/about/terms-of-use/). The existing Shapefile matches the archive's `.shp` member byte for byte. IDs follow shape order. All comparisons use the generalized XY boundaries as supplied. Near coasts or borders, geometric membership can disagree with administrative records.
