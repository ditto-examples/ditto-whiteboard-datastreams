#!/usr/bin/env python3
"""Run on macOS with Swift. Export from actual Apple sources, without editing that app."""
from pathlib import Path
import os
import shutil
import subprocess
import tempfile

root = Path(__file__).resolve().parents[2]
with tempfile.TemporaryDirectory(prefix="whiteboard-fixtures-") as directory:
    work = Path(directory)
    sources = work / "Sources/Export"
    shutil.copytree(root / "whiteboard-apple/Packages/WhiteboardCore/Sources/WhiteboardCore", sources)
    shutil.copy(root / "whiteboard-rust/scripts/export-fixtures.swift", sources / "Export.swift")
    (work / "Package.swift").write_text('''// swift-tools-version: 6.0
import PackageDescription
let package = Package(name: "FixtureExport", platforms: [.macOS(.v14)],
  dependencies: [.package(url: "https://github.com/apple/swift-protobuf.git", exact: "1.38.1")],
  targets: [.executableTarget(name: "Export", dependencies: [.product(name: "SwiftProtobuf", package: "swift-protobuf")],
    exclude: ["whiteboard.proto"])])
''')
    env = os.environ.copy()
    env["SDKROOT"] = subprocess.check_output(["xcrun", "--sdk", "macosx", "--show-sdk-path"], text=True).strip()
    subprocess.run(["swift", "run", "--package-path", str(work), "Export", str(root / "whiteboard-rust/tests/fixtures")], check=True, env=env)
