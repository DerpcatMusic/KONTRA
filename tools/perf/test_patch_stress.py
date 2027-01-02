import contextlib
import io
import unittest
import struct

from patch_stress import budget_failures, check_audio, parse_args, schedule, summarize


class PatchStressTests(unittest.TestCase):
    def test_frame_scores_cover_eight_seconds_without_overlapping_a_key(self):
        self.assertEqual(schedule("idle")["KONTRA_SCORE"], "")
        for case, period, hold in (("glide", 480, 720), ("repeat", 480, 336), ("normal", 12000, 9600)):
            notes = schedule(case)["KONTRA_SCORE"].split(",")
            self.assertEqual(len(notes) * period, 8 * 48000)
            last_off = {}
            for i, note in enumerate(notes):
                key, at, length = map(int, note.split(":"))
                self.assertEqual((at, length), (i * period, hold))
                self.assertGreater(at, last_off.get(key, -1))
                last_off[key] = at + length
            self.assertEqual(set(last_off), {60} if case == "repeat" else set(range(60, 73)))

    def test_screen_is_a_prefix_of_dense(self):
        case = schedule("screen")
        self.assertEqual(case["KONTRA_PHRASE"].split(","),
                         schedule("dense")["KONTRA_PHRASE"].split(",")[:64])
        self.assertEqual(float(case["KONTRA_HOLD"]) + float(case["KONTRA_TAIL"]), 0.46)

    def test_invalid_output_cannot_pass_an_audio_comparison(self):
        header = b"RIFF" + bytes(32) + b"data" + bytes(4)
        self.assertEqual(len(check_audio(header + bytes(8), 1)), 64)
        with self.assertRaises(ValueError):
            check_audio(header + bytes(8), 2)
        with self.assertRaises(ValueError):
            check_audio(header + struct.pack("<ff", 0, float("nan")), 1)

    def test_budget_requires_comparable_live_scores(self):
        valid = ["new", "brass", "--live", "--callbacks-only", "--baseline=old",
                 "--patterns=glide", "--max-thread-pct=10"]
        self.assertEqual(parse_args(valid).max_thread_pct, 10)
        bad = [valid[:i] + valid[i + 1:] for i in range(2, 6)]
        bad.extend(valid + [option] for option in ["--workers=2", "--patterns=dense",
                   "--max-thread-pct=nan", "--max-thread-pct=0", "--max-thread-pct=101"])
        for args in bad:
            with self.subTest(args=args), contextlib.redirect_stderr(io.StringIO()):
                with self.assertRaises(SystemExit) as failure:
                    parse_args(args)
                self.assertEqual(failure.exception.code, 2)

    def test_peak_cpu_can_disagree_with_wall_time_and_the_mean(self):
        log = """peak 0.500, Stats { voices_stolen: 0, voices_cut: 0, notes_refused: 0, events_refused: 0, missing_frames: 0, actions_unhandled: 0 }
thread_ns 0 10000
thread_ns 1 150000
callback_us block events voices
1000 0 0 1
160 1 2 40
callbacks 2
"""
        run = summarize(log, 64)
        self.assertLess(run["thread_cpu"]["mean_deadline_pct"], 10)
        self.assertEqual(run["worst_block"], 0)
        reordered = summarize(log.replace("1000 0", "120 0"), 64)
        missing = summarize(log.replace("0 0 1", "0 0 0"), 64)
        self.assertEqual(run["workload_sha256"], reordered["workload_sha256"])
        self.assertNotEqual(run["workload_sha256"], missing["workload_sha256"])
        self.assertEqual(run["thread_cpu"]["worst_block"], 1)
        self.assertEqual(run["thread_cpu"]["worst_voices"], 40)
        self.assertEqual(budget_failures(run, 10), ["thread_cpu_over_target"])
        self.assertEqual(budget_failures(run, 11.25), [])
        run.pop("thread_cpu")
        run["over_budget"] = 1
        self.assertEqual(budget_failures(run, 10), ["thread_cpu_unavailable", "elapsed_deadline_missed"])
        with self.assertRaises(ValueError):
            summarize(log.replace("160 1", "160 0"), 64)

    def test_tail_uses_coincident_stages_and_actual_deadline(self):
        log = """peak 0.500, Stats { voices_stolen: 3, voices_cut: 0, notes_refused: 0, events_refused: 0, missing_frames: 11, actions_unhandled: 0 }
callback_us block events voices script_us mod_us voice_us voice_fx_us group_us bus_us
1350 0 8 37 1100 50 80 0 0 100
1000 1 0 40 0 0 900 0 0 100
callbacks 2
script arena spills: 2, memory after render: 1
"""
        result = summarize(log, 64)
        self.assertEqual(result["script_arena_spills"], 2)
        self.assertEqual(result["over_budget"], 1)
        thread = summarize("thread_ns 0 130000\nthread_ns 1 150000\n" + log, 64)
        self.assertEqual(thread["thread_cpu"]["mean_deadline_pct"], 10.5)
        self.assertEqual(thread["thread_cpu"]["over_ten_pct"], 1)
        self.assertEqual(thread["thread_cpu"]["over_budget"], 0)
        self.assertEqual(thread["mean_deadline_pct"], 88.125)
        with self.assertRaises(ValueError):
            summarize("thread_ns 0 130000\n" + log, 64)
        self.assertEqual(summarize(log, 128)["over_budget"], 0)
        self.assertEqual(result["max_voices"], 40)
        self.assertEqual(result["worst_voices"], 37)
        self.assertEqual(result["worst_events"], 8)
        self.assertEqual(result["input_blocks"]["over_budget"], 1)
        self.assertEqual(result["input_blocks"]["total_ms"], 1.35)
        self.assertEqual(result["other_blocks"]["stages_ms"]["voice"], 0.9)
        self.assertEqual(result["other_blocks"]["over_budget"], 0)
        self.assertEqual(summarize(log.replace("0 8 37", "0 0 37"), 64)["input_blocks"]["count"], 0)
        self.assertEqual(result["tail_leader"], "script_us")
        self.assertEqual(result["slowest_one_percent_mean_us"]["unattributed_us"], 20)
        self.assertEqual(result["missing_frames"], 11)
        detail = """Inner name: 42 zones, loaded in 0.1s
  Latent ignored element: 1×
  Broken sample-open: sample path
purged: 3 groups, 0 of 42 zones
stream StreamStats { read_errors: 0 }
detail block vm_us lua_us absent decode
detail 1 0 0 6 0
detail 0 1040 1020 5 0
"""
        profiled = summarize(detail + log, 64)
        self.assertEqual(profiled["loaded_name"], "Inner name")
        self.assertEqual(profiled["loaded_zones"], 42)
        self.assertEqual(profiled["purged_groups"], 3)
        self.assertEqual(profiled["import_diagnostics"], {"Latent ignored element": 1, "Broken sample-open": 1})
        self.assertEqual(profiled["inclusive_tail_mean_us"], {"vm_us": 1040, "lua_us": 1020})
        self.assertEqual(profiled["inclusive_total_ms"], {"vm_us": 1.04, "lua_us": 1.02})
        self.assertEqual(profiled["failed_read_frames"], {"absent": 11, "decode": 0})
        self.assertEqual(profiled["stream"]["read_errors"], 0)
        with self.assertRaises(ValueError):
            summarize(detail.replace("detail 1 ", "detail 2 ") + log, 64)
        self.assertEqual(result["p50_us"], 1000)
        self.assertEqual(result["p99_us"], 1350)
        with self.assertRaises(ValueError):
            summarize(log.replace("1350", "NaN"), 64)

    def test_dense_keys_do_not_overlap_their_own_release_event(self):
        last_off = {}
        for event in schedule("dense")["KONTRA_PHRASE"].split(","):
            key, start, duration = map(float, event.split(":"))
            self.assertNotEqual(key, 60)
            self.assertGreater(start, last_off.get(key, -1))
            last_off[key] = start + duration
        self.assertEqual(len(last_off), 48)
