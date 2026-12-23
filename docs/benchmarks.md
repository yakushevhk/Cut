# Studio benchmarks

This page is the reproducible performance baseline for Cut Studio. It measures how quickly the editor becomes interactive, how much CPU and memory it uses while idle, playing, scrubbing, and exporting, and how large the resulting binary is.

The numbers below are a reference measurement, not a guarantee. They were produced on the exact hardware, software, project, and methodology described here so regressions can be compared like-for-like.

## Headline results

Measured on 2026-12-23 with the optimized release build:

- An empty 720p project is interactive in **174 ms** median and uses **119 MiB PSS** after startup.
- The bundled Matrix demo is interactive in **336 ms** median and uses **136 MiB PSS** after warm-cache startup.
- Cold demo startup remains interactive in **288 ms** median because thumbnail generation is asynchronous; memory is temporarily higher while thumbnail workers finish.
- Steady 720p/30 demo playback averages **227% CPU** — about **2.27 logical cores**, or **28%** of the 8-core benchmark VM — with **505 MiB peak PSS**.
- Warm idle after playback and scrubbing averages **1.3% CPU** and retains **236 MiB PSS**.
- Exporting the 12-second demo to standard MP4 takes **7.16 s** (**1.68× realtime**), averages **462% CPU**, and peaks at **615 MiB PSS**.
- The release `studio` binary is **72.21 MiB** before stripping and **53.40 MiB** after `strip`.

CPU is reported in core-percent: `100%` means one fully occupied logical CPU core. On the 8-logical-core reference VM the machine-wide ceiling is `800%`.

## Reference environment

| Component | Value |
| --- | --- |
| OS | Ubuntu 22.04.5 LTS |
| Kernel | Linux 6.8.0-1060-aws |
| CPU | Intel Xeon virtual processor, 8 logical CPUs |
| RAM | 31.34 GiB |
| Rust | rustc 1.100.0 |
| FFmpeg | 4.4.2-0ubuntu0.22.04.1 |
| Compositor | nested Weston 9.0.0, 1280×800 X11 backend, no input |
| OpenGL renderer | Mesa llvmpipe 23.2.1 — software rendering |
| Audio device | none in the benchmark VM |
| Build | `cargo build --release --bin studio` |
| Window size | 1280×800 |

The software OpenGL renderer makes this a conservative UI CPU measurement. A desktop with working GPU acceleration should need less CPU for window compositing. The FFmpeg compositing and export filtergraphs remain primarily CPU-bound either way.

The VM has no audio device. Startup and the first playback still build the project audio mix, but successful audio output is not included in playback CPU. A normal desktop may add a small amount of audio-output work.

## Benchmark workload

The main workload is [`examples/demo/demo.project.json`](../examples/demo/demo.project.json):

| Property | Value |
| --- | --- |
| Timeline duration | 12.0 s |
| Canvas | 1280×720, 30 fps |
| Tracks | 4 |
| Clips | 7 |
| Referenced media | 4.21 MiB |
| Primary video | 1280×720 H.264 at 30 fps with AAC audio |
| Composition features | cuts, dissolve transitions, animated titles, picture-in-picture overlay, masks, keyframes, music and trailer audio |

The startup baseline also uses [`examples/empty.project.json`](../examples/empty.project.json), a valid editable project with the same canvas and no media or tracks.

## Startup results

Startup time is measured from process spawn until Studio has processed the first command on its local control channel. The nested Weston compositor is already running, so this measures Studio startup rather than system boot or display-server startup. TCP accept time is reported separately because a socket can exist before the UI event loop is actually responsive.

The standard measurement performs one discarded warmup launch first. This represents the repeatable returning-user case where the binary, fonts, media metadata, and thumbnail caches are already present in the operating system or application caches.

| Workload | Cache state | TCP accept median | Interactive median | Interactive range | RSS after ready | PSS after ready |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| Empty project | warm | 81.8 ms | **173.6 ms** | 163.4–244.6 ms | 168.09 MiB | **118.75 MiB** |
| Matrix demo | warm | 81.8 ms | **336.0 ms** | 286.6–513.8 ms | 184.63 MiB | **135.57 MiB** |
| Matrix demo | cold filmstrip cache | 81.7 ms | **288.4 ms** | 286.4–306.8 ms | 273.26 MiB | **210.86 MiB** |

Notes:

- Memory is sampled 250 ms after the UI becomes responsive.
- The warm demo range is noisy because asynchronous media workers can still be finishing around the readiness measurement. The median is the stable value.
- Cold filmstrip memory is transient: thumbnail ffmpeg workers are still active at the sampling instant. Once they finish, memory settles toward the warm baseline.
- Cold startup can be as fast as or faster than warm startup for interactivity because thumbnail generation is asynchronous; Studio does not block the editor on timeline thumbnails.
- Startup does **not** mean every thumbnail, waveform, or preview frame has finished loading. It means the application is interactive.

