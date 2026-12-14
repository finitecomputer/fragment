# Finance, SEC EDGAR & Macro Reference

Run `python3 ${HERMES_SKILL_DIR}/alexandria_tools.py run <provider> <capability> ...`.

## SEC EDGAR (`sec-gov`, 5 cr/call)

- `filings/filings`: `--opt ticker=AAPL --options-json '{"forms":["10-K"],"limit":5}'` (or `cik`, `from`, `to`).
- `filings/holdings_13f`: `--opt cik=0001067983 --opt report_date=2024-12-31 --options-json '{"limit":200}' --out /tmp/13f.json` (no `cusip` filter in API — save with `--out` and filter in Python).
- `filings/facts_list`: XBRL financial facts (`cik`, `concept`).
- `filings/sections`, `filings/filing`: filing text by `cik` + `accession_number`.

## Macro, Treasury & Markets

- `fred` (1 cr): `series/observations` (`series_id`, `observation_start`, `observation_end`, `units`: `lin` or `pc1`); `series/series`. Common IDs: `CPIAUCSL`, `UNRATE`, `FEDFUNDS`, `DGS10`, `MORTGAGE30US`, `GDP`, `GDPC1`. Note: for quick charts, `trading-agent-finite`'s keyless `fredgraph.csv` is free.
- `tiingo` (1 cr): `prices/eod` (`ticker`, `startDate`, `endDate`) — returns `close`, `adjClose`, `volume`, `divCash`, `splitFactor`.
- `bls-gov` (5 cr): `economic-statistics/bls_cpi`, `bls_unemployment_rate`, `bls_series`.
- `treasury-fiscal-data`: `auctions/results`, `buybacks/operations`.
- `fiscal-ai`: `fund-letters/list`, `fund-letters/detail`, `fund-letters/investors`.
- `cftc`, `marketstack`, `twelvedata`, `stockanalysis-com`, `hyperliquid-xyz`: run `search` (0 cr) to check exact options and pricing first.
