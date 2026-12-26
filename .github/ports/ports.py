#!/usr/bin/env python3
"""What .github/workflows/ports.yml does on Windows and macOS: tries one part after another and writes down what fails.

    ports.py crates <name> [--no-run] [--features <list>] [--only <names> | --without <names>] <package>...
                                    builds the packages, all that can be built, and runs the tests that were built; --only: those
                                    with one of these words in their names (`a::,b::`), --without: all the others
    ports.py run <name> [--msvc] -- <command>...    one command; --msvc: with Microsoft's compiler in the environment
    ports.py shims <name> <qt>      compiles each C++ file of the app by itself, after a build of the app
    ports.py qt <system> <folder>   downloads and unpacks the archives of qt.txt
    ports.py skip <name> <why>      notes that a part had nothing to work with, which is no failure of its own
    ports.py summary <title>        reads what the others wrote, and prints the faults grouped by cause, in Markdown
    ports.py plan <systems> <parts> which machines each job of the workflow gets, for $GITHUB_OUTPUT
    ports.py groups <workflow>      whether every crate is in one of its groups; needs no Windows and no Mac

Everything lands in target/ports: `<name>.log` and `<name>.json`. A part that failed ends with 1, which makes its job red;
the workflow goes on with the next one.
Standard library only, for Python 3.9 and later.
"""

import hashlib
import json
import os
import re
import subprocess
import sys
import threading
import time
from collections import defaultdict
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
OUT = ROOT / "target" / "ports"
QT_ARCHIVES = "https://download.qt.io/online/qtsdkrepository/"

# Tests that are known to fail on GitHub's machines, by `sys.platform`: {"win32": {"the_test": "why, and until when"}}.
# A part in which nothing else failed is good, and the summary names them.
KNOWN = {}

SYSTEMS = ["windows-2025", "macos-26", "macos-15-intel"]
PARTS = ["crates", "app", "helper", "installer", "packages"]
# So long without a word from the tests, and one of them hangs. The slowest say within a minute that they are slow, and end within ten.
SILENCE = 20 * 60
# Microsoft's debugger, where the machine has it.
DEBUGGER = Path("C:/Program Files (x86)/Windows Kits/10/Debuggers/x64/cdb.exe")
# Only when it is asked for by name.
QUESTIONS = ["random"]


