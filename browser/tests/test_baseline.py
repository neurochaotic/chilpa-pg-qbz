"""tools/check-baseline refuses a helper bundle built for a newer CPU (chilpa#53)."""
from pathlib import Path
import platform
import shutil
import subprocess
import sys
import tempfile
import unittest

CHECK = Path(__file__).resolve().parents[2] / "tools/check-baseline"
PLAIN = "int shift(int a, int b) { return a << b; }\n"
HASWELL = (
    "unsigned long shift(unsigned long a, unsigned long b) {\n"
    "  unsigned long out;\n"
    '  __asm__("shlx %2, %1, %0" : "=r"(out) : "r"(a), "r"(b));\n'
    "  return out;\n"
    "}\n"
)


@unittest.skipUnless(
    sys.platform == "linux" and platform.machine() == "x86_64" and shutil.which("cc") and shutil.which("objdump"),
    "needs Linux on x86-64, cc and objdump: the check reads ELF files",
)
class BaselineTest(unittest.TestCase):
    def library(self, folder, name, body):
        source = Path(folder) / "source.c"
        source.write_text(body)
        command = ["cc", "-O2", "-march=x86-64", "-shared", "-fPIC", "-o", str(Path(folder) / name), str(source)]
        subprocess.run(command, check=True)
        source.unlink()

    def check(self, folder):
        return subprocess.run([sys.executable, str(CHECK), folder], capture_output=True, text=True)

    def test_a_baseline_bundle_passes(self):
        with tempfile.TemporaryDirectory() as folder:
            self.library(folder, "libz.so.1", PLAIN)
            result = self.check(folder)
            self.assertEqual(result.returncode, 0, result.stderr)

    def test_a_library_built_for_a_newer_cpu_is_refused(self):
        with tempfile.TemporaryDirectory() as folder:
            self.library(folder, "libz.so.1", HASWELL)
            result = self.check(folder)
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("libz.so.1: shlx", result.stderr)

    def test_a_library_that_chooses_its_code_at_run_time_is_allowed(self):
        with tempfile.TemporaryDirectory() as folder:
            self.library(folder, "libcrypto.so.3", HASWELL)
            result = self.check(folder)
            self.assertEqual(result.returncode, 0, result.stderr)


if __name__ == "__main__":
    unittest.main()
