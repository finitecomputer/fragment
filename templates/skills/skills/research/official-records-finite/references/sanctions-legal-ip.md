# Sanctions, Legal, Courts & IP Reference

Run `python3 ${HERMES_SKILL_DIR}/alexandria_tools.py run <provider> <capability> ...`.

## Sanctions & Compliance (5 cr/call)

- `sanctionssearch-ofac-treas-gov` `sanctions/search`: `--opt name="LAZARUS GROUP"` (returns `entity_id`, `list`, `programs`).
- `sanctionssearch-ofac-treas-gov` `sanctions/entity`: `--opt entity_id=27307` (`entity_id` MUST be string; `--opt` handles this automatically).
- `opensanctions-org` `sanctions-screening/search_entities`: `--opt q="Gazprombank"` (valid: `q`, `datasets`, `countries`, `schema`, `scope`, `topics`, `program_id`, `continuation`; **no `limit` option**).
- `opensanctions-org` `sanctions-screening/get_entity`: `--opt entity_id=ofac-27307`.
- `sanctionslist-fcdo-gov-uk` `sanctions-screening/search`: `--opt q="<name>"` (UK FCDO list).
- Other lists (`mof-go-jp`, `webgate-ec-europa-eu`, `echo-epa-gov`): run `search` (0 cr) for options.

## Patents & Trademarks (`uspto-gov`, 5 cr/call)

- `intellectual-property/assignments`: `--opt kind=patent --opt property=10000000 --opt search_by=patentNumber` (`search_by` must be `patentNumber`, `applicationNumber`, `publicationNumber`, `serialNumber`, or `registrationNumber`).
- `intellectual-property/trademark_status`: `--opt serial_number=73769128` (bypasses TSDR 401 auth).
- `intellectual-property/patent_search`, `patent_document`, `trademark_search`.

## Courts, Regulations & Statutes (5 cr/call)

- `courtlistener-com` `opinions/search_opinions`: `--opt case_name="Loper Bright" --opt docket_number=22-451` (valid: `case_name`, `citation`, `court`, `docket_number`, `filed_after`, `filed_before`, `judge`, `query`; **uses `query`, NOT `q`**).
- `ecfr-gov` `regulations/section`: `--opt title=17 --opt section=240.10b-5` (`title` MUST be string).
- `govinfo-gov` `legislation/uscode_section`, `law-cornell-edu` `legislation/get_us_code_section`, `law-justia-com` `statutes/statute_section`.
