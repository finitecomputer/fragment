---
name: polymarket-finite
description: "Read-only Polymarket quotes, prices, history and trades"
version: 1.2.0
author: Hermes Agent + Teknium
tags: [polymarket, prediction-markets, market-data, trading]
---

# Polymarket

Use the bundled Python helper for public reads. It needs no API key and cannot sign orders, trade or access a wallet. [Data contract](https://github.com/Polymarket/agent-skills/blob/main/market-data.md).

1. Search by topic. Check the full question, date, active and closed flags. Use the exact market slug inside the event.
2. Match each outcome to its price and CLOB token by the same array index. The order can vary. Keep token IDs as strings. History needs the outcome token, while trades take the condition ID.
3. Label the measure. A Gamma market snapshot and a CLOB buy or sell quote can differ at the same instant. Report the gap as points above or below the snapshot. Only describe movement using comparable readings over time.
4. For history, give the first and last available samples and compute (last − first) × 100 percentage points from fractional prices. Interval `1m` means one month. Fidelity is minutes between samples.

## Commands

Search:

```bash
python3 ${HERMES_SKILL_DIR}/scripts/polymarket.py search \
  --query "OpenAI funding" \
  --limit 5
```

Trending events:

```bash
python3 ${HERMES_SKILL_DIR}/scripts/polymarket.py trending \
  --limit 10
```

Specific event:

```bash
python3 ${HERMES_SKILL_DIR}/scripts/polymarket.py event \
  --slug "some-event-slug"
```

Specific market:

```bash
python3 ${HERMES_SKILL_DIR}/scripts/polymarket.py market \
  --slug "some-market-slug"
```

Token price and orderbook:

```bash
python3 ${HERMES_SKILL_DIR}/scripts/polymarket.py price --side buy \
  --token-id "TOKEN_ID"

python3 ${HERMES_SKILL_DIR}/scripts/polymarket.py book \
  --token-id "TOKEN_ID" \
  --limit 10
```

Price history and trades:

```bash
python3 ${HERMES_SKILL_DIR}/scripts/polymarket.py history \
  --token-id "CLOB_OUTCOME_TOKEN_ID" \
  --interval 1m \
  --fidelity 30

python3 ${HERMES_SKILL_DIR}/scripts/polymarket.py trades \
  --token-id "CLOB_OUTCOME_TOKEN_ID" \
  --limit 10
```

Machine-readable output:

```bash
python3 ${HERMES_SKILL_DIR}/scripts/polymarket.py search \
  --query "OpenAI funding" \
  --json
```

## Notes

- Gamma API is best for discovery and slugs.
- CLOB API is best for prices, orderbooks, and history.
- Data API is best for recent trades.
- A price of `0.65` implies 65%.
- Gamma returns `outcomes`, `outcomePrices`, and `clobTokenIds` as JSON strings inside JSON; the helper script normalizes those for you.

Fragment names are `<label>--<suffix>`; people are email addresses. Provider handles, wallet addresses and Nostr pubkeys are separate identities. Never interpret them as Fragment names or people.
