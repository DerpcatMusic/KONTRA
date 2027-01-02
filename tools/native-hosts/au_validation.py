#!/usr/bin/env python3
"""Collect a local KONTRA Audio Unit validation result without uploading anything.

On macOS, run `python3 au_validation.py > kontra-au.json`. To analyze existing
evidence instead, pass `--log auval.txt` and/or `--ips auvaltool.ips`. An IPS file
can be selected in Console under Crash Reports. No report folders are scanned.
Only the JSON on stdout is intended for sharing. No raw output, paths, crash
identifiers, symbols or process arguments are copied into it.
"""
import argparse
import json
import platform
import re
import subprocess
from pathlib import Path


def validation(output, status=None, timed_out=False):
    passed = "AU VALIDATION SUCCEEDED" in output
    crashed = bool(re.search(r"validation result:\s*crashed validation", output, re.I))
    failed = "AU VALIDATION FAILED" in output or bool(re.search(
        r"validation result:\s*failed", output, re.I))
    if timed_out:
        verdict = "timeout"
    elif crashed or (status is not None and (status < 0 or status in (132, 133, 134, 136, 137, 138, 139))):
        verdict = "crash"
    elif failed or status not in (None, 0):
        verdict = "failure"
    elif not passed:
        verdict = "missing_success_marker"
    elif status is None:
        verdict = "exit_unknown"
    else:
        verdict = "passed"
    if passed and verdict in ("crash", "failure", "timeout"):
        verdict = "success_marker_then_" + verdict
    result = {"verdict": verdict, "exit_status": status, "success_marker": passed}
    version = re.search(r"Component Version:\s*(\d{1,3}\.\d{1,3}\.\d{1,3})\b", output)
    if version:
        result["component_version"] = version[1]
    return result


def crash_summary(text):
    # Monterey .ips normally starts with a separate one-line metadata object.
    decoder = json.JSONDecoder()
    text = text.strip()
    report, end = decoder.raw_decode(text)
    if text[end:].strip():
        report = json.loads(text[end:])
    threads, images = report["threads"], report["usedImages"]
    fault = report.get("faultingThread")
    if fault is None:
        fault = next((i for i, t in enumerate(threads) if t.get("triggered")), None)
    if type(fault) is not int or not 0 <= fault < len(threads):
        raise ValueError("no faulting thread")
    result = {}
    exception = report.get("exception") or {}
    if exception.get("type") in ("EXC_BAD_ACCESS", "EXC_BAD_INSTRUCTION", "EXC_BREAKPOINT",
                                 "EXC_CRASH", "EXC_RESOURCE", "EXC_GUARD", "EXC_ARITHMETIC"):
        result["exception"] = exception["type"]
    if exception.get("signal") in ("SIGABRT", "SIGBUS", "SIGSEGV", "SIGILL", "SIGTRAP", "SIGFPE", "SIGKILL"):
        result["signal"] = exception["signal"]
    components = {i for i, image in enumerate(images)
                  if str(image.get("path", "")).endswith("/KONTRA.component/Contents/MacOS/KONTRA")}
    result["kontra_image_present"] = bool(components)
    frames = []
    for frame in threads[fault]["frames"][:32]:
        idx = frame.get("imageIndex")
        if type(idx) is not int or not 0 <= idx < len(images):
            frames.append({"module": "unknown"})
            continue
        image = images[idx]
        name = image.get("name")
        if idx in components:
            entry = {"module": "KONTRA"}
            offset = frame.get("imageOffset")
            if type(offset) is int and 0 <= offset < 2**40:
                entry["offset"] = offset
            if image.get("arch") in ("arm64", "arm64e", "x86_64"):
                entry["arch"] = image["arch"]
            # Only the binary build UUID can be matched to a debug-symbol file.
            uuid = image.get("uuid") or ""
            if re.fullmatch(r"[\da-f]{8}(?:-[\da-f]{4}){3}-[\da-f]{12}", uuid, re.I):
                entry["binary_uuid"] = uuid
            frames.append(entry)
        elif name in ("auvaltool", "Logic Pro", "AUHostingService", "AudioToolbox", "CoreAudio",
                      "AUHostingServiceXPC", "AUHostingServiceXPC_arrow", "AudioToolboxCore",
                      "libdispatch.dylib", "AppKit", "CoreFoundation", "libsystem_kernel.dylib", "libsystem_pthread.dylib",
                      "libsystem_c.dylib", "libobjc.A.dylib", "dyld"):
            frames.append({"module": name})
        else:
            frames.append({"module": "other"})
    result["faulting_thread_frames"] = frames
    return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--log", type=Path, help="Analyze existing validation text instead of running auval")
    parser.add_argument("--ips", type=Path, help="Analyze a selected macOS JSON crash report offline")
    args = parser.parse_args()
    report = {"unit": "aumu Knt3 Mtri",
              "scope": "Passing auval or missing crash evidence cannot establish a Logic Pro fix."}
    try:
        if args.log:
            report["validation"] = validation(args.log.read_text(errors="replace"))
        elif not args.ips:
            if platform.system() != "Darwin":
                parser.error("Running auval requires macOS. Use --log or --ips for offline evidence.")
            report["macos"] = platform.mac_ver()[0]
            report["machine"] = platform.machine()
            try:
                proc = subprocess.run(["/usr/bin/auval", "-v", "aumu", "Knt3", "Mtri"],
                                      stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                                      timeout=120, check=False)
                report["validation"] = validation(proc.stdout.decode(errors="replace"), proc.returncode)
            except subprocess.TimeoutExpired as exc:
                report["validation"] = validation((exc.stdout or b"").decode(errors="replace"), timed_out=True)
        if args.ips:
            report["selected_crash"] = crash_summary(args.ips.read_text())
    except (OSError, ValueError, KeyError, IndexError, TypeError, AttributeError, RecursionError):
        report["error"] = "Could not run auval or read the selected evidence. Expected text or a JSON IPS file."
    print(json.dumps(report, indent=2))
    if "error" in report:
        return 2
    return 0 if report.get("validation", {}).get("verdict") == "passed" else 1


if __name__ == "__main__":
    raise SystemExit(main())