class Part:
    """One part of the trial: its log and its result."""

    def __init__(self, name):
        OUT.mkdir(parents=True, exist_ok=True)
        self.name = name
        self.log = open(OUT / f"{name}.log", "w", encoding="utf-8")
        # Until it is done, for a step that is cut off has no last word.
        self.save("not finished", [])

    def save(self, result, notes):
        content = {"name": self.name, "result": result, "notes": notes}
        (OUT / f"{self.name}.json").write_text(json.dumps(content), encoding="utf-8")

    def say(self, line):
        print(line, flush=True)
        self.log.write(line + "\n")
        self.log.flush()

    def run(self, command, env=None, catch=False, silence=None):
        """Runs a command and copies what it says. With `catch` its standard output is given back instead. When it says nothing for
        `silence` seconds, where the programs it started stand is written down, and they are ended."""
        self.say("$ " + " ".join(map(str, command)))
        caught = OUT / f"{self.name}.out"
        with open(caught, "w+b") as output:
            process = subprocess.Popen(
                list(map(str, command)),
                cwd=ROOT,
                env=env,
                stdin=subprocess.DEVNULL,
                stdout=output if catch else subprocess.PIPE,
                stderr=subprocess.PIPE if catch else subprocess.STDOUT,
            )
            self.heard = time.monotonic()
            over = threading.Event()
            if silence:
                threading.Thread(target=self.watch, args=(silence, over), daemon=True).start()
            for line in process.stderr if catch else process.stdout:
                self.heard = time.monotonic()
                self.say(line.decode("utf-8", "replace").rstrip())
            code = process.wait()
            over.set()
            output.seek(0)
            text = output.read().decode("utf-8", "replace")
        caught.unlink()
        return code, text

    def watch(self, silence, over):
        while not over.wait(5):
            if time.monotonic() - self.heard < silence:
                continue
            for number, program in programs():
                self.say(f"HANGS: {program} said nothing for {silence} seconds; it stands here:")
                self.say(stacks(number, program))
                stop = ["taskkill", "/F", "/PID", number] if sys.platform == "win32" else ["kill", "-9", number]
                subprocess.run(stop, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
            self.heard = time.monotonic()

    def end(self, good, notes=(), result=None):
        self.save(result or ("passed" if good else "failed"), list(notes))
        for note in notes:
            self.say(note)
        self.log.close()
        return 0 if good else 1


def programs():
    """The programs built here that are running: their numbers and paths."""
    if sys.platform == "win32":
        ask = 'Get-CimInstance Win32_Process | ForEach-Object { "$($_.ProcessId) $($_.ExecutablePath)" }'
        command = ["powershell", "-NoProfile", "-Command", ask]
    else:
        command = ["ps", "-axo", "pid=,command="]
    said = subprocess.run(command, stdout=subprocess.PIPE, text=True, errors="replace").stdout
    every = (line.strip().partition(" ") for line in said.splitlines())
    ours = os.path.normcase(str(ROOT / "target" / "debug"))
    return [(number, path) for number, _, path in every if os.path.normcase(path).startswith(ours)]


def stacks(number, program):
    """Where each thread of a program stands."""
    if sys.platform == "win32":
        # The program names only the file of its symbols, which lies beside it.
        symbols = os.path.dirname(program)
        command = [str(DEBUGGER), "-p", number, "-pv", "-lines", "-y", symbols, "-c", ".reload /f; ~*kn 60; qd"]
    elif sys.platform == "darwin":
        command = ["sample", number, "3"]
    else:
        command = ["gdb", "-p", number, "-batch", "-ex", "thread apply all backtrace"]
    try:
        return subprocess.run(
            command, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, errors="replace", timeout=300
        ).stdout
    except (OSError, subprocess.TimeoutExpired) as error:
        return f"nobody can say: {error}"


def options(arguments, *names):
    """Takes `--name value` and `--name` (when its name ends with `!`) out of the arguments."""
    found = {}
    rest = list(arguments)
    for name in names:
        flag = "--" + name.rstrip("!")
        if flag in rest:
            at = rest.index(flag)
            rest.pop(at)
            found[name.rstrip("!")] = True if name.endswith("!") else rest.pop(at)
    return found, rest


def crates(name, *arguments):
    given, packages = options(arguments, "no-run!", "features", "only", "without")
    part = Part(name)
    chosen_tests = []
    if "only" in given:
        chosen_tests = ["--", *given["only"].split(",")]
    elif "without" in given:
        chosen_tests = ["--", *(word for one in given["without"].split(",") for word in ("--skip", one))]
    metadata = subprocess.run(
        ["cargo", "metadata", "--locked", "--no-deps", "--format-version=1"],
        cwd=ROOT, check=True, stdout=subprocess.PIPE,
    ).stdout
    known = {package["name"]: package for package in json.loads(metadata)["packages"]}
    # One that was renamed must not keep Cargo from all the others.
    unknown = [package for package in packages if package not in known]
    packages = [package for package in packages if package in known]
    # `package/feature` is refused where that package is not asked for.
    feature = given.get("features", "/").split("/")

    def cargo(*first, chosen):
        words = ["cargo", *first, *(word for package in chosen for word in ("-p", package))]
        return words + (["--features", "/".join(feature)] if feature[0] in chosen else [])

    # Without the tests first: what only the tests need must not hide a fault of the crate.
    part.run(cargo("build", "--locked", "--keep-going", chosen=packages))
    _, text = part.run(
        cargo("build", "--locked", "--keep-going", "--tests", "--message-format=json-render-diagnostics", chosen=packages),
        catch=True,
    )
    built = defaultdict(set)
    for line in text.splitlines():
        message = json.loads(line) if line.startswith("{") else {}
        if message.get("reason") == "compiler-artifact" and message["profile"]["test"]:
            built[message["package_id"]].add((message["target"]["kind"][0], message["target"]["name"]))

    whole, some, none, runs = [], {}, [], []
    for package in packages:
        targets = {
            (target["kind"][0], target["name"])
            for target in known[package]["targets"]
            if target["test"] and not target.get("required-features")
        }
        there = built[known[package]["id"]]
        if targets <= there:
            whole.append(package)
        elif there:
            some[package] = sorted(name for _, name in targets - there)
            flags = [("--lib",) if kind == "lib" else (f"--{kind}", target) for kind, target in sorted(there)]
            runs.append(([package], [word for flag in flags for word in flag]))
        else:
            none.append(package)
    if whole:
        runs.insert(0, (whole, []))

    good = not (some or none or unknown)
    known = []
    ran = "built"
    if "no-run" not in given:
        ran = "built, tests run"
        for some_packages, targets in runs:
            start = part.log.tell()
            code, _ = part.run(cargo("test", "--locked", "--no-fail-fast", chosen=some_packages) + targets + chosen_tests, silence=SILENCE)
            if code:
                with open(OUT / f"{name}.log", encoding="utf-8") as log:
                    log.seek(start)
                    expected = only_known(log.read())
                known += expected
                good = good and bool(expected)
    notes = [f"{ran}: {', '.join(whole)}"] if whole else []
    notes += [f"only the tests of {given['only']}"] if "only" in given else []
    notes += [f"without the tests of {given['without']}"] if "without" in given else []
    notes += [f"{package}: not built: {', '.join(missing)}" for package, missing in some.items()]
    notes += [f"not built at all, by a fault of its own or of what it needs: {', '.join(none)}"] if none else []
    notes += [f"no such package: {', '.join(unknown)}"] if unknown else []
    notes += [f"known: {one}" for one in known]
    return part.end(good, notes)


def only_known(log):
    """The tests of KNOWN that failed, with their reasons; none if anything else went wrong, too."""
    reasons = KNOWN.get(sys.platform, {})
    found, tests, _ = faults(log)
    # A program that crashed names no test.
    whole = len(re.findall(r"^error: (?:doc)?test failed", log, re.MULTILINE)) == len(
        re.findall(r"^test result: FAILED", log, re.MULTILINE)
    )
    if found or not whole or any(test not in reasons for _, test in tests):
        return []
    return [f"{test}: {reasons[test]}" for _, test in tests]


def msvc():
    """The environment with Microsoft's compiler for 64-bit programs in it."""
    where = Path(os.environ["ProgramFiles(x86)"]) / "Microsoft Visual Studio" / "Installer" / "vswhere.exe"
    studio = subprocess.run(
        [where, "-latest", "-products", "*", "-requires", "Microsoft.VisualStudio.Component.VC.Tools.x86.x64"]
        + ["-property", "installationPath"],
        check=True, stdout=subprocess.PIPE, text=True,
    ).stdout.strip()
    batch = Path(studio) / "VC" / "Auxiliary" / "Build" / "vcvars64.bat"
    said = subprocess.run(
        f'cmd.exe /d /s /c ""{batch}" >nul && set"', check=True, stdout=subprocess.PIPE, text=True, errors="replace"
    ).stdout
    return dict(line.split("=", 1) for line in said.splitlines() if "=" in line[1:])


def run(name, *arguments):
    at = arguments.index("--")
    part = Part(name)
    code, _ = part.run(arguments[at + 1 :], env=msvc() if "--msvc" in arguments[:at] else None)
    return part.end(code == 0)


def skip(name, why):
    return Part(name).end(True, [why], "not tried")


def plan(systems, parts):
    """`all`, or some names with spaces between them."""
    chosen = {}
    for what, asked, there, more in (("systems", systems, SYSTEMS, []), ("parts", parts, PARTS, QUESTIONS)):
        chosen[what] = there if asked.split() in ([], ["all"]) else asked.split()
        if unknown := set(chosen[what]) - set(there + more):
            sys.exit(f"error: no such {what}: {' '.join(sorted(unknown))}; there are: all {' '.join(there + more)}")
    systems, parts = chosen["systems"], chosen["parts"]
    machines = {part: systems if part in parts else [] for part in PARTS + QUESTIONS}
    # They ran on Apple silicon already; its few machines are for the others, unless it is asked for by name.
    if "crates" in parts and len(systems) > 1:
        machines["crates"] = [system for system in systems if system != "macos-26"]
    # One package is for both kinds of Mac.
    if "packages" in parts:
        machines["installed"] = systems
        mac = ["macos-26"] if any(system.startswith("macos") for system in systems) else []
        machines["packages"] = [system for system in systems if system.startswith("windows")] + mac
    else:
        machines["installed"] = []
    # A quick look at what makes the installer for Windows, and at its helper's random numbers.
    for part in ("installer", "random"):
        machines[part] = [system for system in machines[part] if system.startswith("windows")]
    for part, names in machines.items():
        print(f"{part}={json.dumps(names)}")
    return 0


def groups(workflow):
    """Every crate is built and tested by one of the workflow's calls of `ports.py crates`, and a test that needs the Linux desk is
    for Linux only: elsewhere it can't be built, and none of the app's tests runs then."""
    metadata = subprocess.run(
        ["cargo", "metadata", "--locked", "--no-deps", "--format-version=1"],
        cwd=ROOT, check=True, stdout=subprocess.PIPE,
    ).stdout
    there = {package["name"] for package in json.loads(metadata)["packages"]}
    # Each call goes on until an empty line or the next step.
    calls = re.findall(r"ports\.py crates .*?(?=\n\s*\n|\n\s*- name:|\Z)", Path(workflow).read_text(encoding="utf-8"), re.DOTALL)
    named = set(re.findall(r"\bmy-mail[a-z-]*", "\n".join(calls)))
    faults = [f"{name} is in no group of {workflow}" for name in sorted(there - named)]
    faults += [f"{name} is in {workflow} and is no crate" for name in sorted(named - there)]
    # What one job takes of a crate's tests, another one leaves to it: the same words, so that none is run by nobody.
    halves = {"only": set(), "without": set()}
    for call in calls:
        for which, words in re.findall(r"--(only|without)\s+(\S+)", call):
            halves[which] |= {(words, name) for name in re.findall(r"\bmy-mail[a-z-]*", call)}
    for words, name in sorted(halves["only"] ^ halves["without"]):
        faults.append(f"{name}: the tests of {words} are not in one group and left out of the other")
    linux = re.compile(r'^#!?\[cfg\(target_os = "linux"\)\]$', re.MULTILINE)
    for test in sorted((ROOT / "app" / "tests").glob("*.rs")):
        text = test.read_text(encoding="utf-8")
        if re.search(r"^mod desk;$", text, re.MULTILINE) and not linux.search(text):
            faults.append(f"app/tests/{test.name} uses the desk and is not for Linux only")
    if faults:
        sys.exit("\n".join(faults))
    print(f"{len(there)} crates, each in a group")
    return 0


def shims(name, qt):
    part = Part(name)
    generated = sorted((ROOT / "target" / "debug" / "build").glob("**/out/cxxqtbuild/include/my-mail/src"))
    if not generated:
        return part.end(False, ["the app's build script did not get as far as its C++ headers"])
    include = max(generated, key=lambda path: path.stat().st_mtime).parents[1]
    qt = Path(qt)
    modules = ["QtCore", "QtGui", "QtNetwork", "QtQml", "QtQmlIntegration", "QtQuick", "QtQuickControls2"]
    modules += ["QtOpenGL", "QtWebChannel", "QtPositioning", "QtWebEngineCore", "QtWebEngineQuick"]
    if sys.platform == "win32":
        env = msvc()
        # A list is searched for its first word in our own PATH, not in this one.
        compiler = next(
            str(Path(folder) / "cl.exe") for folder in env.get("Path", env.get("PATH", "")).split(";")
            if folder and (Path(folder) / "cl.exe").is_file()
        )
        command = [compiler, "/nologo", "/Zs", "/TP", "/std:c++17", "/Zc:__cplusplus", "/permissive-", "/EHsc", "/utf-8"]
        folders = [include, qt / "include", *(qt / "include" / module for module in modules)]
        command += [f"/I{folder}" for folder in folders]
    else:
        env = None
        command = ["clang++", "-fsyntax-only", "-x", "c++", "-std=c++17", "-ferror-limit=0", f"-I{include}", f"-F{qt / 'lib'}"]
        command += [f"-I{qt / 'lib' / f'{module}.framework' / 'Headers'}" for module in modules]
        # A module without a library is no framework.
        command += [f"-I{folder}" for folder in (qt / "include", *(qt / "include" / module for module in modules))]
    failed = []
    # A shim of one system alone has its name at the end; crash.cpp is for those with signals.
    others = {"win32": ("_linux", "_macos"), "darwin": ("_linux", "_windows")}[sys.platform]
    files = sorted(
        file for file in (ROOT / "app" / "shims").glob("*.cpp")
        if not file.stem.endswith(others) and not (sys.platform == "win32" and file.stem == "crash")
    )
    for file in files:
        code, _ = part.run([*command, file], env=env)
        if code:
            failed.append(file.name)
    good = [file.name for file in files if file.name not in failed]
    return part.end(not failed, [f"fails: {', '.join(failed) or 'none'}", f"compiles: {', '.join(good) or 'none'}"])


def qt(system, folder):
    part = Part("qt")
    folder = Path(folder)
    folder.mkdir(parents=True)
    lines = (Path(__file__).parent / "qt.txt").read_text(encoding="utf-8").splitlines()
    chosen = [line.split() for line in lines if not line.startswith("#")]
    chosen = [(checksum, address) for checksum, address in chosen if address.startswith(system + "/")]
    if not chosen:
        return part.end(False, [f"no archives for {system}"])
    for checksum, address in chosen:
        archive = folder / "archive.7z"
        part.say(address)
        # curl, as the scripts in packaging/ do it.
        code, _ = part.run(
            ["curl", "--proto", "=https", "--proto-redir", "=https", "--tlsv1.2", "--retry", "3", "-fsSL"]
            + ["-o", archive, QT_ARCHIVES + address]
        )
        if code:
            return part.end(False, [f"{address} was not downloaded"])
        seen = hashlib.sha256()
        with open(archive, "rb") as file:
            while piece := file.read(1 << 20):
                seen.update(piece)
        if seen.hexdigest() != checksum:
            return part.end(False, [f"{address} has another checksum: {seen.hexdigest()}"])
        # Both are on GitHub's machines. macOS's own tar reads 7z and keeps the links inside Qt's frameworks.
        if sys.platform == "win32":
            command = ["7z", "x", "-y", "-bso0", "-bsp0", f"-o{folder}", archive]
        else:
            command = ["tar", "-xf", archive, "-C", folder]
        code, _ = part.run(command)
        if code:
            return part.end(False, [f"{address} was not unpacked"])
        archive.unlink()
    code, _ = part.run([folder / "bin" / ("qmake.exe" if sys.platform == "win32" else "qmake"), "-query"])
    return part.end(code == 0)


# The first that fits names the cause. What fits none is listed under its own message.
CAUSES = [
    ("The D-Bus crates, which are Linux only", r"ashpd|zbus|oo7"),
    ("A Linux kernel interface", r"timerfd|eventfd|itimerspec|landlock|seccomp|sys/syscall\.h|<?sched\.h|prctl|statx|/proc/"),
    ("Unix file modes, links, owners, descriptors or processes", (
        r"`unix`|os::unix|os::fd|\bO_[A-Z]+\b|custom_flags|from_mode|`mode`|`uid`|symlink|mkfifo|rustix|libc|"
        r"into_vec|from_vec|`metadata` found for type `!`|unistd\.h|sys/\w+\.h|signal_hook|sigaction|SIG[A-Z]+"
    )),
    ("OpenSSL", r"openssl|libcrypto|libssl"),
    ("libclang or bindgen", r"libclang|bindgen"),
    ("A C or C++ header that is not there", r"C1083|file not found|No such file or directory"),
    ("Linking", r"LNK\d+|linking with|Undefined symbols|\bld: "),
    ("The compiler takes our C++ otherwise", r"error C\d+|\.(cpp|h)[:(]"),
]
RUST = re.compile(r"^error(?:\[(E\d+)\])?: (.+)$")
PLACE = re.compile(r"^\s*--> (.+?):(\d+):\d+$")
CLANG = re.compile(r"([^\s:]+\.(?:c|cc|cpp|h|hpp|mm|S)):(\d+):\d+: (?:fatal )?error: (.+)$")
CL = re.compile(r"([^\s(][^(]*\.(?:c|cc|cpp|h|hpp|asm))\((\d+)\): (?:fatal )?error (.+)$")
LINK = re.compile(r"((?:fatal )?error LNK\d+: .+|Undefined symbols for .+|(?<![\w-])ld: (?!warning).+)$")
TEST = re.compile(r"^test (.+?) \.\.\. FAILED$")
SLOW = re.compile(r"^test (.+?) has been running for over")
PANIC = re.compile(r"^thread '(.+?)'.* panicked at (.+?):(\d+):\d+:$")
OUTPUT = re.compile(r"^---- (.+?) stdout ----$")
RUNNING = re.compile(r"^\s+Running (?:unittests )?(\S+) \((?:.*[/\\])?(\w+)-[0-9a-f]+(?:\.exe)?\)")
DOCS = re.compile(r"^\s+Doc-tests (\S+)")
ENDINGS = ("could not compile", "aborting due to", "test failed", "doctest failed", "build failed")
ENDS_ALONE = re.compile(r"^\d+ targets? failed|^process didn't exit successfully")


def short(path):
    """A path from our own folder, or from the crate it belongs to."""
    path = path.strip().replace("\\", "/")
    root = str(ROOT).replace("\\", "/")
    if path.startswith(root + "/"):
        path = path[len(root) + 1 :]
    return re.sub(r"^.*/registry/src/[^/]+/", "", path)


def faults(text):
    """The faults of one log: a list of (message, place), and those of the tests as {test: message}."""
    lines = re.sub(r"\x1b\[[0-9;]*m", "", text).splitlines()
    found, tests, panics, slow = [], {}, {}, []
    where = told_by = ""
    for at, line in enumerate(lines):
        after = lines[at + 1 : at + 8]
        if match := RUST.match(line):
            message = match[2]
            if message.startswith(ENDINGS) or ENDS_ALONE.match(message):
                continue
            place = next((one for one in map(PLACE.match, after) if one), None)
            found.append((message, f"{short(place[1])}:{place[2]}" if place else ""))
        elif match := CL.search(line) or CLANG.search(line):
            found.append((match[3], f"{short(match[1].split('cargo:warning=')[-1])}:{match[2]}"))
        elif match := LINK.search(line):
            found.append((match[1], ""))
        elif match := RUNNING.match(line):
            where, told_by = f"{match[2]} ({short(match[1])})", ""
        elif match := DOCS.match(line):
            where = f"{match[1]} (documentation)"
        elif match := OUTPUT.match(line):
            told_by = match[1]
        elif match := PANIC.match(line):
            message = lines[at + 1].strip() if at + 1 < len(lines) else ""
            # In a thread of the test's own, only the heading over its output says whose it is. The first is the cause.
            panics.setdefault((where, told_by or match[1]), f"{message} ({short(match[2])}:{match[3]})")
        elif match := TEST.match(line):
            tests[where, match[1]] = ""
        elif match := SLOW.match(line):
            slow.append(f"{where}: {match[1]}")
    for test in tests:
        tests[test] = panics.get(test, "no message; see the log")
    return found, tests, slow


def code(text, length=220):
    text = " ".join(text.split()).replace("`", "'")
    return f"`{text[:length]}{'…' if len(text) > length else ''}`" if text else ""


def summary(title):
    parts = [json.loads(file.read_text(encoding="utf-8")) for file in sorted(OUT.glob("*.json"), key=lambda f: f.stat().st_mtime)]
    print(f"## {title}\n\n| Part | Result | |\n| --- | --- | --- |")
    groups = defaultdict(lambda: defaultdict(set))
    failing, slow = defaultdict(list), []
    for part in parts:
        found, tests, waiting = faults((OUT / f"{part['name']}.log").read_text(encoding="utf-8"))
        slow += waiting
        for message, place in found:
            cause = next((name for name, pattern in CAUSES if re.search(pattern, f"{message} {place}", re.IGNORECASE)), "Other")
            groups[cause][message].add(place)
        for (where, test), message in tests.items():
            failing[message].append(f"{where}: {test}")
        notes = "<br>".join(note.replace("|", "\\|") for note in part["notes"])
        print(f"| {part['name']} | {part['result']} | {notes} |")
    if not parts:
        print("\nNothing was tried; see the steps before.")
    print("\n### Faults by cause\n")
    if not groups:
        print("None that this script recognises.")
    order = [name for name, _ in CAUSES] + ["Other"]
    for cause in sorted(groups, key=order.index):
        messages = groups[cause]
        places = {place for some in messages.values() for place in some if place}
        files = sorted({place.rsplit(":", 1)[0] for place in places})
        print(f"<details open><summary><b>{cause}</b>: {len(messages)} messages, {len(places)} places</summary>\n")
        if files:
            print(f"Files: {', '.join(map(code, files[:40]))}\n")
        for message, where in sorted(messages.items(), key=lambda item: (-len(item[1]), item[0]))[:40]:
            shown = sorted(filter(None, where))
            more = f" and {len(shown) - 6} more" if len(shown) > 6 else ""
            print(f"- {code(message)} {', '.join(map(code, shown[:6]))}{more}")
        print(f"{'- (more in the log)' if len(messages) > 40 else ''}\n</details>\n")
    print(f"### Tests that failed: {sum(map(len, failing.values()))}\n")
    for message, tests in sorted(failing.items(), key=lambda item: (-len(item[1]), item[0]))[:150]:
        print(f"- {code(message, 400)}: {', '.join(map(code, tests[:12]))}{f' and {len(tests) - 12} more' if len(tests) > 12 else ''}")
    if slow:
        print("\n### Tests that ran for more than a minute\n")
        for test in sorted(set(slow)):
            print(f"- {code(test)}")
    return 0


if __name__ == "__main__":
    for stream in (sys.stdout, sys.stderr):
        stream.reconfigure(encoding="utf-8")
    COMMANDS = {"crates": crates, "run": run, "shims": shims, "qt": qt, "skip": skip, "summary": summary, "plan": plan,
                "groups": groups}
    if len(sys.argv) < 3 or sys.argv[1] not in COMMANDS:
        sys.exit(__doc__)
    sys.exit(COMMANDS[sys.argv[1]](*sys.argv[2:]))
