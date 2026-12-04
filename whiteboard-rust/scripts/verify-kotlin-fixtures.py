#!/usr/bin/env python3
"""Verify Swift-exported fixtures using unchanged Kotlin domain/protocol sources; no Android SDK."""
from pathlib import Path
import platform
import shutil
import subprocess
import tempfile

root = Path(__file__).resolve().parents[2]
# Use the same pinned compiler as the Rust build, installed by the Cargo test step.
platform_name = {("Darwin", "arm64"): "macos-aarch_64", ("Darwin", "x86_64"): "macos-x86_64", ("Linux", "x86_64"): "linux-x86_64"}[(platform.system(), platform.machine())]
compiler = next((Path.home() / ".cargo/registry/src").glob(f"*/protoc-bin-vendored-{platform_name}-3.2.0/bin/protoc"))
with tempfile.TemporaryDirectory(prefix="whiteboard-kotlin-") as directory:
    work = Path(directory)
    sources = work / "src/main/kotlin"
    sources.mkdir(parents=True)
    java = work / "src/main/java"
    java.mkdir(parents=True)
    original = root / "whiteboard/app/src/main/java/com/ditto/whiteboard"
    for area in ["domain", "protocol"]:
        for source in (original / area).glob("*.kt"):
            shutil.copy(source, sources / source.name)
    shutil.copy(root / "whiteboard-rust/scripts/verify-fixtures.kt", sources / "Main.kt")
    proto = root / "whiteboard/app/src/main/proto"
    subprocess.run([str(compiler), f"--java_out=lite:{java}", f"-I{proto}", str(proto / "whiteboard.proto")], check=True)
    (work / "settings.gradle.kts").write_text('pluginManagement { repositories { gradlePluginPortal(); mavenCentral() } }\nrootProject.name = "whiteboard-fixtures"\n')
    (work / "build.gradle.kts").write_text('''plugins {
  kotlin("jvm") version "2.3.21"
  kotlin("plugin.serialization") version "2.3.21"
  application
}
repositories { mavenCentral() }
dependencies {
  implementation("org.jetbrains.kotlinx:kotlinx-serialization-json:1.11.0")
  implementation("org.jetbrains.kotlinx:kotlinx-collections-immutable:0.4.0")
  implementation("com.google.protobuf:protobuf-javalite:4.35.1")
}
application { mainClass.set("com.ditto.whiteboard.protocol.MainKt") }
''')
    subprocess.run([str(root / "whiteboard/gradlew"), "-p", str(work), "--no-daemon", "run", "--args=" + str(root / "whiteboard-rust/tests/fixtures")], check=True)
