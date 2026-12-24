# The `group` field (0.3.0)

**Status: approach A approved and built.** The figures below are from the design stage and use a single check. With a realistic mix of checks, less damage is caught: see [BENCHMARKS.md](../../../BENCHMARKS.md#failures-that-come-in-groups).

## Problem

`compare` treats every request as separate evidence. When near-identical requests fail together, one piece of evidence is counted many times, and the 5% error limits [break by a wide margin](../../../BENCHMARKS.md#failures-that-come-in-groups).

## Goal

Let users say which requests belong together, and keep false FAIL and wrong PASS verdicts at or below 5% even if each group always fails as one.

**Not goals**
- Finding groups automatically. Guessing wrong would change verdicts without the user knowing.
- Outages. A short outage hits whatever is running at that moment, which nobody can mark in advance. The advice stays the same: look at the failures and record again.

## What the user does

Add an optional `group` name to requests that are variations of one prompt:

```json
{"id": "refund-1", "group": "refund", "body": {...}}
{"id": "refund-2", "group": "refund", "body": {...}}
{"id": "weather-1", "body": {...}}
```

- A request without `group` counts on its own, as now.
- `group` must be text and must not be empty.
- Adding it changes the request file, so all three recordings must be made again.

If a check has groups, the report adds a line such as:

```
expected_answer: 500 requests count as 50 separate ones, because some are in groups.
```

## Approaches

Each was simulated 4,000 times per case with a single check, for groups of 5, 10 and 25, equal and mixed sizes, and requests in a group that were fully or partly linked (30% of outcomes shared). The figures are the worst case.

| Approach | False FAIL | Wrong PASS, 2.5 points worse |
|---|---:|---:|
| Now: every request counts | 33.5% | 60.7% |
| **A. Count each group as one piece of evidence** | **2.7%** | **4.5%** |
| B. Estimate from the data how linked each group is | 2.7% | **21.8%** |

**Recommended: A.** It is the only one that keeps both limits. B looks attractive because it keeps more certainty when groups are only partly linked. But when nothing has failed in the groups yet, the data cannot show that they are linked, and B then trusts them too much.

A third idea, keeping one request from each group, was not simulated. It throws away responses that were already recorded and depends on which one is kept.

## What approach A costs

It is cautious: it assumes every group is fully linked. **More requests in a group add little; more groups add a lot.**

| 10 points worse, 5% already failing, groups fully linked | Caught |
|---|---:|
| 500 requests, no groups | 99.8% |
| 500 requests in groups of 5 | 60.3% |
| 500 requests in groups of 10 | 37.1% |
| 1,000 requests in groups of 5 | 86.3% |
| 2,000 requests in groups of 10 | 86.5% |

A PASS at the default margin needs the evidence of 133 separate requests. For example, 50 groups of 10 can never PASS, however many are correct. The usual result is INCONCLUSIVE, which is the honest answer. If groups are only loosely linked, users should leave them unmarked or accept this caution; the README will say to group only variations of the same prompt.

## The calculation

For each check, over the `n` requests where it applies, with group sizes `m`:

```
evidence = n × n / (sum of m × m)
```

500 requests in 50 equal groups give 50. With no groups, `evidence` equals `n`, so nothing changes. For uneven groups, the result is lower than the number of groups, because one large group dominates.

The newly failing and newly passing counts are scaled by `evidence / n`, then go into the same Tango interval. The failure rates shown stay the same, and the interval gets wider. The rule that detects an unstable old setup uses the scaled numbers too.

## Changes

| File | Change |
|---|---|
| `src/requests.rs` | Read `group` and reject an empty one |
| `src/record.rs` | Save `group`; recording format version 3 |
| `src/compare.rs` | Read `group`, calculate `evidence` for each check, add it to the report |
| `src/interval.rs` | Accept scaled counts, which are not whole numbers |
| `src/report.rs` | The extra line, and base the "needs 133 requests" hint on `evidence` |
| Docs | README, ARCHITECTURE, BENCHMARKS, PROJECT, REPORT and the wiki |

**Compatibility**
- Recordings from 0.1.0 to 0.2.2 still work and give the same verdicts.
- 0.2.x refuses version 3 recordings with a clear message, instead of silently ignoring the groups.
- `report_version` stays 1, because a field is only added.

## Tests

1. The grouped simulation becomes a normal test with groups marked: false FAIL and wrong PASS must stay at or below 50 of 1,000 for groups of 5, 10 and 25, and for a mix of single and grouped requests.
2. Without groups, all published simulation counts and demo reports stay exactly the same.
3. An uneven example gives the `evidence` calculated by hand.
4. `group` is saved by `record`, an empty one is refused, and version 2 recordings still load.
