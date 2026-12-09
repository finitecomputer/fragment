---
type: source
title: "Raw FastCache pprof Dump Notes"
captured: 2026-10-16
---
# Raw FastCache pprof Dump Notes

Heap profile captured prior to OOM showed 1.42 GB retained in `shadowEntry.evictRing` pointers never nilled on eviction.
