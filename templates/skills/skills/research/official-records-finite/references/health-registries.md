# FDA, Clinical Trials, Research & Other Registries

Run `python3 ${HERMES_SKILL_DIR}/alexandria_tools.py run <provider> <capability> ...`.

## FDA & Clinical Trials (5 cr/call)

- `fda-gov` `approvals/novel_drug_approvals`: `--options-json '{"year":2023}' --opt query=Leqembi` (`year` is integer).
- `fda-gov` `records/drug_applications`, `records/drug_events`, `records/device_clearances`.
- `clinicaltrials-gov` `clinical-trials/search`: `--opt term=NCT03887455 --options-json '{"page_size":3}'` (valid: `term`, `title`, `condition`, `intervention`, `sponsor`, `status`, `location`, `page_size`, `page_token`, `sort`; **no `query` or `limit` option**).
- **Cost discipline:** Always prefer `clinicaltrials-gov` (5 cr) or keyless ClinicalTrials.gov v2 API over `valyu` (50 cr/call).

## Research, Weather, Aviation & Property (Discover via `search`)

- Scientific papers & proteins: `firecrawl-research-index` (`search`, `read`, `proteins/lookup`).
- Weather & climate: `api-weather-gov`, `nhc-noaa-gov`, `power-larc-nasa-gov`, `services-swpc-noaa-gov`, `faa-gov`.
- Real estate: `zillow-com`, `realtor-ca`, `auction-com`, `vrbo-com`.
- Run `alexandria_tools.py search "<topic>"` (0 cr) first to inspect exact capability paths and pricing.
