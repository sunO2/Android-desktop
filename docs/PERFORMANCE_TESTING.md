# Performance testing methodology

This document explains how the **Performance** page collects data, how that
maps to Android's standard tooling, and how to run comparisons that are
repeatable enough to trust.

## Industry-standard building blocks

| Standard tool / API | What it measures | How this app relates |
|---|---|---|
| **Macrobenchmark** (Jetpack) | Startup and frame timing through instrumentation, with warmup and multiple iterations, reported as median/P90 | We implement the same *methodology* over ADB: cold/warm launch runs, selectable 1/3/5 iterations, median + min/max, no in-app instrumentation |
| **`am start -W` / ActivityManager** | `TotalTime`, `WaitTime`, `LaunchState` reported by the platform | Used directly for launch tests |
| **`dumpsys gfxinfo`** | App HWUI frames, janky frames, frame-time percentiles, missed vsync/slow-frame counters | Used for app render FPS, windowed jank and cumulative percentiles |
| **FrameTimeline / SurfaceFlinger** | Actual frames presented to the display and their deadlines | `dumpsys SurfaceFlinger --latency <layer>` supplies the **Display FPS** series and refresh rate when an app layer is available |
| **JankStats / FrameMetrics** | In-app per-frame jank state and source | Not injected into third-party apps; our ADB counters are the non-invasive equivalent |
| **Perfetto** | System-wide trace: scheduling, binder, SurfaceFlinger, power rails, atrace | Recommended next step for deep dives; this release does not capture traces yet |
| **`batterystats` / PowerProfile** | Model-based per-UID energy estimate (mAh), CPU/wakelock/radio/sensors breakdown | Used for app power estimates; expected to be coarse and OEM-calibrated |
| **External power monitor** | Real device current/voltage | The only reliable source for absolute power; use for final power sign-off |

## What each panel means

### Launch time

- **Cold launch**: `am force-stop <pkg>` → wait → `am start -W -n <activity>`.
  This is process-cold, not storage-cold; without root we cannot drop page
  caches or ART files.
- **Warm/hot launch**: `HOME` → `am start -W -n <activity>`. The reported
  `LaunchState` tells whether Android considered it WARM or HOT.
- `TotalTime` is the ActivityManager launch measurement, `WaitTime` includes
  wait/dispatch overhead. Neither is exactly "first frame visible"; for that,
  use FrameTimeline/Perfetto or an instrumentation Macrobenchmark.
- Use **Runs = 3 or 5** and compare medians, not one launch. The tool keeps each
  result in the recent-launch table and computes the median/min/max in the
  cold/warm cards.

### Display FPS vs render FPS

- **Render FPS** comes from `gfxinfo` frame-count deltas. It measures UI frames
  produced by the app process, regardless of whether they reached the display.
- **Display FPS** comes from the SurfaceFlinger latency ring buffer for the
  app's buffer layer. It is a presented-frame rate and includes the refresh
  rate reported by the compositor.
- If the app is static, no new buffers are presented. The chart does **not**
  plot a 0-FPS point for an empty window; it leaves a gap and marks the sample
  as `idle`. Zero new frames mean "no new frame was produced", which is
  different from "the app rendered at 0 FPS"; plotting zeros would create fake
  performance cliffs on static screens. Metrics/tables show `—`/`idle` for that
  window, while cumulative gfxinfo counters remain visible.
- Games/`SurfaceView`/video may not be fully represented in `gfxinfo`; the
  SurfaceFlinger series is the better indicator when a layer is available.
- This mirrors how FrameTiming/JankStats consumers report only real frames:
  empty intervals are omitted (or marked inactive), not counted as 0 fps, and
  frame-time percentiles are computed over frames that actually exist.
- Layer names can change after an activity/window restart; the tool re-resolves
  a missing layer on the next sample.

### Jank

`gfxinfo` marks frames that miss their deadline. The dashboard shows:

- windowed jank = Δjanky frames / Δrendered frames
- cumulative jank % since reset
- cumulative P50/P90/P95/P99 and missed-vsync/slow-frame counters

A 1-second window is intentionally responsive but noisy; use a 30–60 second
run and the cumulative percentiles for pass/fail decisions. Android's
`Janky frames` and `Frame deadline missed` counters use the platform's modern
jank definition; legacy counters are available in the raw dump but not used by
the dashboard.

### CPU and memory

- CPU comes from `dumpsys cpuinfo`, which is a recent system-sampled window
  (device-dependent, typically a few seconds). It is useful for relative
  trends, not an instantaneous per-core measurement.
- Memory comes from the App Summary in `dumpsys meminfo`: PSS apportions
  shared pages, RSS includes shared resident pages. Both are snapshots and can
  move with GC, graphics allocations and system reclaim.

### Power

- Battery level/temperature/voltage come from `dumpsys battery`; temperature is
  the battery sensor, not CPU/GPU temperature.
- App power comes from the `Estimated power use (mAh)` list in
  `dumpsys batterystats --charged`, matched to the app UID. The tool prefers
  the finer-grained foreground mAh and falls back to the total UID mAh.
- Average current/power is `ΔmAh / Δhours` and `mA × voltage`. This is an
  energy-model estimate, not a hardware measurement.
- Run for at least 5–10 minutes for power comparisons; short runs are dominated
  by mAh rounding. Keep brightness, network, volume, foreground app and charging
  state identical between runs. For absolute numbers, use an external power
  monitor.

## Recommended test protocol

1. Unlock the device, disable auto-rotate/animations where the scenario allows,
   set fixed brightness and network, and record the device/OS/build ID.
2. Warm up the app once before measuring.
3. For startup: run 3–5 cold and 3–5 warm launches; compare median and P90.
4. For runtime: perform the same scripted scroll/animation for 30–60 seconds.
   Start monitoring first, then run the script; avoid touching the device with
   other tools during the run.
5. For power: run at least 5–10 minutes with a fixed scenario. Prefer an external
   power meter; otherwise compare only same-device, same-condition deltas.
6. Repeat the whole run at least twice and keep the CSV exports with the device
   and build metadata.

## Exporting data

The **Samples** panel has **Copy CSV**, which copies all samples plus the launch
history. The CSV columns are stable and suitable for spreadsheets or CI
artifacts:

```text
seq,elapsed_s,render_fps,display_fps,jank_window_pct,...,p50_ms,...,frame_deadline_missed
```

## Known limits and next steps

- No FrameTimeline/Perfetto trace capture yet; use Perfetto for binder/scheduler
  jank attribution and GPU/power-rail analysis.
- No in-app JankStats instrumentation; arbitrary third-party APKs cannot be
  modified.
- `batterystats` estimates are not a substitute for a power monitor.
- Global CPU percentages and memory snapshots vary with device state; always
  compare medians across repeated runs.

## References

- Android Developers: [Overview of measuring app performance](https://developer.android.com/topic/performance/measuring-performance)
- Android Developers: [Macrobenchmark](https://developer.android.com/topic/performance/benchmarking/macrobenchmark-overview)
- Android Developers: [JankStats](https://developer.android.com/topic/performance/jankstats)
- Perfetto: [FrameTimeline](https://perfetto.dev/docs/data-sources/frametimeline)
- Android Open Source Project: `dumpsys gfxinfo`, `dumpsys SurfaceFlinger`,
  `dumpsys batterystats`