## Runtime CPU and memory

Each runtime scenario is measured for ten seconds in one Studio process. RSS and PSS are summed across the Studio process group, including ffmpeg helper processes. Weston and the rest of the desktop are excluded.

| Scenario | CPU avg | CPU peak | RSS avg | RSS peak | PSS avg | PSS peak | Peak processes |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Idle after opening demo | 0.79% | 9.08% | 185.14 MiB | 185.14 MiB | 135.70 MiB | 135.70 MiB | 1 |
| First playback from zero | 246.28% | 557.38% | 526.68 MiB | 671.25 MiB | 449.62 MiB | 569.67 MiB | 3 |
| Steady playback, second pass | 227.06% | 483.32% | 530.75 MiB | 573.63 MiB | 463.99 MiB | 505.26 MiB | 3 |
| Aggressive scrubbing | 132.16% | 619.95% | 328.64 MiB | 653.51 MiB | 268.07 MiB | 505.26 MiB | 5 |
| Warm idle after playback/scrubbing | 1.29% | 17.71% | 286.34 MiB | 286.34 MiB | 235.52 MiB | 235.52 MiB | 1 |

### What the scenarios mean

- **Idle after opening demo** — project loaded, timeline visible, no playback or editing.
- **First playback from zero** — includes first audio-mix preparation, stream construction, and cold decode/filtergraph work.
- **Steady playback** — a second forward pass from zero. Media metadata and audio preparation are warm, but seeking back starts a fresh video stream. This is the best indicator of continuous playback cost.
- **Aggressive scrubbing** — a scrub command every 100 ms through positions 0.0, 2.4, 4.8, 7.2, 9.6, 11.5, 8.0, 5.0, and 2.0 seconds. This intentionally stresses the per-frame renderer and cache more than normal timeline dragging.
- **Warm idle** — shows memory retained by decoded preview frames, thumbnails, waveforms, GPUI resources, and caches after activity stops.

### CPU attribution

The benchmark records per-process CPU in the machine-readable JSON. The main final-run contributors were:

| Scenario | `studio` | Main composited `ffmpeg` stream/export workers | Notes |
| --- | ---: | ---: | --- |
| First playback | 136.96% | 69.81% | small short-lived probe/render helpers make up most of the rest |
| Steady playback | 149.76% | 72.46% | about 2.2 cores total |
| Scrubbing | 60.07% | several workers around 22% each | parallelism is bursted, not constant |
| Export | 150.39% | 156.38% and 153.31% in sequential ffmpeg phases | UI remains alive during export |

The `studio` process cost is high in this benchmark because Mesa llvmpipe performs GL rendering in software. FFmpeg's cost is the actual compositing/decode/filtergraph work.

## Export benchmark

The export scenario uses Studio's standard MP4 export path through the real application control channel. It includes the same compositing pipeline as the interactive project, not a simplified benchmark-only renderer.

| Metric | Result |
| --- | ---: |
| Source timeline | 12.0 s |
| Wall-clock export time | **7.157 s** |
| Throughput | **1.68× realtime** |
| Output size | 1.94 MiB |
| CPU average | 461.76% |
| CPU peak | 663.27% |
| RSS average / peak | 559.79 / 679.61 MiB |
| PSS average / peak | 496.85 / 615.11 MiB |
| Peak process count | 2 |

Export intentionally uses multiple cores. The average of 462% means about 4.6 of the 8 logical cores were occupied over the export.

## Binary size

| Binary | Size | Notes |
| --- | ---: | --- |
| `target/release/studio` | 72.21 MiB | normal Cargo release binary, symbols retained |
| manually stripped release binary | 53.40 MiB | result of `strip`; typical for packaged binaries |

Cut does not currently change Cargo's default release stripping behavior. Linux packaging systems commonly strip binaries as part of package creation. Debug binaries are much larger because of debug symbols and are not representative of distribution size.

## Reproduce the measurements

Install the normal build dependencies, FFmpeg, and Weston, then build the release binary:

```bash
cargo build --release --bin studio
```

Run the complete benchmark:

```bash
python3 scripts/benchmark-studio.py \
  --studio target/release/studio \
  --project examples/demo/demo.project.json \
  --runs 5 \
  --duration 10 \
  --export-timeout 240 \
  --out /tmp/cut-studio-benchmark.json
```

The script starts its own nested Weston compositor, but Weston's X11 backend needs an existing `DISPLAY`. On a headless Linux machine use Xvfb:

