#!/usr/bin/env python3
"""Measure Cut Studio startup, CPU, memory, and export performance.

The benchmark drives the real GPUI application in a nested Weston compositor
and uses Studio's loopback control channel. It writes machine-readable JSON so
results in documentation can be reproduced instead of transcribed from one-off
terminal commands.
"""

from __future__ import annotations

import argparse
import json
import os
import platform
import shutil
import signal
import socket
import statistics
import subprocess
import sys
import time
from dataclasses import dataclass
from datetime import datetime, timezone
from pathlib import Path
from typing import Callable

HZ = os.sysconf(os.sysconf_names.get("SC_CLK_TCK", "SC_CLK_TCK"))
PAGE_SIZE = os.sysconf("SC_PAGE_SIZE")
CONTROL_HOST = "127.0.0.1"
CONTROL_PORT = 7899


@dataclass
class Snapshot:
    cpu_jiffies: int
    rss_bytes: int
    pss_bytes: int
    processes: int
    cpu_by_pid: dict[int, int]
    comm_by_pid: dict[int, str]


def read_process_stat(pid: int) -> dict[str, int] | None:
    try:
        raw = Path(f"/proc/{pid}/stat").read_text()
    except (FileNotFoundError, ProcessLookupError, PermissionError):
        return None
    close = raw.rfind(")")
    if close < 0:
        return None
    fields = raw[close + 2 :].split()
    if len(fields) < 22:
        return None
    try:
        return {
            "pgrp": int(fields[2]),
            # utime + stime only. cutime/cstime must not be added here:
            # a long-lived helper is counted directly while it runs and then
            # again in the parent's cumulative child counters after it exits.
            "cpu": sum(int(fields[index]) for index in (11, 12)),
            "rss": int(fields[21]) * PAGE_SIZE,
        }
    except (ValueError, IndexError):
        return None


def read_process_comm(pid: int) -> str:
    try:
        return Path(f"/proc/{pid}/comm").read_text().strip()
    except (FileNotFoundError, ProcessLookupError, PermissionError):
        return "unknown"


def read_process_pss(pid: int) -> int:
    try:
        for line in Path(f"/proc/{pid}/smaps_rollup").read_text().splitlines():
            if line.startswith("Pss:"):
                return int(line.split()[1]) * 1024
    except (FileNotFoundError, ProcessLookupError, PermissionError, ValueError):
        pass
    return 0


def process_group_snapshot(pgid: int) -> Snapshot:
    cpu = 0
    rss = 0
    pss = 0
    count = 0
    cpu_by_pid: dict[int, int] = {}
    comm_by_pid: dict[int, str] = {}
    proc = Path("/proc")
    for entry in proc.iterdir():
        if not entry.name.isdigit():
            continue
        pid = int(entry.name)
        stat = read_process_stat(pid)
        if stat is None or stat["pgrp"] != pgid:
            continue
        count += 1
        cpu += stat["cpu"]
        cpu_by_pid[pid] = stat["cpu"]
        comm_by_pid[pid] = read_process_comm(pid)
        rss += stat["rss"]
        pss += read_process_pss(pid)
    return Snapshot(
        cpu_jiffies=cpu,
        rss_bytes=rss,
        pss_bytes=pss,
        processes=count,
        cpu_by_pid=cpu_by_pid,
        comm_by_pid=comm_by_pid,
    )


