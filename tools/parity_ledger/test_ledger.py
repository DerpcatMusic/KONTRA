#!/usr/bin/env python3
"""Adversarial self-tests for KONTRA's L0-L4 Proof Ledger, ABI manifests, and corpus harvester.

Every Goodharting attack MUST FAIL to reach L1/L2/L3:
  1. `NeedsIr("foo")` and `Sidechain` literals in `modulation.rs` -> L0 (never L1/L2)
  2. `// set_engine_par(...)`, `/* ... */`, `-- ...`, `{ ... }` comments -> never matched
  3. `MockHost`-only tests (`uvi_api_parity.rs` or synthetic MockHost) -> never L2
  4. `HeldOnly` (`held_noop`) / `stub_noop` / dead-store commands -> L0 (never L1/L2)
  5. Fabricated UVI XML tags/attrs and `report: nothing` laundering -> L0 AND fails `--check-ratchet`
  6. Tier regressions (`L2 -> L1`, `L1 -> L0`) -> fails `--check-ratchet`
  7. Unsigned/failing L3 receipts -> never L3; valid signed passing L3 receipts -> L3 (unless disqualified)
"""

from __future__ import annotations

import copy
import json
import pathlib
import sys
import tempfile
import unittest

TOOLS_DIR = pathlib.Path(__file__).resolve().parent.parent
KONTRA_ROOT = TOOLS_DIR.parent
if str(TOOLS_DIR) not in sys.path:
    sys.path.insert(0, str(TOOLS_DIR))

from oracle import receipts as oracle_receipts
from parity_ledger import abi_extract, corpus_harvest, ledger, rust_scan, toml_io


class TestCommentStripping(unittest.TestCase):
    def test_rust_comments_never_match(self) -> None:
        src = (
            "// set_engine_par($ENGINE_PAR_VOLUME, 500000, 0, -1, -1)\n"
            "/* play_note(60, 100, 0, -1) /* nested ignore_event(0) */ */\n"
            "let quote_ch = '\"'; // fake_after_char_literal play_note(60, 100, 0, -1)\n"
            'let s = "real_string // not_a_comment";\n'
            "let ok = 1;\n"
        )
        clean = rust_scan.strip_rust_comments(src)
        self.assertNotIn("set_engine_par", clean)
        self.assertNotIn("play_note", clean)
        self.assertNotIn("ignore_event", clean)
        self.assertNotIn("fake_after_char_literal", clean)
        self.assertIn("real_string // not_a_comment", clean)
        self.assertIn("let ok = 1;", clean)

    def test_lua_and_ksp_comments_never_match(self) -> None:
        lua = "-- playNote(60, 100)\n--[[ fadein(1, 20, true, 0) ]]\nlocal x = '-- keep'\n"
        clean_lua = rust_scan.strip_lua_comments(lua)
        self.assertNotIn("playNote", clean_lua)
        self.assertNotIn("fadein", clean_lua)
        self.assertIn("'-- keep'", clean_lua)

        ksp = "{ set_engine_par($ENGINE_PAR_GAIN, 0, 0, -1, -1) }\n// play_note(60, 100, 0, 0)\nmessage(\"{keep}\")\n"
        clean_ksp = rust_scan.strip_ksp_comments(ksp)
        self.assertNotIn("set_engine_par", clean_ksp)
        self.assertNotIn("play_note", clean_ksp)
        self.assertIn('"{keep}"', clean_ksp)


