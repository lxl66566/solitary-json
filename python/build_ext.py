"""Build the native extension and place it inside the Python package."""

from __future__ import annotations

import os
import shutil
import subprocess
import sys
import sysconfig
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
PACKAGE = Path(__file__).resolve().parent / "solitary_json"


def artifact_name() -> str:
    if sys.platform == "darwin":
        return "libsolitary_json_native.dylib"
    if sys.platform == "win32":
        return "solitary_json_native.dll"
    return "libsolitary_json_native.so"


def main() -> None:
    subprocess.run(
        ["cargo", "build", "--release", "-p", "solitary-json-python"],
        cwd=ROOT,
        # The Windows build links the import library of the invoking
        # interpreter; other platforms ignore the variable.
        env={**os.environ, "PYTHON": sys.executable},
        check=True,
    )
    suffix = sysconfig.get_config_var("EXT_SUFFIX")
    if not suffix:
        raise SystemExit("EXT_SUFFIX is unavailable")
    artifact = ROOT / "target" / "release" / artifact_name()
    if not artifact.is_file():
        raise SystemExit(f"native artifact not found: {artifact}")
    target = PACKAGE / f"_solitary_json{suffix}"
    shutil.copy2(artifact, target)
    print(target)


if __name__ == "__main__":
    main()
