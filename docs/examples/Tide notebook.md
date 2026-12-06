# Tide notebook

On the first spring tide in April, we walked the same stretch of shore twice. **Does the reed bed fill as quickly as the jetty?**

## The transect

At each station we read the staff gauge before stepping into the water.

```mermaid
flowchart LR
    A[Jetty] --> B[Creek] --> C[Reeds]
```

| Station | Habitat | 08:00 | 09:00 |
| --- | --- | ---: | ---: |
| A · Jetty | Open water | 42 cm | 64 cm |
| B · Creek | Tidal channel | 28 cm | 43 cm |
| C · Reeds | Salt marsh | 12 cm | 18 cm |

## Reading the rise

The jetty rose **22 cm** while the reeds gained only **6 cm**. At the jetty, the hourly rise was:

$$
r = \frac{h_2 - h_1}{t_2 - t_1} = \frac{64 - 42}{1} = 22 \;\mathrm{cm/h}
$$

### Before the next tide

- [x] Photograph each gauge at low water.
- [ ] Repeat the walk on a neap tide.

## Field method

> Read the waterline, not the wet mark left by the last wave.

1. Start at the jetty on the hour.
2. Follow the boardwalk inland, visiting the stations in the same order.
3. Compare the change at each station, not their absolute water depths.

We keep the raw readings in `gauges.csv` and calculate the rise for *each* station:

```python
def hourly_rise(start_cm, end_cm, hours=1):
    return (end_cm - start_cm) / hours
```

### Station map

![[Marsh transect.excalidraw]]

---

For a primer on spring and neap tides, see [NOAA's guide to tides](https://oceanservice.noaa.gov/facts/springtide.html).
