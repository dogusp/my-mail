#!/usr/bin/env python3
"""Copies the parts of Qt that my-mail needs, and nothing else, beside its programs.

Which QML modules: what qmlimportscanner, Qt's own tool, finds in the interface. Which libraries: what
the programs, the plugins and the modules are linked to. A plugin that is loaded by its name cannot be
found that way: those are listed here.
"""

import argparse
import json
import re
import shutil
import subprocess
import sys
from pathlib import Path

PLUGINS = [
    # Wayland first, X11 too; offscreen is for the packages' own tests.
    "platforms/libqwayland.so",
    "platforms/libqxcb.so",
    "platforms/libqoffscreen.so",
    "wayland-shell-integration/libxdg-shell.so",
    "wayland-graphics-integration-client/libdmabuf-server.so",
    "wayland-graphics-integration-client/libdrm-egl-server.so",
    "wayland-graphics-integration-client/libqt-plugin-wayland-egl.so",
    # The title bar where a desktop draws none and the user does not want ours.
    "wayland-decoration-client/libbradient.so",
    "xcbglintegrations/libqxcb-egl-integration.so",
    "xcbglintegrations/libqxcb-glx-integration.so",
    # Accents typed with two keys, and input methods.
    "platforminputcontexts/libcomposeplatforminputcontextplugin.so",
    "platforminputcontexts/libibusplatforminputcontextplugin.so",
    "iconengines/libqsvgicon.so",
    "imageformats/libqgif.so",
    "imageformats/libqico.so",
    "imageformats/libqjpeg.so",
    "imageformats/libqsvg.so",
]
# Not here on purpose: `tls` and `networkinformation` (Qt never reaches the network in my-mail, Rust
# does), and `platformthemes` (my-mail looks the same on every desktop, ARCHITECTURE 9).

# Styles that import QtQuick.Controls offers and my-mail never chooses.
OTHER_STYLES = {"Fusion", "FluentWinUI3", "Imagine", "Material", "Universal", "macOS", "iOS", "Windows"}

RESOURCES = [
    "icudtl.dat",
    "qtwebengine_resources.pak",
    "qtwebengine_resources_100p.pak",
    "qtwebengine_resources_200p.pak",
    "v8_context_snapshot.bin",
]


def dynamic(path):
    """The names of the libraries a file is linked to."""
    text = subprocess.run(
        ["readelf", "--dynamic", "--wide", str(path)], check=True, capture_output=True, text=True
    ).stdout
    return re.findall(r"\(NEEDED\).*\[(.+)\]", text)


def is_elf(path):
    with path.open("rb") as file:
        return file.read(4) == b"\x7fELF"


def qml_modules(qt, qml):
    """The folders of the QML modules the interface imports, and those they import."""
    answer = subprocess.run(
        [qt / "libexec/qmlimportscanner", "-rootPath", qml, "-importPath", qt / "qml"],
        check=True, capture_output=True, text=True,
    ).stdout
    found = set()
    for entry in json.loads(answer):
        path = entry.get("path")
        if not path:
            # The interface's own module is inside the program, and QtQml and builtins inside Qt.
            print(f"  not a folder: {entry['name']}", file=sys.stderr)
            continue
        folder = Path(path).resolve()
        if not folder.is_relative_to(qt / "qml"):
            continue
        if not OTHER_STYLES & set(folder.parts) and "QtTest" not in folder.parts:
            found.add(folder)
    return sorted(found)


def main():
    parser = argparse.ArgumentParser()
    for name in ("--qt", "--qml", "--out"):
        parser.add_argument(name, type=Path, required=True)
    parser.add_argument("programs", type=Path, nargs="+")
    arguments = parser.parse_args()
    qt, out = arguments.qt.resolve(), arguments.out

    def take(relative):
        source, target = qt / relative, out / relative
        target.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(source, target)
        return target

    (out / "bin").mkdir(parents=True)
    for program in arguments.programs:
        shutil.copyfile(program, out / "bin" / program.name)
    for plugin in PLUGINS:
        take(f"plugins/{plugin}")
    for resource in RESOURCES:
        take(f"resources/{resource}")
    take("translations/qtwebengine_locales/en-US.pak")
    take("libexec/QtWebEngineProcess")

    modules = qml_modules(qt, arguments.qml)
    for module in modules:
        for file in sorted(module.iterdir()):
            # The types are for tools; the .qml files of Qt's own modules are inside their plugins too.
            if file.is_file() and file.suffix != ".qmltypes":
                take(file.relative_to(qt))

    outside, done = set(), set()
    queue = [path for path in sorted(out.rglob("*")) if path.is_file() and is_elf(path)]
    while queue:
        for name in dynamic(queue.pop()):
            if name in done:
                continue
            done.add(name)
            if (qt / "lib" / name).is_file():
                queue.append(take(f"lib/{name}"))
            else:
                outside.add(name)
    # For the wrappers: what the system has to have (packaging/deb/depends.txt,
    # packaging/appimage/carried.txt).
    (out.parent / "outside.txt").write_text("".join(f"{name}\n" for name in sorted(outside)))
    print(f"{len(modules)} QML modules, {len(outside)} libraries from the system")


if __name__ == "__main__":
    main()
