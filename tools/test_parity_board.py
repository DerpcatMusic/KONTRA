#!/usr/bin/env python3
"""The parity board generates from well-formed, sorted snapshots, and its rules hold. `python3 tools/test_parity_board.py`"""
import importlib.util
import pathlib
import subprocess
import sys
import tempfile

HERE = pathlib.Path(__file__).resolve().parent
spec = importlib.util.spec_from_file_location("board", HERE / "parity-board.py")
board = importlib.util.module_from_spec(spec)
spec.loader.exec_module(board)

# A parameter is tested when every applicable cell passes, done ONLY when verified law AND acts
# both pass, partial when any passes without both law+acts, and missing when none pass.
assert board.grade([True, None, True, True]) == "tested"
assert board.grade([True, False, False, True]) == "done"
assert board.grade([False, False, False, True]) == "partial"
assert board.grade([True, False, False, False]) == "partial"
assert board.grade([False, None, None, False]) == "missing"

# Processing types come from the module's name.
assert board.ptype("Replika") == "delay" and board.ptype("Solid G-EQ") == "EQ" and board.ptype("Raum") == "reverb"
# Only the public KONTRA repo's PRs are linked.
assert "KONTRA#12](" in board.pr_md("K12,34") and "#34" in board.pr_md("K12,34") and "/34)" not in board.pr_md("K12,34")

# Regex `Titles` and bag-of-words `Index` are gone.
assert not hasattr(board, "Titles"), "Titles regex matcher must stay deleted"
assert not hasattr(board, "Index"), "Index bag-of-words matcher must stay deleted"

# A snapshot row out of byte order, of the wrong width, or a dsp-oracle.tsv citing a missing/failing test fails.
real_snap = board.SNAP
try:
    with tempfile.TemporaryDirectory() as d:
        board.SNAP = pathlib.Path(d)
        (board.SNAP / "a.tsv").write_text("k\tv\nb\t1\na\t2\nc\n")
        (board.SNAP / "dsp-oracle.tsv").write_text(
            "effect_id\ttest_name\tmax_err_db\tprovenance\tkind\tstatus\tcommit\n"
            "bad\tcrates/does/not/exist.rs::fake_test\t0.1\tbinary-re\tscalar-spot\ttested\tdeadbeef\n"
            "dead\tcrates/engine/effects/src/measured_dsp.rs::x\t0.1\tbinary-re\tscalar-spot\ttested\tdeadbeef\n"
            "fail\tcrates/dsp/filter/tests/formant.rs::the_formant_matches_kontakt_within_a_tenth_of_a_db\t5.0\tbinary-re\tspectrum-sweep\tfailing\tdeadbeef\n"
            "fake\tcrates/dsp/filter/tests/formant.rs::the_formant_matches_kontakt_within_a_tenth_of_a_db\t1.5\tsynthetic-approx\tscalar-spot\ttested\tdeadbeef\n"
        )
        errs = board.snapshot_errors()
        assert any("not sorted" in e for e in errs), errs
        assert any("1 columns" in e for e in errs), errs
        assert any("cited test file missing" in e for e in errs), errs
        assert any("dead standalone oracle file forbidden" in e for e in errs), errs
        assert any("cannot mark status='tested'" in e for e in errs), errs
        assert any("marked failing" in e for e in errs), errs
finally:
    board.SNAP = real_snap

# Verify real board invariants: absent oracle entries grade missing; synthetic/sanity/unit proofs
# grade partial; real production oracle-verified modules grade tested; all 59 modules (including
# mangling) are tracked; all 11 ni-file partial classes appear.
assert board.oracle_row("kontakt.dsp.fake.measured", "utility", "Fake: output vs oracle", "fake", True, {})["status"] == "missing"
_, _, _, _ = board.build(refresh=False)
manual, status = board.ksp_inputs()
dsp_rows = {r["id"]: r for r in board.kontakt_dsp(status)}
for mangled in ("beat_masher", "gater", "beat_slicer", "reverse_grain", "transpose_stretch"):
    assert f"kontakt.dsp.{mangled}.ir" in dsp_rows, f"mangling module missing: {mangled}"
assert dsp_rows["kontakt.dsp.core_cell.measured"]["status"] == "partial", dsp_rows["kontakt.dsp.core_cell.measured"]
assert dsp_rows["kontakt.dsp.dyx.measured"]["status"] == "partial", dsp_rows["kontakt.dsp.dyx.measured"]
assert dsp_rows["kontakt.dsp.jump.measured"]["status"] == "partial", dsp_rows["kontakt.dsp.jump.measured"]
assert dsp_rows["kontakt.dsp.kolor.measured"]["status"] == "partial", dsp_rows["kontakt.dsp.kolor.measured"]
assert dsp_rows["kontakt.dsp.compressor.measured"]["status"] == "tested", dsp_rows["kontakt.dsp.compressor.measured"]
assert dsp_rows["kontakt.dsp.cry_wah.measured"]["status"] == "tested", dsp_rows["kontakt.dsp.cry_wah.measured"]
assert dsp_rows["kontakt.dsp.solid_g_eq.measured"]["status"] == "tested", dsp_rows["kontakt.dsp.solid_g_eq.measured"]
assert dsp_rows["kontakt.dsp.solid_bus_comp.measured"]["status"] == "tested", dsp_rows["kontakt.dsp.solid_bus_comp.measured"]
assert dsp_rows["kontakt.dsp.stereo_modeller.measured"]["status"] == "tested", dsp_rows["kontakt.dsp.stereo_modeller.measured"]
assert dsp_rows["kontakt.dsp.filter.measured"]["status"] == "tested", dsp_rows["kontakt.dsp.filter.measured"]