class TestAdversarialAntiGoodharting(unittest.TestCase):
    def test_needs_ir_and_sidechain_never_wired(self) -> None:
        fake_mod_rs = """
targets! {
    (2, "volume", false, Voice),
    (17, "formantShift", true, NeedsIr("ToneMachine formant shift")),
    (121, "scLevelB00", false, Sidechain),
    // (99, "commentedTarget", true, Voice),
}
"""
        parsed = rust_scan.parse_kontakt_modulation_rs(fake_mod_rs)
        self.assertIn("volume", parsed)
        self.assertTrue(parsed["volume"].wired)
        self.assertIn("formantShift", parsed)
        self.assertFalse(parsed["formantShift"].wired, "NeedsIr MUST NOT be wired")
        self.assertIn("scLevelB00", parsed)
        self.assertFalse(parsed["scLevelB00"].wired, "Sidechain MUST NOT be wired")
        self.assertNotIn("commentedTarget", parsed, "Commented target MUST NOT parse")

    def test_mock_host_test_cannot_grant_l2(self) -> None:
        mock_test_rs = """
struct MockHost;
impl HostApi for MockHost {}

#[test]
fn fake_parity_test() {
    let mut host = MockHost::default();
    run_lua(&mut host, "playNote(60, 100); polyAfterTouch(60, 100)");
}
"""
        fns = rust_scan.extract_rust_test_functions(mock_test_rs, "crates/script/lua/tests/uvi_api_parity.rs")
        self.assertEqual(len(fns), 1)
        self.assertTrue(fns[0].uses_mock_host)
        self.assertFalse(fns[0].uses_real_engine, "MockHost test MUST NEVER qualify as real-Engine L2 proof")

    def test_real_engine_test_qualifies_without_comments(self) -> None:
        real_test_rs = """
#[test]
fn real_engine_ksp_test() {
    let mut engine = Engine::new(plan, client, 48_000);
    // set_engine_par($ENGINE_PAR_FAKE_COMMENT, 0, 0, -1, -1)
    let src = "on init\\n set_engine_par($ENGINE_PAR_VOLUME, 500000, 0, -1, -1)\\nend on";
    engine.process(&mut out);
}

#[test]
#[ignore]
fn ignored_test_after() {
    let mut engine = Engine::new(plan, client, 48_000);
    let src = "on init\\n play_note(60, 100, 0, 0)\\nend on";
}

#[ignore]
#[test]
fn ignored_test_before() {
    let mut engine = Engine::new(plan, client, 48_000);
    let src = "on init\\n play_note(60, 100, 0, 0)\\nend on";
}
"""
        fns = rust_scan.extract_rust_test_functions(real_test_rs, "crates/app/host/tests/real.rs")
        self.assertEqual(len(fns), 1, "#[ignore] tests (before or after #[test]) MUST be excluded")
        self.assertTrue(fns[0].uses_real_engine)
        self.assertFalse(fns[0].uses_mock_host)
        self.assertNotIn("ENGINE_PAR_FAKE_COMMENT", fns[0].body, "Comments inside tests MUST be stripped")
        self.assertIn("ENGINE_PAR_VOLUME", fns[0].body)

    def test_embedded_script_extractor_blocks_rust_collisions_comments_and_asserts(self) -> None:
        tricky_test_rs = r'''
#[test]
fn tricky_real_engine_test() {
    let mut engine = Engine::new(plan, client, 48_000);
    let _x = (-1.0f32).exp().abs().sin().round().sqrt();
    let mut v = Vec::new();
    v.push(1);
    v.sort();
    let brace_str = r#" { "#;
    let ksp = r#"
on init
    { set_engine_par($ENGINE_PAR_COMMENTED_KSP, 0, 0, -1, -1) }
    // play_note(60, 100, 0, 0)
    set_engine_par($ENGINE_PAR_VOLUME, 500000, 0, -1, -1)
end on
"#;
    assert!(true, "TODO: test $ENGINE_PAR_ASSERT_MSG and play_note(60, 100, 0, 0)");
    engine.process(&mut out);
}
'''
        fns = rust_scan.extract_rust_test_functions(tricky_test_rs, "crates/app/host/tests/tricky.rs")
        self.assertEqual(len(fns), 1)
        ksp_code = rust_scan.extract_ksp_code_from_rust_test(fns[0].body)
        self.assertIn("$ENGINE_PAR_VOLUME", ksp_code)
        self.assertNotIn("ENGINE_PAR_COMMENTED_KSP", ksp_code, "KSP comments inside Rust strings MUST be stripped")
        self.assertNotIn("ENGINE_PAR_ASSERT_MSG", ksp_code, "assert! error messages MUST NOT match")
        self.assertNotIn("play_note", ksp_code)
        for rust_fn in ("exp(", "abs(", "sin(", "round(", "sqrt(", "push(", "sort("):
            self.assertNotIn(rust_fn, ksp_code, f"Rust method {rust_fn} MUST NOT leak into KSP L2 scan")

    def test_fabricated_uvi_xml_attr_fails_audit_and_ratchet(self) -> None:
        abi_elements = {"Chorus": {"Bypass", "DelayTime", "Depth", "Mix", "Speed", "SyncToHost"}}
        with tempfile.TemporaryDirectory() as td:
            root = pathlib.Path(td)
            mod_file = root / "crates/format/uvi/src/program/models/extra.rs"
            mod_file.parent.mkdir(parents=True)
            mod_file.write_text(
                """
pub static CHORUS: UviModule = UviModule {
    id: ids::CHORUS,
    tag: "Chorus",
    attrs: &[
        Attr::num("Speed", 0.5),
        Attr::num("FabricatedKnob", 1.0),
    ],
    report: nothing,
    build_effect: |_, _| None,
};
pub static FAKE_TAG: UviModule = UviModule {
    id: ids::FAKE,
    tag: "HallucinatedDelay",
    attrs: &[Attr::num("Time", 0.5)],
    report: nothing,
    build_effect: |_, _| None,
};
""",
                encoding="utf-8",
            )
            audit = rust_scan.audit_uvi_against_abi(root, abi_elements)
            self.assertTrue(
                any(x["tag"] == "Chorus" and x["attr"] == "FabricatedKnob" for x in audit.fabricated_attrs),
                f"Expected FabricatedKnob flagged, got: {audit.fabricated_attrs}",
            )
            self.assertTrue(
                any(x["tag"] == "HallucinatedDelay" for x in audit.fabricated_tags),
                f"Expected HallucinatedDelay flagged, got: {audit.fabricated_tags}",
            )
            self.assertTrue(
                any(x["tag"] == "Chorus" for x in audit.laundered_modules),
                f"Expected report: nothing Chorus flagged, got: {audit.laundered_modules}",
            )

            # Verify check_ratchet fails on the new fabricated attr
            baseline = {
                "entries": [{"id": "uvi.xml.elem.Chorus", "tier": "L1"}],
                "uvi_schema_audit": {"fabricated_tags": [], "fabricated_attrs": [], "laundered_modules": []},
            }
            current = {
                "entries": [{"id": "uvi.xml.elem.Chorus", "tier": "L0"}],
                "uvi_schema_audit": {
                    "fabricated_tags": audit.fabricated_tags,
                    "fabricated_attrs": audit.fabricated_attrs,
                    "laundered_modules": audit.laundered_modules,
                },
            }
            errs = ledger.check_ratchet(current, baseline)
            self.assertTrue(any("dropped tier L1 -> L0" in e for e in errs), errs)
            self.assertTrue(any("FabricatedKnob" in e for e in errs), errs)
            self.assertTrue(any("HallucinatedDelay" in e for e in errs), errs)


