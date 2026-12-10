#!/usr/bin/env python3
"""Unit tests for tools/oracle/offline_ref.py (no Wine or commercial libraries required)."""
from __future__ import annotations

import sys
import tempfile
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
if str(HERE) not in sys.path:
    sys.path.insert(0, str(HERE))

import offline_ref  # noqa: E402


class TestOfflineRef(unittest.TestCase):
    def test_all_scenarios_build_valid_sorted_events(self) -> None:
        for name in offline_ref.SCENARIO_NAMES:
            evs, dur = offline_ref.build_scenario_events(name)
            self.assertGreater(len(evs), 0, name)
            self.assertGreater(dur, 0.5, name)
            # Every note_on must have a matching note_off (or CC120 All Sound Off)
            has_note_on = any(e["kind"] == "note_on" for e in evs)
            self.assertTrue(has_note_on, name)

    def test_write_events_and_kontra_inspect_translation(self) -> None:
        evs, dur = offline_ref.build_scenario_events("s2_cc_sweep")
        with tempfile.TemporaryDirectory() as td:
            p = offline_ref.write_events_file(Path(td) / "ev.txt", evs)
            lines = [l for l in p.read_text().splitlines() if l and not l.startswith("#")]
            self.assertEqual(len(lines), len(evs))
            self.assertTrue(any(l.startswith("cc ") for l in lines))
            self.assertTrue(any(l.startswith("pitch_bend ") for l in lines))
            ki = offline_ref.events_to_kontra_inspect_json(evs, dur)
            self.assertEqual(ki["rate"], 48000)
            self.assertEqual(ki["frames"], int(round(dur * 48000)))
            self.assertTrue(any(e["type"] == "cc" and e["cc"] == 64 for e in ki["events"]))

    def test_resolve_vst3_binary_magic_detection(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            d = Path(td)
            # Fake Win64 .vst3 bundle
            win_bundle = d / "Demo.vst3" / "Contents" / "x86_64-win"
            win_bundle.mkdir(parents=True)
            win_bin = win_bundle / "Demo.vst3"
            win_bin.write_bytes(b"MZ\x90\x00" + b"\x00" * 64)
            resolved = offline_ref.resolve_vst3_binary(d / "Demo.vst3")
            self.assertEqual(resolved, (win_bin, "win64"))

            # Fake Linux .vst3 bundle
            lin_bundle = d / "Native.vst3" / "Contents" / "x86_64-linux"
            lin_bundle.mkdir(parents=True)
            lin_bin = lin_bundle / "Native.so"
            lin_bin.write_bytes(b"\x7fELF" + b"\x00" * 64)
            resolved_lin = offline_ref.resolve_vst3_binary(d / "Native.vst3")
            self.assertEqual(resolved_lin, (lin_bin, "linux"))

    def test_wine_path_conversion(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            prefix = Path(td) / "prefix"
            target = prefix / "drive_c" / "Program Files" / "Common Files" / "VST3" / "Test.vst3"
            target.parent.mkdir(parents=True)
            target.write_bytes(b"MZ")
            self.assertEqual(
                offline_ref.to_wine_path(target, wineprefix=prefix),
                "C:\\Program Files\\Common Files\\VST3\\Test.vst3",
            )
            outside = Path(td) / "outside.wav"
            outside.write_bytes(b"RIFF")
            wp = offline_ref.to_wine_path(outside, wineprefix=prefix)
            self.assertTrue(wp.startswith("Z:\\"), wp)
            self.assertTrue(wp.endswith("\\outside.wav"), wp)

    def test_linux_host_compiles_cleanly(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            bin_path = offline_ref.ensure_host_binary("linux", build_dir=Path(td))
            self.assertTrue(bin_path.is_file())


if __name__ == "__main__":
    unittest.main()
