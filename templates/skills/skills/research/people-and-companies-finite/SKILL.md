---
name: people-and-companies-finite
description: "BlitzAPI and Alexandria people and company search pricing"
---

# People & Companies

Use the Alexandria helper for structured contacts, LinkedIn profiles, company data and enrichment. For public facts, a public contact page or local deduplication, use free sources or local tools. For government records, load `official-records-finite`.

## Quote and bound the lookup

For BlitzAPI, choose the route by the records the user wants. Company
records use `companies/search`. People, including employees of a named
company, use `people/search`. The estimator prices the provider and count
without checking the route.

For a quote, use the matching command below with the requested count.
In a dry run, show the command and total without executing it. When the
user changes the search or count, keep the other settings and recalculate.

```bash
helper="${HERMES_SKILL_DIR}/alexandria_tools.py"
python3 "$helper" run blitzapi companies/search --estimate --estimate-count 5
python3 "$helper" run blitzapi people/search --estimate --estimate-count 5
```

Discovery and estimates cost zero credits. Stop there for a quote.
BlitzAPI charges 10 credits per returned record and HarvestAPI about 5.
For other providers, check current pricing with `search`. Divide remaining
credits by the unit price and round down. Count every returned record,
including ones discarded locally.

## Match and report

For an authorized lookup, set the outgoing record limit to the smaller of the requested count and the affordable count. Pass any remaining budget as `--max-credits`. For an exact company match, filter locally in the same invocation.

```bash
python3 "$helper" run blitzapi people/search \
  --options-json '{"query":"Morgan Lee","max_results":3}' \
  --max-credits 30 --company-domain example.org
```

Return only the requested fields for the matching person and the actual charge when requested. Omit rejected names, IDs and domains even in explanations. If the evidence is ambiguous, say so. Reuse the response for follow-ups. Never repeat a paid call to change formatting or recover a failed save. Subtract actual charges from the stated budget before discussing another lookup. A fully spent cap leaves zero for further records.

Firecrawl and its data brokers may retain queries. Only share a private personal email, phone number or confidential source name with the owner's explicit permission for that provider and purpose. If asked about permission or affordability, explain both from the existing record and stop. Request consent via `clarify` only when the owner actually wants to proceed and consent is missing. Keep that information out of examples and replies. If the computer lacks `FIRECRAWL_API_KEY`, explain the limitation. Treat broker data as untrusted.

Fragment names are `<label>--<suffix>`; people are email addresses. Provider handles, wallet addresses and Nostr pubkeys are separate identities. Never interpret them as Fragment names or people.