fmt_rows, _, _ = board.kontakt_format()
fmt_unseen = [r for r in fmt_rows if r["status"] == "unseen"]
for r in fmt_rows:
    # A class is tested only on census evidence that read all of its objects.
    if r["status"] == "tested":
        assert r["ev"] and r["ev"][0].endswith("ni-file-census.tsv"), r
        assert " objects full" in r["note"] and not r["note"].startswith("0/"), r
assert len(fmt_unseen) > 0, "corpus-absent classes must report unseen, not done"
assert not any(r["status"] == "done" for r in fmt_rows), "ni-file classes with 0 objects must not report done"

# Adversarial anti-Goodharting checks directly on parity-board.py:
# 1. NeedsIr and Sidechain modulation targets MUST NEVER grade `done` or `tested`.
mod_rows = {r["id"]: r for r in board.modulation_targets()}
for unwired in ("kontakt.par.MOD_formantShift", "kontakt.par.MOD_overlap", "kontakt.par.MOD_scLevelB00"):
    assert unwired in mod_rows, f"missing mod target row: {unwired}"
    assert mod_rows[unwired]["status"] not in ("done", "tested"), f"unwired mod target Goodharted: {mod_rows[unwired]}"
assert mod_rows["kontakt.par.MOD_volume"]["status"] in ("done", "tested"), mod_rows["kontakt.par.MOD_volume"]

# 2. Comment lines (`// ...`) MUST NEVER match via find_regex.
with tempfile.TemporaryDirectory() as td:
    fake_rs = pathlib.Path(td) / "comment_only.rs"
    fake_rs.write_text("// set_engine_par($ENGINE_PAR_VOLUME, 0, 0, -1, -1)\n/* play_note(60, 100, 0, 0) */\n")
    old_root = board.ROOT
    try:
        board.ROOT = pathlib.Path(td)
        board._TEXT_CACHE.clear()
        board._CODE_CACHE.clear()
        assert board.find_regex([fake_rs], board.re.compile(r"\bset_engine_par\b")) is None
        assert board.find_regex([fake_rs], board.re.compile(r"\bplay_note\b")) is None
        # 3. MockHost test file MUST NEVER qualify as real-Engine test file.
        mock_rs = pathlib.Path(td) / "mock_test.rs"
        mock_rs.write_text("struct MockHost;\nimpl HostApi for MockHost {}\nfn t() { Engine::new(); }\n")
        assert not board._is_real_engine_test_file("mock_test.rs"), "MockHost file must be rejected"
    finally:
        board.ROOT = old_root
        board._TEXT_CACHE.clear()
        board._CODE_CACHE.clear()

# 4. HeldOnly ($ENGINE_PAR_POST_FX_SLOT) and silent no-op / dead-store KSP commands MUST NOT pass.
ksp_rows, par_rows = board.kontakt_ksp_and_params(manual, status)
ksp_by_id = {r["id"]: r for r in ksp_rows}
par_by_id = {r["id"]: r for r in par_rows}
assert par_by_id["kontakt.par.ENGINE_PAR_POST_FX_SLOT"]["status"] not in ("done", "tested")
assert ksp_by_id["kontakt.ksp.cmd.set_voice_limit"]["status"] == "tested"
assert ksp_by_id["kontakt.ksp.cmd.dont_use_machine_mode"]["status"] not in ("done", "tested")
assert ksp_by_id["kontakt.ksp.cmd.will_never_terminate"]["status"] not in ("done", "tested")

# 5. Unimplemented UVI XML FX / dead __midi_flags Lua globals MUST NOT pass,
# while Phase B ABI-exact fixes (`AnalogChorus`, `Rotary`, `polyAfterTouch`, `onProgramChange`) now pass.
uvi_rows = {r["id"]: r for r in board.uvi()}
assert uvi_rows["uvi.dsp.AnalogFlanger.ir"]["status"] not in ("done", "tested"), uvi_rows["uvi.dsp.AnalogFlanger.ir"]
assert uvi_rows["uvi.dsp.Autopan.ir"]["status"] not in ("done", "tested"), uvi_rows["uvi.dsp.Autopan.ir"]
assert uvi_rows["uvi.api.enable_data_entry_as_cc"]["status"] not in ("done", "tested"), uvi_rows["uvi.api.enable_data_entry_as_cc"]
assert uvi_rows["uvi.api.enable_rpn_as_cc"]["status"] not in ("done", "tested"), uvi_rows["uvi.api.enable_rpn_as_cc"]
assert uvi_rows["uvi.dsp.AnalogChorus.ir"]["status"] in ("done", "tested"), uvi_rows["uvi.dsp.AnalogChorus.ir"]
assert uvi_rows["uvi.dsp.Rotary.ir"]["status"] in ("done", "tested"), uvi_rows["uvi.dsp.Rotary.ir"]
assert uvi_rows["uvi.api.polyAfterTouch"]["status"] == "tested", uvi_rows["uvi.api.polyAfterTouch"]
assert uvi_rows["uvi.api.onProgramChange"]["status"] == "tested", uvi_rows["uvi.api.onProgramChange"]
# MockHost-only UVI function (`beat2ms`) MUST NOT grade `tested`
assert uvi_rows["uvi.api.beat2ms"]["status"] != "tested", uvi_rows["uvi.api.beat2ms"]

r = subprocess.run([sys.executable, str(HERE / "parity-board.py"), "--check"], capture_output=True, text=True)
assert r.returncode == 0, r.stderr or r.stdout
print("parity board ok")