class Monitor:
    def __init__(self, pgid: int, interval: float = 0.1):
        self.pgid = pgid
        self.interval = interval
        self.started = time.monotonic()
        self.first = process_group_snapshot(pgid)
        self.previous_time = self.started
        self.previous_cpu_by_pid = dict(self.first.cpu_by_pid)
        self.total_cpu_delta = 0
        self.total_cpu_by_pid: dict[int, int] = {}
        self.comm_by_pid: dict[int, str] = dict(self.first.comm_by_pid)
        self.rss_samples: list[int] = [self.first.rss_bytes]
        self.pss_samples: list[int] = [self.first.pss_bytes]
        self.process_samples: list[int] = [self.first.processes]
        self.cpu_intervals: list[float] = []

    def sample(self) -> None:
        now = time.monotonic()
        snap = process_group_snapshot(self.pgid)
        delta_time = now - self.previous_time
        # Sum positive per-process deltas instead of differencing the group
        # total. The group total can decrease when an ffmpeg helper exits and
        # its accumulated jiffies disappear from the live-process sum.
        delta_cpu = 0
        for pid, cpu in snap.cpu_by_pid.items():
            previous = self.previous_cpu_by_pid.get(pid)
            if previous is None or cpu < previous:
                delta = cpu
            else:
                delta = cpu - previous
            delta_cpu += delta
            self.total_cpu_by_pid[pid] = self.total_cpu_by_pid.get(pid, 0) + delta
            self.comm_by_pid[pid] = snap.comm_by_pid.get(pid, "unknown")
        self.total_cpu_delta += delta_cpu
        if delta_time > 0 and delta_cpu >= 0:
            self.cpu_intervals.append(delta_cpu / HZ / delta_time * 100.0)
        self.previous_time = now
        self.previous_cpu_by_pid = dict(snap.cpu_by_pid)
        self.rss_samples.append(snap.rss_bytes)
        self.pss_samples.append(snap.pss_bytes)
        self.process_samples.append(snap.processes)

    def finish(self) -> dict[str, float | int]:
        self.sample()
        duration = time.monotonic() - self.started
        avg_cpu = self.total_cpu_delta / HZ / duration * 100.0 if duration > 0 else 0.0
        nonzero_rss = [value for value in self.rss_samples if value > 0]
        nonzero_pss = [value for value in self.pss_samples if value > 0]
        process_breakdown = [
            {
                "pid": pid,
                "command": self.comm_by_pid.get(pid, "unknown"),
                "cpu_percent_avg": round(cpu / HZ / duration * 100.0, 2) if duration > 0 else 0.0,
            }
            for pid, cpu in sorted(
                self.total_cpu_by_pid.items(), key=lambda item: item[1], reverse=True
            )[:6]
            if cpu > 0
        ]
        return {
            "duration_s": round(duration, 3),
            "cpu_percent_avg": round(avg_cpu, 2),
            # /proc entries are read one process at a time, so a very short
            # interval can slightly overstate the machine-wide ceiling while
            # several ffmpeg processes are being scanned. Clamp that sampling
            # artifact; the average remains uncapped.
            "cpu_percent_peak": round(
                min(max(self.cpu_intervals, default=0.0), float((os.cpu_count() or 1) * 100)),
                2,
            ),
            "rss_mib_avg": round(statistics.mean(nonzero_rss or [0]) / 1024 / 1024, 2),
            "rss_mib_peak": round(max(nonzero_rss or [0]) / 1024 / 1024, 2),
            "pss_mib_avg": round(statistics.mean(nonzero_pss or [0]) / 1024 / 1024, 2),
            "pss_mib_peak": round(max(nonzero_pss or [0]) / 1024 / 1024, 2),
            "processes_peak": max(self.process_samples or [0]),
            "cpu_by_process": process_breakdown,
        }


def mib(num_bytes: int) -> float:
    return round(num_bytes / 1024 / 1024, 2)


def control_port_open() -> bool:
    sock = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
    sock.settimeout(0.08)
    try:
        return sock.connect_ex((CONTROL_HOST, CONTROL_PORT)) == 0
    finally:
        sock.close()


def send_control_once(command: str) -> None:
    with socket.create_connection((CONTROL_HOST, CONTROL_PORT), timeout=1.0) as sock:
        sock.sendall(command.encode("utf-8") + b"\n")


class ControlClient:
    def __init__(self) -> None:
        self.sock: socket.socket | None = None

    def connect(self) -> None:
        self.close()
        self.sock = socket.create_connection((CONTROL_HOST, CONTROL_PORT), timeout=1.0)

    def send(self, command: str) -> None:
        if self.sock is None:
            self.connect()
        assert self.sock is not None
        self.sock.sendall(command.encode("utf-8") + b"\n")

    def close(self) -> None:
        if self.sock is not None:
            try:
                self.sock.close()
            finally:
                self.sock = None

    def __enter__(self) -> "ControlClient":
        self.connect()
        return self

    def __exit__(self, *_args: object) -> None:
        self.close()


