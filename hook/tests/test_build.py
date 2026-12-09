"""The test hook (forzamp-test.dll): hook/build.py with tests/adapters/<module>.c in place of src/<module>.c where an
adapter exists (each adapter includes its module and adds the tests' entry points), FH2_TWEAKS_TEST defined.

Usage: python tests/test_build.py /path/to/zig [--build-dir DIR] [--output PATH]"""
import importlib.util
from pathlib import Path
import sys

HERE = Path(__file__).resolve().parent
spec = importlib.util.spec_from_file_location("forzamp_hook_build", HERE.parent / "build.py")
module = importlib.util.module_from_spec(spec)
spec.loader.exec_module(module)

if __name__ == "__main__":
    if "--diagnostic" in sys.argv:
        raise SystemExit("the test hook and --diagnostic cannot be combined")
    adapters = HERE / "adapters"
    module.SOURCES = [str(adapters / name.removeprefix("src/")) if (adapters / name.removeprefix("src/")).exists()
                      else str(module.SOURCE / name) for name in module.SOURCES]
    module.FILE_NAME = "forzamp-test.dll"
    original_arguments = module.compiler_arguments
    module.compiler_arguments = lambda compiler, options: [*original_arguments(compiler, options), "-DFH2_TWEAKS_TEST=1",
                                                           "-Wno-unused-function"]
    module.main()
