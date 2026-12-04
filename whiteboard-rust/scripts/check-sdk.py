#!/usr/bin/env python3
"""Build and verify the pinned SDK nightly; registry authentication is required."""
from pathlib import Path
import subprocess
import sys

root = Path(__file__).resolve().parents[1]
command = ["cargo", "build", "-p", "whiteboard-app", "--features", "ditto"]
result = subprocess.run(command, cwd=root, text=True, stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
(root / "sdk-build.log").write_text(result.stdout)
print(result.stdout)
if result.returncode:
    sys.exit(result.returncode)
subprocess.run(["cargo", "test", "--workspace", "--all-targets", "--locked", "--features", "ditto"], cwd=root, check=True)
subprocess.run(["cargo", "clippy", "--workspace", "--all-targets", "--locked", "--features", "ditto", "--", "-D", "warnings"], cwd=root, check=True)
