#!/usr/bin/env python3
"""Keep the SDK-free manifests exact mirrors, with only SDK edges and paths changed."""
from pathlib import Path
import sys

root = Path(__file__).resolve().parents[1]
expected = {}
workspace = (root / "Cargo.toml").read_text().replace('members = ["crates/*"]', 'members = ["core", "transport", "app"]').replace('exclude = ["sdk-free"]\n', '').replace('path = "crates/whiteboard-core"', 'path = "core"').replace('path = "crates/whiteboard-transport"', 'path = "transport"')
expected["Cargo.toml"] = workspace
for short in ["core", "transport", "app"]:
    content = (root / f"crates/whiteboard-{short}/Cargo.toml").read_text()
    if short == "core":
        content = content.replace('name = "whiteboard-core"', 'name = "whiteboard-core"\nbuild = "../../crates/whiteboard-core/build.rs"')
        content += '\n[lib]\npath = "../../crates/whiteboard-core/src/lib.rs"\n'
    if short == "transport":
        content = content[:content.index('[[example]]')]
        content = '\n'.join(line for line in content.split('\n') if not line.startswith(('dittolive-ditto', 'ditto = ')))
        content += '\n[lib]\npath = "../../crates/whiteboard-transport/src/lib.rs"\n\n[lints.rust]\nunexpected_cfgs = { level = "warn", check-cfg = [\'cfg(feature, values("ditto"))\'] }\n'
    if short == "app":
        content = content.replace('ditto = ["whiteboard-transport/ditto"]\n','')
        content += '\n[[bin]]\nname = "whiteboard-app"\npath = "../../crates/whiteboard-app/src/main.rs"\n'
    expected[f"{short}/Cargo.toml"] = content
for name, content in expected.items():
    target = root / "sdk-free" / name
    if "--write" in sys.argv:
        target.write_text(content)
    elif target.read_text() != content:
        sys.exit(f"Stale SDK-free manifest: {target}; run scripts/check-harness.py --write")