class Weston:
    def __init__(self, width: int, height: int, log_path: Path):
        self.runtime_dir = Path(os.environ.get("XDG_RUNTIME_DIR", f"/run/user/{os.getuid()}"))
        self.socket_name = f"wayland-cutbench-{os.getpid()}"
        self.log_handle = log_path.open("wb")
        command = [
            "weston",
            "--backend=x11-backend.so",
            "--shell=kiosk-shell.so",
            f"--socket={self.socket_name}",
            f"--width={width}",
            f"--height={height}",
            "--scale=1",
            "--no-input",
        ]
        env = os.environ.copy()
        env["XDG_RUNTIME_DIR"] = str(self.runtime_dir)
        self.process = subprocess.Popen(
            command,
            stdout=self.log_handle,
            stderr=subprocess.STDOUT,
            env=env,
            start_new_session=True,
        )
        deadline = time.monotonic() + 5.0
        socket_path = self.runtime_dir / self.socket_name
        while time.monotonic() < deadline:
            if socket_path.exists():
                return
            if self.process.poll() is not None:
                raise RuntimeError(f"weston exited early; see {log_path}")
            time.sleep(0.05)
        raise RuntimeError(f"weston socket did not appear; see {log_path}")

    def stop(self) -> None:
        if self.process.poll() is None:
            try:
                os.killpg(self.process.pid, signal.SIGTERM)
                self.process.wait(timeout=3)
            except (ProcessLookupError, subprocess.TimeoutExpired):
                try:
                    os.killpg(self.process.pid, signal.SIGKILL)
                except ProcessLookupError:
                    pass
                self.process.wait(timeout=3)
        self.log_handle.close()

    def __enter__(self) -> "Weston":
        return self

    def __exit__(self, *_args: object) -> None:
        self.stop()


def start_studio(
    studio: Path,
    project: Path,
    weston: Weston,
    log_path: Path,
) -> tuple[subprocess.Popen[bytes], float]:
    env = os.environ.copy()
    env.pop("DISPLAY", None)
    env["XDG_RUNTIME_DIR"] = str(weston.runtime_dir)
    env["WAYLAND_DISPLAY"] = weston.socket_name
    log_handle = log_path.open("wb")
    started = time.monotonic()
    process = subprocess.Popen(
        [str(studio), str(project)],
        stdout=log_handle,
        stderr=subprocess.STDOUT,
        env=env,
        start_new_session=True,
    )
    # The process owns the write end now; the parent does not need it.
    log_handle.close()
    return process, started


def wait_for_control(
    process: subprocess.Popen[bytes],
    started: float,
    log_path: Path | None = None,
    timeout: float = 20.0,
) -> tuple[float, float]:
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        if process.poll() is not None:
            raise RuntimeError(f"studio exited before becoming ready with status {process.returncode}")
        if control_port_open():
            accept_ms = (time.monotonic() - started) * 1000.0
            if log_path is None:
                return accept_ms, accept_ms
            send_control_once("state")
            interactive_deadline = time.monotonic() + timeout
            while time.monotonic() < interactive_deadline:
                if process.poll() is not None:
                    raise RuntimeError("studio exited before processing its first control command")
                try:
                    if b"studio state:" in log_path.read_bytes():
                        interactive_ms = (time.monotonic() - started) * 1000.0
                        return accept_ms, interactive_ms
                except FileNotFoundError:
                    pass
                time.sleep(0.01)
            raise RuntimeError("studio accepted the control connection but did not process a command")
        time.sleep(0.02)
    raise RuntimeError("studio control channel did not become ready")


def stop_studio(process: subprocess.Popen[bytes]) -> None:
    if process.poll() is None:
        try:
            os.killpg(process.pid, signal.SIGTERM)
            process.wait(timeout=4)
        except (ProcessLookupError, subprocess.TimeoutExpired):
            try:
                os.killpg(process.pid, signal.SIGKILL)
            except ProcessLookupError:
                pass
            process.wait(timeout=4)


def wait_for_port_free(timeout: float = 5.0) -> None:
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        if not control_port_open():
            return
        time.sleep(0.05)
    raise RuntimeError("another process is still listening on Studio's control port 7899")