class TestAbiManifestsAndLiveLedger(unittest.TestCase):
    def test_kontakt_abi_manifest_counts_and_separation(self) -> None:
        k_abi = toml_io.load_toml(KONTRA_ROOT / "docs/parity/kontakt_abi.toml")
        c = k_abi["meta"]["counts"]
        self.assertEqual(c["commands"], 264)
        self.assertEqual(c["vars"], 72)
        self.assertEqual(c["callbacks"], 16)
        self.assertEqual(c["engine_pars"], 708)
        self.assertEqual(c["event_pars"], 34)
        self.assertEqual(c["control_pars"], 94)
        self.assertEqual(c["zone_pars"], 19)
        self.assertEqual(c["loop_pars"], 6)
        self.assertEqual(c["mod_targets"], 168)
        # Engine pars MUST NOT be mixed with $ZONE_PAR_*
        for p in k_abi["engine_pars"]:
            self.assertFalse(p["bare"].startswith("ZONE_PAR_"), f"ZONE_PAR mixed into engine_pars: {p}")

    def test_uvi_abi_manifest_counts_and_verified_signatures(self) -> None:
        u_abi = toml_io.load_toml(KONTRA_ROOT / "docs/parity/uvi_abi.toml")
        c = u_abi["meta"]["counts"]
        self.assertEqual(c["lua_callbacks_official"], 12)
        self.assertEqual(c["lua_callbacks"], 14)
        self.assertEqual(c["lua_globals_official"], 69)
        self.assertEqual(c["lua_globals"], 71)
        self.assertEqual(c["lua_classes"], 45)
        self.assertEqual(c["lua_members"], 200)
        self.assertEqual(c["xml_elements"], 182)
        self.assertEqual(c["xml_element_attrs"], 3065)

        gmap = {g["name"]: g["params"] for g in u_abi["lua_globals"]}
        # Verified UVI 4.0.9 parameter order (value first, note second!)
        self.assertEqual(gmap["polyAfterTouch"][:2], ["v", "n"])
        self.assertEqual(len(gmap["setPlaybackOptions"]), 8)
        self.assertEqual(len(gmap["fadein"]), 4)
        self.assertEqual(len(gmap["fadeout"]), 5)

    def test_live_ledger_catches_real_wave2_3_theater(self) -> None:
        data = ledger.compute_ledger(KONTRA_ROOT)
        by_id = {e["id"]: e for e in data["entries"]}

        # 1. Unregistered Kontakt mod targets MUST stay L0; Wave 4 wired targets now >= L1
        self.assertEqual(by_id["kontakt.mod.UNREGISTERED_172"]["tier"], "L0")
        self.assertIn(by_id["kontakt.mod.formantShift"]["tier"], ("L1", "L2", "L3", "L4"))
        self.assertIn(by_id["kontakt.mod.scLevelB00"]["tier"], ("L1", "L2", "L3", "L4"))
        # 2. Audit 3: Dead-store/unconsumed host-request & stub KSP builtins MUST stay L0!
        for sym in (
            "kontakt.ksp.cmd.set_nks_nav_name",
            "kontakt.ksp.cmd.set_nks_nav_par",
            "kontakt.ksp.cmd.reset_nks_nav",
            "kontakt.ksp.cmd.load_komplete_ui",
            "kontakt.ksp.cmd.load_native_ui",
            "kontakt.ksp.cmd.show_library_tab",
            "kontakt.ksp.cmd.disable_logging",
            "kontakt.ksp.cmd.expose_controls",
            "kontakt.ksp.cmd.hide_inst_icon",
            "kontakt.ksp.cmd.set_map_editor_event_color",
            "kontakt.ksp.cmd.watch_var",
            "kontakt.ksp.cmd.watch_array_idx",
            "kontakt.ksp.var.NI_ROOT_PANEL",
        ):
            self.assertEqual(by_id[sym]["tier"], "L0", f"Stub/dead-store {sym} MUST be L0")
            self.assertTrue(by_id[sym]["disqualifier"], f"{sym} must carry a disqualifier")
        for sym in (
            "kontakt.ksp.cmd.set_voice_limit",
            "kontakt.ksp.cmd.set_global_key",
            "kontakt.ksp.cmd.set_global_scale",
            "kontakt.ksp.cmd.subscribe_async",
        ):
            self.assertEqual(by_id[sym]["tier"], "L2", f"Wave 4 wired {sym} should be L2")
        # 3. Phase B fixed %GROUPS_AFFECTED / %GROUPS_SELECTED to dense group index lists (>= L1)
        self.assertIn(by_id["kontakt.ksp.var.GROUPS_AFFECTED"]["tier"], ("L1", "L2", "L3", "L4"))
        self.assertIn(by_id["kontakt.ksp.var.GROUPS_SELECTED"]["tier"], ("L1", "L2", "L3", "L4"))
        # 4. Wave 4 promoted $ENGINE_PAR_* (POST_FX_SLOT, START_CRITERIA_MODE, ENVF_ADAPTION) now L2
        self.assertEqual(by_id["kontakt.par.ENGINE_PAR_POST_FX_SLOT"]["tier"], "L2")
        self.assertEqual(by_id["kontakt.par.ENGINE_PAR_START_CRITERIA_MODE"]["tier"], "L2")
        self.assertEqual(by_id["kontakt.par.ENGINE_PAR_ENVF_ADAPTION"]["tier"], "L2")
        # 5. Fixed MIR detect_* commands MUST NOT be missing (must be >= L1)
        self.assertIn(by_id["kontakt.ksp.cmd.detect_sample_type"]["tier"], ("L1", "L2", "L3", "L4"))
        # 6. Wave 4 wired UVI Lua MIDI flags & helpers now L2 with real-Engine proofs
        for sym in (
            "uvi.lua.fn.enable_nrpn_as_cc",
            "uvi.lua.fn.enable_rpn_as_cc",
            "uvi.lua.fn.enable_data_entry_as_cc",
            "uvi.lua.cb.onProgramChange",
            "uvi.lua.fn.polyAfterTouch",
            "uvi.lua.fn.setPlaybackOptions",
            "uvi.lua.fn.fadeout",
            "uvi.lua.fn.sendScriptModulation",
            "uvi.lua.fn.beat2ms",
            "uvi.lua.fn.getBeatTime",
            "uvi.lua.fn.getBarDuration",
        ):
            self.assertEqual(by_id[sym]["tier"], "L2", f"{sym} should be L2 after Wave 4 real-Engine proof")
        self.assertIn(by_id["uvi.lua.fn.fadein"]["tier"], ("L1", "L2", "L3", "L4"))
        # 7. Wave 5 UVI synthesis oscillators now wired with real-Engine L2 proofs
        self.assertEqual(by_id["uvi.xml.elem.Additive"]["tier"], "L2")
        self.assertEqual(by_id["uvi.xml.elem.HyperSaw"]["tier"], "L2")

    def test_l3_signed_receipt_promotion_and_rejection(self) -> None:
        head_sha = ledger._git_head_sha(KONTRA_ROOT, full=True)
        h_ref = "a" * 64
        h_dut = "b" * 64
        valid_audio = {
            "null_db": -62.0,
            "stft_db": 0.1,
            "left_rms_delta_db": 0.01,
            "right_rms_delta_db": -0.01,
        }
        with tempfile.TemporaryDirectory() as td:
            rdir = pathlib.Path(td)
            # Valid canonical l3.v1 passing receipt for a wired symbol AND a disqualified symbol
            ok_rec = oracle_receipts.build_l3_receipt(
                target_format="kontakt",
                reference_binary="Kontakt 8.13",
                patch="micro_vol.nki",
                symbols_exercised=[
                    "kontakt.par.ENGINE_PAR_VOLUME",
                    "kontakt.mod.UNREGISTERED_172",
                ],
                audio_metrics=valid_audio,
                passed=True,
                mode="linear",
                sha256_inputs={"ref_wav": h_ref, "dut_wav": h_dut},
                commit_sha=head_sha,
            )
            oracle_receipts.write_l3_receipt(rdir / "ok.json", ok_rec)

            # Failing canonical l3.v1 receipt MUST NOT promote
            fail_rec = oracle_receipts.build_l3_receipt(
                target_format="kontakt",
                reference_binary="Kontakt 8.13",
                patch="micro_pan.nki",
                symbols_exercised=["kontakt.par.ENGINE_PAR_PAN"],
                audio_metrics=valid_audio,
                passed=False,
                mode="linear",
                failures=["null_db=-20.0 dB exceeds -55.0 dB"],
                sha256_inputs={"ref_wav": h_ref, "dut_wav": h_dut},
                commit_sha=head_sha,
            )
            oracle_receipts.write_l3_receipt(rdir / "fail.json", fail_rec)

            data = ledger.compute_ledger(KONTRA_ROOT, receipts_dir=rdir)
            by_id = {e["id"]: e for e in data["entries"]}
            self.assertEqual(by_id["kontakt.par.ENGINE_PAR_VOLUME"]["tier"], "L3")
            # Unwired/L0 symbol MUST stay L0 even if cited in a valid L3 receipt!
            self.assertEqual(by_id["kontakt.mod.UNREGISTERED_172"]["tier"], "L0")
            # Failing receipt MUST NOT grant L3
            self.assertNotEqual(by_id["kontakt.par.ENGINE_PAR_PAN"]["tier"], "L3")

    def test_ratchet_detects_tier_drop(self) -> None:
        base = ledger.compute_ledger(KONTRA_ROOT)
        mut = copy.deepcopy(base)
        for e in mut["entries"]:
            if e["tier"] == "L2":
                e["tier"] = "L1"
                dropped_id = e["id"]
                break
        errs = ledger.check_ratchet(mut, base)
        self.assertTrue(any(dropped_id in x and "dropped tier" in x for x in errs), errs)



    def test_owner_qualified_uvi_lua_classes_rejects_cross_class_false_positives(self) -> None:
        # WaveView:bind and ParameterValue:bind MUST NOT grant L2 to ParamKnob.bind or ParamMenu.bind!
        lua_snippet = """
            local wv = WaveView("WV")
            wv:bind(osc)
            local pv = ParameterValue("PV")
            pv:bind(kg, "Gain")
            local kn = Knob("K", 0.5, 0, 1)
            kn.outlineColour = "#112233"
            local fs = FileSelector("FS")
            fs.scrollBarThumbColour = "#445566"
            local t = purge(Program)
            t:cancel()
        """
        vowners = ledger._infer_uvi_lua_var_owners(lua_snippet)
        self.assertTrue(ledger._test_proves_uvi_class_member(lua_snippet, vowners, "WaveView", "bind"))
        self.assertTrue(ledger._test_proves_uvi_class_member(lua_snippet, vowners, "ParameterValue", "bind"))
        self.assertFalse(
            ledger._test_proves_uvi_class_member(lua_snippet, vowners, "ParamKnob", "bind"),
            "WaveView/ParameterValue :bind() MUST NOT grant L2 to ParamKnob.bind",
        )
        self.assertFalse(
            ledger._test_proves_uvi_class_member(lua_snippet, vowners, "ParamMenu", "bind"),
            "WaveView/ParameterValue :bind() MUST NOT grant L2 to ParamMenu.bind",
        )
        self.assertTrue(ledger._test_proves_uvi_class_member(lua_snippet, vowners, "Knob", "outlineColour"))
        self.assertFalse(
            ledger._test_proves_uvi_class_member(lua_snippet, vowners, "Menu", "outlineColour"),
            "Knob.outlineColour MUST NOT grant L2 to Menu.outlineColour",
        )
        self.assertTrue(
            ledger._test_proves_uvi_class_member(lua_snippet, vowners, "FileSelector", "scrollBarThumbColour")
        )
        self.assertFalse(
            ledger._test_proves_uvi_class_member(lua_snippet, vowners, "Viewport", "scrollBarThumbColour"),
            "FileSelector.scrollBarThumbColour MUST NOT grant L2 to Viewport.scrollBarThumbColour",
        )
        self.assertTrue(ledger._test_proves_uvi_class_member(lua_snippet, vowners, "AsyncTask", "cancel"))
        self.assertFalse(
            ledger._test_proves_uvi_class_member(lua_snippet, vowners, "AsyncBrowseForFileTask", "cancel"),
            "AsyncTask:cancel() MUST NOT grant L2 to AsyncBrowseForFileTask.cancel",
        )

    def test_live_ledger_owner_qualified_uvi_classes_200_l2_and_all_9_formats(self) -> None:
        data = ledger.compute_ledger(KONTRA_ROOT)
        uvi_classes = data["summary"]["by_category"]["uvi.lua.classes"]
        self.assertEqual(uvi_classes["total"], 200)
        self.assertEqual(
            uvi_classes["L2"] + uvi_classes["L3"] + uvi_classes["L4"],
            200,
            f"All 200 owner-qualified uvi.lua.classes items should have real-Engine L2+ proofs: {uvi_classes}",
        )
        by_fmt = data["summary"]["by_format"]
        expected_formats = {
            "kontakt",
            "uvi",
            "toontrack",
            "ample",
            "sfz",
            "sf2",
            "decentsampler",
            "hydrogen",
            "native",
        }
        self.assertTrue(expected_formats.issubset(by_fmt.keys()), f"Missing formats: {expected_formats - set(by_fmt)}")
        for fmt in expected_formats - {"kontakt", "uvi"}:
            self.assertEqual(
                by_fmt[fmt]["L0"],
                0,
                f"Secondary format {fmt} should have 0 L0 entries: {by_fmt[fmt]}",
            )
            self.assertEqual(
                by_fmt[fmt]["pct_L2_plus"],
                100.0,
                f"Secondary format {fmt} should be 100% L2-proved in real Engine/Rack: {by_fmt[fmt]}",
            )