```bash
Xvfb :99 -screen 0 1280x800x24 &
DISPLAY=:99 python3 scripts/benchmark-studio.py --studio target/release/studio
```

Measure the empty-project baseline:

```bash
python3 scripts/benchmark-studio.py \
  --studio target/release/studio \
  --project examples/empty.project.json \
  --runs 5 \
  --duration 1 \
  --skip-export \
  --out /tmp/cut-studio-empty-benchmark.json
```

Measure a cold filmstrip-cache launch:

```bash
rm -rf /tmp/rustcut-filmstrip-*
python3 scripts/benchmark-studio.py \
  --studio target/release/studio \
  --runs 1 \
  --duration 1 \
  --skip-export \
  --no-warmup \
  --out /tmp/cut-studio-cold-benchmark.json
```

Only `/tmp/rustcut-filmstrip-*` is removed in that example; these are disposable thumbnail caches and are regenerated automatically.

Useful options:

| Option | Meaning |
| --- | --- |
| `--runs N` | startup repetitions, default 5 |
| `--duration SECONDS` | length of each runtime scenario, default 10 |
| `--skip-export` | skip the export scenario |
| `--no-warmup` | do not perform the discarded cache-warming launch |
| `--width`, `--height` | nested Weston/window size, default 1280×800 |
| `--out PATH` | machine-readable JSON output |

The harness uses only the Python standard library. It drives the real application through Studio's loopback control channel rather than simulating the workload.

## How to read the JSON

- `startup.ready_ms` — process spawn to first processed control command.
- `startup.accept_ms` — process spawn to control-port TCP accept; this is lower because the socket can be bound before the UI loop is responsive.
- `cpu_percent_avg` — average core-percent over the scenario.
- `cpu_percent_peak` — highest 100 ms sample, clamped at the machine ceiling to avoid a multiprocess `/proc` sampling artifact.
- `rss_mib_*` — resident set size. Shared pages are counted fully in every process, so RSS is an upper-bound-style measurement.
- `pss_mib_*` — proportional set size. Shared pages are divided between their users, making PSS the better estimate of real memory cost.
- `processes_peak` — maximum number of live processes in the Studio process group, including ffmpeg helpers.
- `cpu_by_process` — the six largest per-process average CPU contributors. It is a top-six list, not a complete accounting.
- `wall_time_s` and `output` under `export_mp4_standard` — end-to-end export latency and probed output facts.

CPU totals are accumulated from positive per-process deltas. This preserves work already sampled in a short-lived ffmpeg process after that process exits, and avoids double-counting cumulative child jiffies in the parent. Work done by a process that both starts and exits inside one 100 ms sample interval can still be missed.

## Performance work validated by these benchmarks

The benchmark harness exposed real playback overhead during this redesign cycle. The fixes now measured here are:

- normal-speed forward playback no longer runs the per-frame prefetch renderer in parallel with the persistent composited stream;
- the preview stream consumes only a small realtime lookahead, so the bounded ffmpeg channel applies backpressure instead of decoding arbitrarily far ahead at maximum CPU;
- audio-output initialization backs off after failure on machines without an audio device;
- filmstrip disk caches store their extraction stride, avoiding repeated synchronous ffprobe work once the cache exists.

## Caveats and scaling guidance

- These are 720p/30 H.264 results for a 12-second, four-track demo. 1080p, 4K, high-bitrate codecs, long timelines, adjustment layers, noise reduction, stabilization, and many simultaneous overlays can increase CPU and memory nonlinearly.
- Scrubbing cost depends heavily on codec GOP size, disk speed, resolution, and whether nearby frames are already cached.
- Playback memory includes the persistent composited ffmpeg stream and decoded frame caches. Warm idle is expected to be higher than cold idle; that memory is what makes repeated scrubbing responsive.
- Export throughput depends on encoder and format. Standard MP4/x264 results do not predict AV1, ProRes, GIF, or audio-only export.
- Shared virtual CPUs vary. Treat small differences as noise; compare medians and repeat runs rather than one isolated peak.
- A machine with GPU-accelerated GPUI rendering should reduce the `studio` process portion of playback CPU. FFmpeg compositing remains CPU-bound unless filters and codecs use hardware acceleration.
- The benchmark VM has no audio device, so successful low-level audio output is not represented. The initial project mix render is represented.
- Results are for Linux. Windows is not currently a supported target, and macOS needs its own measurement before any cross-platform claim is made.

## Regression policy

When changing preview streaming, frame caching, timeline thumbnails, audio mixing, or export threading:

1. run `cargo test --all-targets` and `cargo clippy --all-targets -- -D warnings`;
2. run the benchmark command above on the same machine before and after the change;
3. compare medians and PSS, not only peaks;
4. update this page when user-visible performance characteristics materially change.