def measure_startup(
    studio: Path,
    project: Path,
    weston: Weston,
    runs: int,
    workdir: Path,
) -> dict[str, object]:
    measurements: list[dict[str, float | int]] = []
    for index in range(runs):
        wait_for_port_free()
        log_path = workdir / f"studio-startup-{index + 1}.log"
        process, started = start_studio(studio, project, weston, log_path)
        try:
            accept_ms, interactive_ms = wait_for_control(process, started, log_path)
            time.sleep(0.25)
            snap = process_group_snapshot(process.pid)
            measurements.append(
                {
                    "run": index + 1,
                    "accept_ms": round(accept_ms, 1),
                    "ready_ms": round(interactive_ms, 1),
                    "rss_mib_after_ready": mib(snap.rss_bytes),
                    "pss_mib_after_ready": mib(snap.pss_bytes),
                    "processes_after_ready": snap.processes,
                }
            )
        finally:
            stop_studio(process)
    values = [float(item["ready_ms"]) for item in measurements]
    return {
        "definition": "process spawn until Studio processes the first control command; nested Weston is already running",
        "runs": measurements,
        "ready_ms_min": round(min(values), 1),
        "ready_ms_median": round(statistics.median(values), 1),
        "ready_ms_max": round(max(values), 1),
        "accept_ms_median": round(
            statistics.median(float(item["accept_ms"]) for item in measurements), 1
        ),
        "rss_mib_after_ready_median": round(
            statistics.median(float(item["rss_mib_after_ready"]) for item in measurements), 2
        ),
        "pss_mib_after_ready_median": round(
            statistics.median(float(item["pss_mib_after_ready"]) for item in measurements), 2
        ),
    }


def monitor_for(
    pgid: int,
    duration: float,
    action: Callable[[], None] | None = None,
    interval: float = 0.1,
) -> dict[str, float | int]:
    monitor = Monitor(pgid, interval=interval)
    deadline = time.monotonic() + duration
    next_action = time.monotonic()
    while time.monotonic() < deadline:
        monitor.sample()
        if action is not None and time.monotonic() >= next_action:
            action()
            next_action = time.monotonic() + interval
        time.sleep(interval)
    return monitor.finish()


def probe_output(path: Path) -> dict[str, object]:
    result: dict[str, object] = {
        "path": str(path),
        "exists": path.exists(),
    }
    if not path.exists():
        return result
    result["size_bytes"] = path.stat().st_size
    result["size_mib"] = mib(path.stat().st_size)
    ffprobe = shutil.which("ffprobe")
    if ffprobe:
        probe = subprocess.run(
            [
                ffprobe,
                "-v",
                "error",
                "-show_entries",
                "format=duration",
                "-of",
                "default=noprint_wrappers=1:nokey=1",
                str(path),
            ],
            check=False,
            text=True,
            stdout=subprocess.PIPE,
            stderr=subprocess.DEVNULL,
        )
        try:
            result["media_duration_s"] = round(float(probe.stdout.strip()), 3)
        except ValueError:
            pass
    return result