class TestCorpusHarvester(unittest.TestCase):
    def test_synthetic_corpus_ignores_comments_and_ranks_frequencies(self) -> None:
        k_abi = toml_io.load_toml(KONTRA_ROOT / "docs/parity/kontakt_abi.toml")
        u_abi = toml_io.load_toml(KONTRA_ROOT / "docs/parity/uvi_abi.toml")
        with tempfile.TemporaryDirectory() as td:
            root = pathlib.Path(td)
            kdir = root / "kontakt"
            (kdir / "LibA").mkdir(parents=True)
            (kdir / "LibB").mkdir(parents=True)
            (kdir / "LibA" / "a.ksp").write_text(
                "on init\n"
                "{ play_note(60, 100, 0, 0) }\n"
                "set_engine_par($ENGINE_PAR_VOLUME, 500000, 0, -1, -1)\n"
                "end on\n",
                encoding="utf-8",
            )
            (kdir / "LibB" / "b.ksp").write_text(
                "on init\n"
                "set_engine_par($ENGINE_PAR_VOLUME, 500000, 0, -1, -1)\n"
                "set_engine_par($ENGINE_PAR_PAN, 500000, 0, -1, -1)\n"
                "end on\n",
                encoding="utf-8",
            )
            k_res = corpus_harvest.harvest_kontakt_corpus(kdir, k_abi)
            self.assertTrue(k_res["scanned"])
            cmds = {r["symbol"]: r for r in k_res["usage"]["commands"]}
            self.assertNotIn("play_note", cmds, "Commented-out KSP command MUST NOT be harvested")
            self.assertEqual(cmds["set_engine_par"]["libraries"], 2)
            self.assertEqual(cmds["set_engine_par"]["calls"], 3)
            eps = {r["symbol"]: r for r in k_res["usage"]["engine_pars"]}
            self.assertEqual(eps["$ENGINE_PAR_VOLUME"]["libraries"], 2)
            self.assertEqual(eps["$ENGINE_PAR_PAN"]["libraries"], 1)

            udir = root / "uvi"
            (udir / "Bank1").mkdir(parents=True)
            (udir / "Bank1" / "main.lua").write_text(
                "-- fadeout(1, 20, true)\n"
                "function onNote(e)\n"
                "  playNote(e.note, e.velocity)\n"
                '  Program:setParameter("Gain", 1.0)\n'
                "end\n",
                encoding="utf-8",
            )
            (udir / "Bank1" / "patch.uvip").write_text(
                '<Program><SamplePlayer SamplePath="a.flac" CoarseTune="0"/><FeedbackMachine DelayTime="0.004"/></Program>',
                encoding="utf-8",
            )
            u_res = corpus_harvest.harvest_uvi_corpus(udir, u_abi)
            self.assertTrue(u_res["scanned"])
            uglob = {r["symbol"]: r for r in u_res["usage"]["lua_globals"]}
            self.assertNotIn("fadeout", uglob, "Commented-out Lua function MUST NOT be harvested")
            self.assertEqual(uglob["playNote"]["calls"], 1)
            uxml = {r["symbol"]: r for r in u_res["usage"]["xml_elements"]}
            self.assertEqual(uxml["SamplePlayer"]["calls"], 1)
            self.assertEqual(uxml["FeedbackMachine"]["calls"], 1)

    def test_dead_stored_control_pars_and_host_rows_in_live_ledger(self) -> None:
        data = ledger.compute_ledger()
        by_id = {e["id"]: e for e in data["entries"]}
        self.assertEqual(by_id["kontakt.ctrlpar.CONTROL_PAR_NKS_TYPE"]["tier"], "L2")
        self.assertEqual(by_id["kontakt.ctrlpar.CONTROL_PAR_NKS_STYLE"]["tier"], "L2")
        self.assertEqual(by_id["kontakt.ctrlpar.CONTROL_PAR_IDENTIFIER"]["tier"], "L2")
        self.assertEqual(by_id["kontakt.dsp.reverb"]["tier"], "L2")
        # Audit 1: w5_kontakt_dsp_fx_oracle.rs smoke-only rows MUST grade L1 (never L2),
        # and silent Gain(0.0) placeholder `core_cell` MUST grade L0.
        self.assertEqual(by_id["kontakt.dsp.reverb2"]["tier"], "L1")
        self.assertEqual(by_id["kontakt.dsp.core_cell"]["tier"], "L0")
        self.assertIn("Gain(0.0)", by_id["kontakt.dsp.core_cell"]["disqualifier"])
        # Audit 6: UVI denominator includes all 3,065 XML params + 182 missing DSP oracles,
        # and refuses `ignored/unsupported` coverage in uvi-elements.tsv as wired L1/L2.
        self.assertEqual(data["summary"]["by_category"]["uvi.xml.params"]["total"], 3065)
        self.assertGreater(data["summary"]["by_category"]["uvi.xml.params"]["L0"], 1000)
        self.assertEqual(data["summary"]["by_category"]["uvi.dsp.oracle"]["total"], 182)
        self.assertEqual(data["summary"]["by_category"]["uvi.dsp.oracle"]["L0"], 182)
        for partial_el in ("CompExp", "Convolver", "AuxEffect", "DigitalEq", "LFO"):
            eid = f"uvi.xml.elem.{partial_el}"
            self.assertEqual(by_id[eid]["tier"], "L0", f"ignored/unsupported {eid} MUST be L0")
            self.assertIn("ignored/unsupported", by_id[eid]["disqualifier"])
        self.assertEqual(data["summary"]["overall"]["pct_L3_plus"], 0.0)
        self.assertEqual(data["summary"]["overall"]["pct_L4"], 0.0)
        md = ledger.render_ledger_markdown(data)
        self.assertIn("L3` Binary Differential Oracle", md)
        self.assertIn("L4` Commercial Corpus Clean", md)
        self.assertIn("% L2+` (Unit)", md)
        self.assertIn("% L3+` (Oracle)", md)
        self.assertIn("% L4` (Corpus)", md)
        self.assertEqual(by_id["kontakt.host.nkb_bank_switching"]["tier"], "L2")
        self.assertEqual(by_id["kontakt.host.midi_cc_learn"]["tier"], "L2")
        self.assertEqual(by_id["kontakt.host.nks2_nav"]["tier"], "L2")
        self.assertEqual(by_id["kontakt.host.komplete_ui"]["tier"], "L2")
        self.assertEqual(by_id["kontakt.host.k8_tools_leap"]["tier"], "L2")
        self.assertEqual(by_id["kontakt.host.microtuning_scala"]["tier"], "L2")
        self.assertEqual(by_id["kontakt.host.nksn_snapshots"]["tier"], "L2")
        # Wave 7D: zero-arg KSP statements & _# event_par families & Kontakt >= 90% L2+
        for sym in (
            "kontakt.ksp.cmd.continue",
            "kontakt.ksp.cmd.exit",
            "kontakt.ksp.cmd.ignore_controller",
            "kontakt.ksp.cmd.ignore_midi",
            "kontakt.ksp.cmd.make_perfview",
            "kontakt.ksp.cmd.reset_ksp_timer",
            "kontakt.evpar.EVENT_PAR_#",
            "kontakt.evpar.EVENT_PAR_MIDI_BYTE_#",
            "kontakt.ksp.var.NI_DND_ITEMS_ARRAY",
            "kontakt.ksp.var.NI_DND_ITEMS_MIDI",
        ):
            self.assertEqual(by_id[sym]["tier"], "L2", f"Wave 7D expected L2 for {sym}")
        self.assertGreaterEqual(data["summary"]["by_format"]["kontakt"]["pct_L2_plus"], 90.0)


if __name__ == "__main__":
    unittest.main()
