"""GPU-free tests for the explicit primary GPU selection."""
import os
import pathlib
import sys
import unittest
from unittest.mock import patch
from types import SimpleNamespace

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parents[1] / "launcher"))
import sync_env
import wintune

A = "GPU-aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa"
B = "GPU-bbbbbbbb-bbbb-bbbb-bbbb-bbbbbbbbbbbb"


def gpu(uuid, index, vram):
    return dict(uuid=uuid, index=index, name=uuid, cc=8.6,
                driver="600.0", vram_gib=vram)


class PrimaryGPU(unittest.TestCase):
    def test_nvidia_uses_real_index_and_uuid(self):
        output = f"7, {A}, RTX 3060, 8.6, 600.0, 12288\ninvalid\n2, {B}, RTX 3070, 8.6, 600.0, 8192\n"
        with patch.object(sync_env.subprocess, "run", return_value=SimpleNamespace(stdout=output, returncode=0)):
            self.assertEqual([(g["index"], g["uuid"]) for g in sync_env._nvidia()], [(7, A), (2, B)])

    def test_explicit_selection_survives_reordering(self):
        for rows in ([gpu(A, 7, 12), gpu(B, 2, 8)], [gpu(B, 7, 8), gpu(A, 2, 12)]):
            with patch.dict(os.environ, {"SYNC_PRIMARY_GPU_UUID": A}):
                result = sync_env.check({"gpus": rows, "ram_gib": 64})
                self.assertTrue(result["ok"])
                self.assertEqual(result["gpu"]["uuid"], A)
                self.assertEqual(result["gpu"]["index"], next(g["index"] for g in rows if g["uuid"] == A))

    def test_no_fallback_for_missing_duplicate_or_unsupported(self):
        for rows in ([gpu(B, 0, 8)], [gpu(A, 0, 12), gpu(A, 1, 8)], [dict(gpu(A, 0, 12), cc=5.0), gpu(B, 1, 8)]):
            with patch.dict(os.environ, {"SYNC_PRIMARY_GPU_UUID": A}):
                result = sync_env.check({"gpus": rows, "ram_gib": 64})
                self.assertFalse(result["ok"])

    def test_default_selection_is_unchanged(self):
        with patch.dict(os.environ, {"SYNC_PRIMARY_GPU_UUID": ""}):
            result = sync_env.check({"gpus": [gpu(B, 0, 8), gpu(A, 1, 12)], "ram_gib": 64})
            self.assertEqual(result["gpu"]["uuid"], A)

    def test_preflight_monitor_carries_uuid(self):
        output = f"RTX 3060, 12288, 1024, 11264, 1000, 20, 170, 40, 3, 4, 16, Enabled, Enabled, 600.0, 0, {A}\n"
        with patch.object(wintune.subprocess, "run", return_value=SimpleNamespace(stdout=output)):
            self.assertEqual(wintune.nvidia()[0]["uuid"], A)


if __name__ == "__main__":
    unittest.main()