def measure_runtime(
    studio: Path,
    project: Path,
    weston: Weston,
    duration: float,
    export_timeout: float,
    workdir: Path,
    include_export: bool,
) -> dict[str, object]:
    wait_for_port_free()
    log_path = workdir / "studio-runtime.log"
    process, started = start_studio(studio, project, weston, log_path)
    wait_for_control(process, started, log_path)
    output = Path("/tmp/rustcut-studio-export.mp4")
    partial = Path("/tmp/rustcut-studio-export.partial.mp4")
    try:
        time.sleep(2.0)
        with ControlClient() as control:
            for command in ("pause", "clearselection", "zoomfit", "scrub 5"):
                control.send(command)
                time.sleep(0.05)

            idle = monitor_for(process.pid, duration)

            control.send("scrub 0")
            time.sleep(0.05)
            control.send("play")
            playback_first = monitor_for(process.pid, duration)
            control.send("pause")
            time.sleep(0.2)

            # Second forward pass after the first one: the audio mix and
            # timeline media metadata are warm, but seeking back still forces
            # a fresh video decode stream. This separates cold-start work
            # from the steady cost of actually playing the composition.
            control.send("scrub 0")
            time.sleep(0.05)
            control.send("play")
            playback_steady = monitor_for(process.pid, duration)
            control.send("pause")

            positions = [0.0, 2.4, 4.8, 7.2, 9.6, 11.5, 8.0, 5.0, 2.0]
            position_index = 0

            def scrub_action() -> None:
                nonlocal position_index
                control.send(f"scrub {positions[position_index % len(positions)]:.2f}")
                position_index += 1

            scrubbing = monitor_for(process.pid, duration, action=scrub_action)

            # Warm idle shows what the editor retains after playback,
            # scrubbing, thumbnails, audio preparation, and preview caches.
            idle_warm = monitor_for(process.pid, duration)

            export_stats: dict[str, object] | None = None
            if include_export:
                for path in (output, partial):
                    try:
                        path.unlink()
                    except FileNotFoundError:
                        pass
                export_monitor = Monitor(process.pid)
                export_started = time.monotonic()
                control.send("export")
                timed_out = True
                while time.monotonic() - export_started < export_timeout:
                    export_monitor.sample()
                    if output.exists():
                        timed_out = False
                        break
                    if process.poll() is not None:
                        raise RuntimeError("studio exited during export")
                    time.sleep(0.1)
                measured_export = export_monitor.finish()
                measured_export["wall_time_s"] = round(time.monotonic() - export_started, 3)
                measured_export["timed_out"] = timed_out
                measured_export["output"] = probe_output(output)
                if timed_out:
                    raise RuntimeError(f"export did not finish within {export_timeout:.0f}s")
                export_stats = measured_export

            control.send("pause")
        result = {
            "idle": idle,
            "playback_first": playback_first,
            "playback_steady": playback_steady,
            "scrubbing": scrubbing,
            "idle_warm": idle_warm,
        }
        if export_stats is not None:
            result["export_mp4_standard"] = export_stats
        return result
    finally:
        stop_studio(process)


def command_output(command: list[str]) -> str:
    try:
        result = subprocess.run(
            command,
            check=False,
            text=True,
            stdout=subprocess.PIPE,
            stderr=subprocess.STDOUT,
            timeout=5,
        )
        return result.stdout.splitlines()[0].strip() if result.stdout.splitlines() else "unknown"
    except (OSError, subprocess.TimeoutExpired):
        return "unknown"


def machine_metadata(studio: Path, project: Path) -> dict[str, object]:
    cpu_model = "unknown"
    try:
        for line in Path("/proc/cpuinfo").read_text().splitlines():
            if line.startswith("model name"):
                cpu_model = line.split(":", 1)[1].strip()
                break
    except OSError:
        pass
    memtotal_kib = 0
    try:
        for line in Path("/proc/meminfo").read_text().splitlines():
            if line.startswith("MemTotal:"):
                memtotal_kib = int(line.split()[1])
                break
    except OSError:
        pass

    project_info: dict[str, object] = {"path": str(project)}
    try:
        data = json.loads(project.read_text())
        tracks = data.get("tracks", [])
        clips = [clip for track in tracks for clip in track.get("clips", [])]
        duration = max(
            (float(clip.get("timeline_start", 0.0)) + float(clip.get("duration", 0.0)) for clip in clips),
            default=0.0,
        )
        asset_paths = {
            clip.get("asset", {}).get("path")
            for clip in clips
            if clip.get("asset", {}).get("path")
        }
        media_bytes = 0
        for asset in asset_paths:
            try:
                asset_path = Path(asset)
                if not asset_path.is_absolute():
                    asset_path = project.parent / asset_path
                media_bytes += asset_path.stat().st_size
            except OSError:
                pass
        project_info.update(
            {
                "tracks": len(tracks),
                "clips": len(clips),
                "timeline_duration_s": round(duration, 3),
                "referenced_media_mib": mib(media_bytes),
                "canvas": data.get("canvas", {}),
            }
        )
    except (OSError, json.JSONDecodeError):
        pass

    os_pretty = platform.platform()
    try:
        for line in Path("/etc/os-release").read_text().splitlines():
            if line.startswith("PRETTY_NAME="):
                os_pretty = line.split("=", 1)[1].strip().strip('"')
                break
    except OSError:
        pass

    return {
        "os": os_pretty,
        "kernel": platform.release(),
        "cpu_model": cpu_model,
        "logical_cpus": os.cpu_count(),
        "memory_gib": round(memtotal_kib / 1024 / 1024, 2),
        "rustc": command_output(["rustc", "--version"]),
        "ffmpeg": command_output(["ffmpeg", "-version"]),
        "weston": command_output(["weston", "--version"]),
        "studio_binary": {
            "path": str(studio),
            "size_mib": mib(studio.stat().st_size),
            "profile": "release" if "release" in studio.parts else "debug-or-unknown",
        },
        "project": project_info,
    }


