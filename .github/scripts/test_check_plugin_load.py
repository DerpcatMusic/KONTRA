import ctypes
from pathlib import Path
import unittest
from unittest.mock import patch

from check_plugin_load import binaries, check_binary, check_windows_imports, verify_vst3_factory


def make_fake_factory_image(class_count=2, null_factory=False, null_vtbl=False,
                            null_release=False, null_count=False):
    released = []
    keepalive = []

    class FakeVtbl(ctypes.Structure):
        _fields_ = [
            ("query_interface", ctypes.c_void_p),
            ("add_ref", ctypes.c_void_p),
            ("release", ctypes.c_void_p),
            ("get_factory_info", ctypes.c_void_p),
            ("count_classes", ctypes.c_void_p),
        ]

    class FakeFactory(ctypes.Structure):
        _fields_ = [("vtbl", ctypes.c_void_p)]

    fn_release_t = ctypes.CFUNCTYPE(ctypes.c_uint32, ctypes.c_void_p)
    fn_count_t = ctypes.CFUNCTYPE(ctypes.c_int32, ctypes.c_void_p)

    def release_impl(_this):
        released.append(True)
        return 0

    def count_impl(_this):
        return class_count

    release_cb = fn_release_t(release_impl)
    count_cb = fn_count_t(count_impl)
    keepalive.extend([release_cb, count_cb])

    vtbl = FakeVtbl(
        query_interface=0,
        add_ref=0,
        release=0 if null_release else ctypes.cast(release_cb, ctypes.c_void_p).value,
        get_factory_info=0,
        count_classes=0 if null_count else ctypes.cast(count_cb, ctypes.c_void_p).value,
    )
    factory = FakeFactory(vtbl=0 if null_vtbl else ctypes.addressof(vtbl))
    keepalive.extend([vtbl, factory])

    def get_factory():
        return None if null_factory else ctypes.addressof(factory)

    class FakeImage:
        GetPluginFactory = staticmethod(get_factory)

    return FakeImage(), released, keepalive


class PluginLoadTests(unittest.TestCase):
    def test_rejects_normal_and_delay_loaded_redistributable(self):
        for dll in (
            "VCRUNTIME140.dll",
            "MSVCP140_1.dll",
            "concrt140.dll",
        ):
            for table in ("imports", "delay load imports"):
                with self.subTest(dll=dll, table=table):
                    with self.assertRaisesRegex(ValueError, f"dynamic MSVC runtime imports: {dll.lower()}"):
                        check_windows_imports(f"  Section contains the following {table}:\n\n    {dll}\n")

    def test_accepts_windows_system_libraries(self):
        check_windows_imports("Image has the following dependencies:\n    KERNEL32.dll\n    ucrtbase.dll\n")
        for table in ("imports", "delay load imports"):
            with self.subTest(table=table):
                check_windows_imports(
                    f"  Section contains the following {table}:\n\n    api-ms-win-crt-runtime-l1-1-0.dll\n"
                )
        with self.assertRaisesRegex(ValueError, "no DLL imports"):
            check_windows_imports("unrecognized output")

    def test_checks_the_architecture_binary_inside_each_vst3_bundle(self):
        for platform, vst3 in (
            ("linux-x86_64", "Contents/x86_64-linux/KONTRA.so"),
            ("windows-x86_64", "Contents/x86_64-win/KONTRA.vst3"),
        ):
            with self.subTest(platform=platform):
                root = Path("bundles")
                self.assertEqual(binaries(platform, root), [
                    (root / "KONTRA.clap", "clap_entry"),
                    (root / "KONTRA.vst3" / vst3, "GetPluginFactory"),
                ])
        self.assertEqual(binaries("windows-x86_64", root, installed=True), [
            (root / "CLAP/KONTRA.clap", "clap_entry"),
            (root / "VST3/KONTRA.vst3/Contents/x86_64-win/KONTRA.vst3", "GetPluginFactory"),
        ])

    def test_load_reports_a_missing_export(self):
        path = Path(__file__)
        with patch("check_plugin_load.subprocess.check_output", return_value=""), \
                patch("check_plugin_load.ctypes.CDLL", return_value=object()):
            with self.assertRaisesRegex(AttributeError, "clap_entry"):
                check_binary(path, "clap_entry")

    def test_vst3_factory_validates_class_count_and_releases(self):
        image, released, _keepalive = make_fake_factory_image(class_count=2)
        self.assertEqual(verify_vst3_factory(image, windows=False), 2)
        self.assertEqual(len(released), 1)

    def test_vst3_factory_rejects_null_and_broken_vtables(self):
        for label, kwargs, pattern in (
            ("null factory", {"null_factory": True}, "returned null"),
            ("null vtbl", {"null_vtbl": True}, "vtable pointer is null"),
            ("null release", {"null_release": True}, "release vtable slot is null"),
            ("null countClasses", {"null_count": True}, "countClasses vtable slot is null"),
        ):
            with self.subTest(case=label):
                image, released, _keepalive = make_fake_factory_image(**kwargs)
                with self.assertRaisesRegex(ValueError, pattern):
                    verify_vst3_factory(image, windows=False)
                self.assertEqual(len(released), 0)

    def test_vst3_factory_rejects_non_positive_class_count_and_still_releases(self):
        for count in (0, -1):
            with self.subTest(count=count):
                image, released, _keepalive = make_fake_factory_image(class_count=count)
                with self.assertRaisesRegex(ValueError, f"returned {count}"):
                    verify_vst3_factory(image, windows=False)
                self.assertEqual(len(released), 1)

    def test_check_binary_invokes_vst3_factory(self):
        path = Path(__file__)
        image, released, _keepalive = make_fake_factory_image(class_count=1)
        with patch("check_plugin_load.subprocess.check_output", return_value=""), \
                patch("check_plugin_load.ctypes.CDLL", return_value=image):
            check_binary(path, "GetPluginFactory")
        self.assertEqual(len(released), 1)