def default_studio_path(root: Path) -> Path:
    release = root / "target/release/studio"
    if release.exists():
        return release
    return root / "target/debug/studio"


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--studio", type=Path, help="studio binary; defaults to release when present, otherwise debug")
    parser.add_argument("--project", type=Path, default=Path("examples/demo/demo.project.json"))
    parser.add_argument("--runs", type=int, default=5, help="startup repetitions")
    parser.add_argument("--duration", type=float, default=10.0, help="seconds per runtime scenario")
    parser.add_argument("--export-timeout", type=float, default=180.0)
    parser.add_argument("--skip-export", action="store_true", help="measure only startup and interactive runtime scenarios")
    parser.add_argument("--no-warmup", action="store_true", help="do not discard a cache-warming launch before measuring startup")
    parser.add_argument("--width", type=int, default=1280)
    parser.add_argument("--height", type=int, default=800)
    parser.add_argument("--out", type=Path, default=Path("/tmp/cut-studio-benchmark.json"))
    args = parser.parse_args()

    root = Path.cwd()
    studio = (args.studio or default_studio_path(root)).resolve()
    project = args.project.resolve()
    if not studio.exists():
        parser.error(f"studio binary not found: {studio}")
    if not project.exists():
        parser.error(f"project not found: {project}")
    if shutil.which("weston") is None:
        parser.error("weston is required for the GPUI benchmark harness")
    if control_port_open():
        parser.error("port 7899 is already in use; stop the running Studio instance first")

    workdir = Path("/tmp/cut-studio-benchmark")
    workdir.mkdir(parents=True, exist_ok=True)
    weston_log = workdir / "weston.log"

    started_at = datetime.now(timezone.utc).isoformat()
    with Weston(args.width, args.height, weston_log) as weston:
        if not args.no_warmup:
            # Filmstrip/probe caches materially change first-launch behavior.
            # Measure the repeatable returning-user case: one discarded launch
            # warms those caches, then every reported startup run is measured.
            wait_for_port_free()
            warmup_log = workdir / "studio-warmup.log"
            warmup_process, warmup_started = start_studio(studio, project, weston, warmup_log)
            try:
                wait_for_control(warmup_process, warmup_started, warmup_log)
                time.sleep(1.5)
            finally:
                stop_studio(warmup_process)
        startup = measure_startup(studio, project, weston, args.runs, workdir)
        runtime = measure_runtime(
            studio,
            project,
            weston,
            args.duration,
            args.export_timeout,
            workdir,
            not args.skip_export,
        )

    result = {
        "schema": 1,
        "generated_at": started_at,
        "method": {
            "compositor": f"nested Weston {args.width}x{args.height} on X11, no-input",
            "cpu_units": "percent where 100% means one fully occupied logical CPU core",
            "memory": "RSS and PSS summed across the Studio process group, including ffmpeg helpers during export",
            "startup": startup["definition"],
            "cache_policy": "one discarded warmup launch before measurement" if not args.no_warmup else "whatever caches already exist",
        },
        "machine": machine_metadata(studio, project),
        "startup": startup,
        "runtime": runtime,
    }
    args.out.parent.mkdir(parents=True, exist_ok=True)
    args.out.write_text(json.dumps(result, indent=2) + "\n")
    print(json.dumps(result, indent=2))
    print(f"\nwrote {args.out}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
