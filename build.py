#!/usr/bin/env python3
"""Build and install OpenSpades (Rust port) as a self-contained Flatpak.

    ./build.py [--verbose] [--clean] [--debug] [--toolbox|--distrobox]

The script:
  1. installs flatpak / flatpak-builder if missing;
  2. uses only the system Flathub remote: if it is disabled, build.py says so
     and GNOME asks for the administrator password (PolicyKit) to enable it;
     the freedesktop base, GL extension and GNOME runtime/SDK 51 are installed
     into the system installation; there is no user Flathub fallback;
  3. stages the Rust workspace and the game resources;
  4. runs flatpak-builder and installs the app per-user from a local remote.

The Flatpak is the whole game: `flatpak run io.github.nicobm.OpenSpadesRs` starts the
client. The launcher and the game live in the same binary.

By default it prints one short line per finished phase (1/6 ... 6/6); the
tools' output goes to a tmpfs file (XDG_RUNTIME_DIR) that is deleted on exit.
--verbose streams the whole build output instead.

--clean ignores the module cache (a full rebuild).
--debug also installs the .Debug runtime (gdb symbols); not needed to play.

Any Wayland desktop with Flatpak works. If the host has flatpak-builder,
build.py uses that binary directly (the native toolchain). Otherwise it builds
in a rootless `fedora-openspades-build` container (Fedora 45) with toolbox
when toolbox is installed, or with distrobox when that is what the system has.
When neither flatpak-builder nor toolbox is found, it tells the user to install
flatpak-builder with the distribution's package manager or to install
distrobox (and offers to run either command). `--toolbox`/`--distrobox` (or
OPENSPADES_BUILD_BACKEND) force the choice, and OPENSPADES_BUILD_BACKEND=native
forces the host toolchain.
"""

from __future__ import annotations

import atexit
import os
import re
import shlex
import shutil
import subprocess
import sys
import time
from pathlib import Path

APP_ID = "io.github.nicobm.OpenSpadesRs"
MANIFEST = f"{APP_ID}.yml"
# Build-time endpoint only: the Flathub repository, used to install the
# runtime/SDK at build time.
FLATHUB_REPO = "https://flathub.org/repo/flathub.flatpakrepo"
# GNOME 51 is based on freedesktop 26.08 (base runtime, SDK and GL extension).
RUNTIME_VERSION = "51"
FREEDESKTOP_VERSION = "26.08"
LOCAL_REMOTE = "openspades-local"

VERBOSE = False
CLEAN = False
DEBUG = False
STEP = 0
STEPS = 6
LOG = Path(
    os.environ.get("XDG_RUNTIME_DIR") or "/dev/shm"
) / "fedora-openspades-build.log"

# Refs flatpak-builder needs, always installed in the system Flatpak
# installation from the system Flathub remote. Never from the user remote.
BUILD_REFS = (
    f"org.freedesktop.Platform//{FREEDESKTOP_VERSION}",
    f"org.freedesktop.Sdk//{FREEDESKTOP_VERSION}",
    f"org.freedesktop.Platform.GL.default//{FREEDESKTOP_VERSION}",
    f"org.gnome.Platform//{RUNTIME_VERSION}",
    f"org.gnome.Sdk//{RUNTIME_VERSION}",
    f"org.freedesktop.Sdk.Extension.rust-stable//{FREEDESKTOP_VERSION}",
)


def say(message: str = "") -> None:
    print(message, file=sys.stderr)


def done_step(message: str) -> None:
    global STEP
    STEP += 1
    if sys.stderr.isatty():
        print("\r\033[K", end="", file=sys.stderr)
        print(
            f"  \033[32m\u2713\033[0m {STEP}/{STEPS}  {message}",
            file=sys.stderr,
        )
    else:
        print(f"  ok  {STEP}/{STEPS}  {message}", file=sys.stderr)


def tail_log(lines: int) -> None:
    try:
        text = LOG.read_text(errors="replace").splitlines()
    except OSError:
        return
    for line in text[-lines:]:
        print(line, file=sys.stderr)


def run_quiet(
    args: list[str], cwd: Path | None = None, env: dict[str, str] | None = None
) -> int:
    """Run a command quietly (append to LOG), or visibly with --verbose."""
    if VERBOSE:
        try:
            return subprocess.run(args, cwd=cwd, env=env).returncode
        except FileNotFoundError:
            say(f"command not found: {args[0]}")
            return 127
    try:
        with LOG.open("a") as log:
            return subprocess.run(
                args, cwd=cwd, env=env, stdout=log, stderr=subprocess.STDOUT
            ).returncode
    except FileNotFoundError:
        say(f"command not found: {args[0]}")
        return 127


def run_or_fail(args: list[str], cwd: Path | None = None) -> None:
    status = run_quiet(args, cwd=cwd)
    if status != 0:
        say(f"command failed: {' '.join(args)}")
        say("last lines of the build log:")
        tail_log(30)
        raise SystemExit(status)


def run_checked(args: list[str], env: dict[str, str] | None = None) -> None:
    """Run a visible command (Flatpak operations) and stop on failure."""
    try:
        status = subprocess.run(args, env=env).returncode
    except FileNotFoundError:
        say(f"command not found: {args[0]}")
        raise SystemExit(127)
    if status != 0:
        raise SystemExit(status)


def which(name: str) -> bool:
    return shutil.which(name) is not None


def system_flatpak_cmd(*args: str) -> list[str]:
    """A flatpak operation on the system installation, with PolicyKit auth.

    No sudo: running flatpak as the normal user makes polkit pop GNOME's
    administrator-password dialog. Inside a build container we run the command
    on the host, where that dialog and the system bus live.
    """
    command = ["flatpak", *args]
    if in_container() and which("flatpak-spawn"):
        return ["flatpak-spawn", "--host", *command]
    return command


def flatpak_remotes(user: bool = True, show_disabled: bool = False) -> list[str]:
    args = ["remotes"]
    if show_disabled:
        args.append("--show-disabled")
    args.append("--user" if user else "--system")
    args.append("--columns=name")
    command = ["flatpak", *args] if user else system_flatpak_cmd(*args)
    try:
        result = subprocess.run(
            command, capture_output=True, text=True, check=False
        )
    except OSError:
        return []
    return result.stdout.splitlines()


def _flatpak_installed(ref: str, scope: str) -> bool:
    args = ["flatpak", "info", scope, ref] if scope else ["flatpak", "info", ref]
    try:
        return subprocess.run(
            args, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, check=False
        ).returncode == 0
    except OSError:
        return False


def install_ref(ref: str) -> None:
    # System Flathub is the only source for build-time refs. A ref left in the
    # user installation by an older build must not stop the system install.
    if _flatpak_installed(ref, "--system"):
        return
    if "flathub" not in flatpak_remotes(user=False):
        say(f"error: the system Flathub remote is not enabled; cannot install {ref}")
        raise SystemExit(1)
    say(f"installing {ref} into the system Flatpak installation...")
    status = run_quiet(
        system_flatpak_cmd("install", "--system", "-y", "flathub", ref)
    )
    if status != 0:
        say(f"error: {ref} could not be installed from the system Flathub remote")
        tail_log(30)
        raise SystemExit(status)
    if _flatpak_installed(ref, "--user"):
        say(
            f"note: {ref} also exists in the user installation; "
            f"remove the old copy with: flatpak uninstall --user {ref}"
        )


def pkg_hint(*packages: str) -> str:
    names = " ".join(packages)
    if which("dnf"):
        return f"sudo dnf install -y {names}"
    if which("apt"):
        return f"sudo apt install -y {names}"
    if which("pacman"):
        return f"sudo pacman -S {names}"
    if which("zypper"):
        return f"sudo zypper install {names}"
    if which("apk"):
        return f"sudo apk add {names}"
    if which("xbps-install"):
        return f"sudo xbps-install -S {names}"
    if which("rpm-ostree"):
        return f"sudo rpm-ostree install {names}  (reboot required)"
    return "install flatpak-builder with your package manager"


def parse_args(argv: list[str]) -> int:
    global VERBOSE, CLEAN, DEBUG
    for arg in argv:
        if arg in ("--verbose", "-v"):
            VERBOSE = True
        elif arg == "--clean":
            CLEAN = True
        elif arg == "--debug":
            DEBUG = True
        elif arg in ("--toolbox", "--distrobox"):
            os.environ["OPENSPADES_BUILD_BACKEND"] = arg[2:]
        elif arg.startswith("--backend="):
            value = arg.split("=", 1)[1].strip().lower()
            if value not in ("toolbox", "distrobox", "native"):
                say(f"unknown backend: {value} (use toolbox, distrobox or native)")
                return 2
            os.environ["OPENSPADES_BUILD_BACKEND"] = value
        elif arg in ("-h", "--help"):
            print(__doc__.strip())
            return 0
        elif arg.startswith("-"):
            say(f"unknown argument: {arg} (see --help)")
            return 2
        else:
            say(f"unexpected argument: {arg} (see --help)")
            return 2
    return -1


BASE_IMAGE = "registry.fedoraproject.org/fedora-toolbox:45"
BUILD_IMAGE = "fedora-openspades-build"


def in_toolbox() -> bool:
    return Path("/run/.toolboxenv").exists()


def in_container() -> bool:
    return (
        in_toolbox()
        or os.environ.get("OPENSPADES_BUILD_CONTAINER") in ("toolbox", "distrobox")
        or Path("/run/.containerenv").exists()
    )


def sudo_cmd() -> list[str]:
    if os.geteuid() == 0 or not which("sudo"):
        return []
    return ["sudo"]


def package_manager() -> list[str] | None:
    if which("dnf"):
        return ["dnf", "install", "-y"]
    if which("apt"):
        return ["apt", "install", "-y"]
    if which("pacman"):
        return ["pacman", "-S", "--noconfirm"]
    if which("zypper"):
        return ["zypper", "install", "-y"]
    if which("apk"):
        return ["apk", "add"]
    if which("xbps-install"):
        return ["xbps-install", "-Sy"]
    return None


def flatpak_builder_install_command() -> tuple[list[str], bool]:
    """Install flatpak-builder on the host; the flag says a reboot is needed."""
    if which("rpm-ostree"):
        # Fedora atomic: packages are layered into the deployment (reboot).
        return [*sudo_cmd(), "rpm-ostree", "install", "flatpak-builder"], True
    manager = package_manager()
    if manager:
        return [*sudo_cmd(), *manager, "flatpak-builder"], False
    return [], False


def distrobox_install_command() -> list[str] | None:
    manager = package_manager()
    if manager:
        return [*sudo_cmd(), *manager, "distrobox", "podman"]
    return None


def prompt_choice(
    title: str, options: list[tuple[str, str]], default: int = 1
) -> int:
    """Print a numbered menu and return the 1-based choice."""
    print()
    print(title)
    for index, (label, detail) in enumerate(options, 1):
        suffix = f"  -- {detail}" if detail else ""
        marker = "  (default)" if index == default else ""
        print(f"  {index}) {label}{suffix}{marker}")
    while True:
        try:
            answer = input(f"Select 1-{len(options)} [{default}]: ").strip()
        except EOFError:
            print()
            return default
        if not answer:
            return default
        if answer.isdigit() and 1 <= int(answer) <= len(options):
            return int(answer)
        print(f"  enter a number from 1 to {len(options)}")


def install_backend() -> str:
    """flatpak-builder and toolbox are missing: offer the two documented ways."""
    native_cmd, reboot = flatpak_builder_install_command()
    distrobox_cmd = distrobox_install_command()

    options: list[tuple[str, str, str | None, list[str] | None, bool]] = []
    # (label, detail, backend, command, needs_reboot)
    if native_cmd:
        detail = shlex.join(native_cmd)
        if reboot:
            detail += "  (reboot required)"
        options.append(("flatpak-builder", detail, "native", native_cmd, reboot))
    if distrobox_cmd:
        options.append(
            ("distrobox", shlex.join(distrobox_cmd), "distrobox", distrobox_cmd, False)
        )
    options.append(("quit", "", None, None, False))

    say("flatpak-builder was not found and toolbox is not installed.")
    if not native_cmd and not distrobox_cmd:
        say("install flatpak-builder with your package manager, or install")
        say("distrobox and put it on PATH, then run build.py again.")
        raise SystemExit(1)
    if not sys.stdin.isatty():
        say("install flatpak-builder with your package manager:")
        if native_cmd:
            say(f"  {shlex.join(native_cmd)}")
        say("or install distrobox and run build.py again:")
        if distrobox_cmd:
            say(f"  {shlex.join(distrobox_cmd)}")
        raise SystemExit(1)

    choice = prompt_choice(
        "Install flatpak-builder natively, or install distrobox and use that?",
        [(label, detail) for label, detail, _backend, _cmd, _reboot in options],
        default=1,
    )
    label, _detail, backend, cmd, reboot = options[choice - 1]
    if backend is None or cmd is None:
        say("aborted.")
        raise SystemExit(1)

    say(f"installing {label} with the system package manager...")
    run_checked(cmd)
    if reboot:
        say(f"{label} was layered into the system; reboot and run build.py again.")
        raise SystemExit(0)
    tool = "flatpak-builder" if backend == "native" else backend
    if not which(tool):
        say(f"error: {tool} is still not on PATH after the install")
        raise SystemExit(1)
    return backend


def build_backend() -> str:
    requested = os.environ.get("OPENSPADES_BUILD_BACKEND", "auto").strip().lower()
    if requested in ("toolbox", "distrobox", "native"):
        return requested

    # A flatpak-builder on the host is the first choice: build natively with it.
    if which("flatpak-builder"):
        return "native"

    # No host flatpak-builder: use a rootless Fedora container, toolbox first.
    if which("toolbox"):
        return "toolbox"
    if which("distrobox"):
        say("note: flatpak-builder is not installed on the host; using distrobox...")
        return "distrobox"

    # Neither flatpak-builder nor toolbox: offer the two ways to get one.
    return install_backend()


def ensure_build_image() -> None:
    """Tag the Fedora 45 base image as fedora-openspades-build for toolbox/distrobox."""
    try:
        exists = subprocess.run(
            ["podman", "image", "exists", BUILD_IMAGE],
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
            check=False,
        ).returncode == 0
    except OSError:
        exists = False
    if exists:
        return
    say(f"preparing the {BUILD_IMAGE} image from {BASE_IMAGE}...")
    status = run_quiet(["podman", "pull", BASE_IMAGE])
    if status != 0:
        say(f"error: could not pull {BASE_IMAGE}")
        raise SystemExit(1)
    status = run_quiet(["podman", "tag", BASE_IMAGE, BUILD_IMAGE])
    if status != 0:
        say(f"error: could not tag the image as {BUILD_IMAGE}")
        raise SystemExit(1)


def ensure_host_system_refs() -> None:
    """Install the runtimes/SDK on the host before entering the container.

    On Silverblue the toolbox sees the host's /var/lib/flatpak but its rootless
    sudo cannot write there; the host can (via polkit), and the refs are then
    visible to the container.
    """
    if not which("flatpak"):
        return
    if "flathub" not in flatpak_remotes(user=False):
        return
    for ref in BUILD_REFS:
        if _flatpak_installed(ref, "--system"):
            continue
        say(f"installing {ref} into the host system Flatpak installation...")
        run_checked(system_flatpak_cmd("install", "--system", "-y", "flathub", ref))


def toolbox_reexec(argv: list[str]) -> None:
    # Native builds stay on the host with its flatpak-builder. Otherwise the
    # build runs inside a rootless container (toolbox or distrobox), both from
    # the same fedora-openspades-build image; build_backend() picks it.
    if in_container():
        return
    backend = build_backend()
    if backend in ("toolbox", "distrobox"):
        # Do this on the host: GNOME's PolicyKit agent shows the password
        # dialog here, and the system refs are shared with the container.
        ensure_flathub_remote()
        ensure_host_system_refs()
    if backend == "toolbox":
        if not which("toolbox"):
            say("error: the toolbox backend was selected but toolbox is not installed")
            say(f"  {pkg_hint('toolbox')}")
            raise SystemExit(1)
        try:
            listing = subprocess.run(
                ["toolbox", "list", "--containers"],
                capture_output=True,
                text=True,
                check=False,
            ).stdout
        except OSError:
            listing = ""
        if not re.search(r"\bfedora-openspades-build\b", listing):
            ensure_build_image()
            say("creating the fedora-openspades-build toolbox...")
            run_checked(
                [
                    "toolbox",
                    "create",
                    "--assumeyes",
                    "--image",
                    BUILD_IMAGE,
                    "fedora-openspades-build",
                ]
            )
        say("re-executing inside the fedora-openspades-build toolbox...")
        script = str(Path(__file__).resolve())
        os.environ["OPENSPADES_BUILD_CONTAINER"] = "toolbox"
        os.execvp(
            "toolbox",
            ["toolbox", "run", "-c", "fedora-openspades-build", "--", "python3", script, *argv],
        )
    if backend == "distrobox":
        if not which("distrobox"):
            say("error: the distrobox backend was selected but distrobox is not installed")
            say("  install it, pass --toolbox, or use OPENSPADES_BUILD_BACKEND=auto")
            raise SystemExit(1)
        try:
            listing = subprocess.run(
                ["distrobox", "list"], capture_output=True, text=True, check=False
            ).stdout
        except OSError:
            listing = ""
        if not re.search(r"\bfedora-openspades-build\b", listing):
            ensure_build_image()
            say(f"creating the fedora-openspades-build distrobox ({BUILD_IMAGE})...")
            args = [
                "distrobox",
                "create",
                "--name",
                "fedora-openspades-build",
                "--image",
                os.environ.get("OPENSPADES_BUILD_IMAGE", BUILD_IMAGE),
                "--yes",
            ]
            status = run_quiet(args)
            if status != 0:
                # The Fedora toolbox image can report an rpm transaction error
                # during its own setup while still creating a usable container.
                exists = False
                for _ in range(10):
                    exists = subprocess.run(
                        ["podman", "container", "exists", "fedora-openspades-build"],
                        stdout=subprocess.DEVNULL,
                        stderr=subprocess.DEVNULL,
                        check=False,
                    ).returncode == 0
                    if exists:
                        break
                    time.sleep(1)
                if not exists:
                    check = subprocess.run(
                        ["distrobox", "list"],
                        capture_output=True,
                        text=True,
                        check=False,
                    ).stdout
                    exists = bool(re.search(r"\bfedora-openspades-build\b", check))
                if not exists:
                    say("error: distrobox could not create fedora-openspades-build")
                    raise SystemExit(1)
                say("warning: distrobox create reported an error; using the existing container")
        say("re-executing inside the fedora-openspades-build distrobox...")
        script = str(Path(__file__).resolve())
        os.environ["OPENSPADES_BUILD_CONTAINER"] = "distrobox"
        os.execvp(
            "distrobox",
            [
                "distrobox",
                "enter",
                "fedora-openspades-build",
                "--",
                "env",
                "OPENSPADES_BUILD_CONTAINER=distrobox",
                "python3",
                script,
                *argv,
            ],
        )
    # native: use the host toolchain; ensure_tools() reports what is missing.


def ensure_tools() -> None:
    if which("flatpak") and which("flatpak-builder"):
        return
    if in_container() and which("sudo") and which("dnf"):
        say("installing flatpak and flatpak-builder in the build container...")
        run_checked(["sudo", "dnf", "install", "-y", "flatpak", "flatpak-builder"])
        return
    if not which("flatpak"):
        say(f"error: flatpak is not installed: {pkg_hint('flatpak', 'flatpak-builder')}")
        raise SystemExit(1)
    say(f"error: flatpak-builder is not installed: {pkg_hint('flatpak-builder')}")
    say("  or install toolbox/distrobox and run build.py to build in a container")
    raise SystemExit(1)


def ensure_cargo() -> None:
    """Make sure the host/container running build.py can call cargo."""
    cargo_bin = Path.home() / ".cargo" / "bin"
    if (cargo_bin / "cargo").is_file():
        parts = os.environ.get("PATH", "").split(":")
        if str(cargo_bin) not in parts:
            os.environ["PATH"] = f"{cargo_bin}:{os.environ.get('PATH', '')}"
    if which("cargo"):
        return
    if in_container() and which("sudo") and which("dnf"):
        say("installing Rust/Cargo in the build container...")
        run_checked(["sudo", "dnf", "install", "-y", "cargo", "rust"])
        if which("cargo"):
            return
    say("error: cargo is not installed")
    say("  install Rust from https://rustup.rs and run build.py again")
    raise SystemExit(1)


def ensure_flathub_remote() -> None:
    """Use only the system Flathub remote; ask GNOME to enable it if disabled.

    There is deliberately no user installation fallback: every runtime/SDK is
    installed from the system remote. If the remote exists but is disabled,
    tell the user and let PolicyKit show GNOME's administrator-password dialog.
    """
    if not which("flatpak"):
        return
    if "flathub" in flatpak_remotes(user=False):
        return
    if "flathub" in flatpak_remotes(user=False, show_disabled=True):
        say("the system Flathub remote is disabled.")
        say("GNOME will ask for your administrator password to enable it.")
        run_checked(
            system_flatpak_cmd("remote-modify", "--system", "--enable", "flathub")
        )
    else:
        say("no system Flathub remote; adding it...")
        say("GNOME will ask for your administrator password to add it.")
        run_checked(
            system_flatpak_cmd(
                "remote-add",
                "--if-not-exists",
                "--system",
                "flathub",
                FLATHUB_REPO,
            )
        )
    if "flathub" not in flatpak_remotes(user=False):
        say("error: the system Flathub remote is still disabled or missing")
        raise SystemExit(1)


def prepare_source() -> None:
    """Stage the Rust workspace and the runtime resources for flatpak-builder.

    `type: dir` copies everything, so `rust/target` (which can be gigabytes)
    must not be part of the source. The staged tree is also what the manifest
    points at, which keeps the manifest independent of the build cache.
    """
    root = Path(__file__).resolve().parent
    stage = root / ".flatpak-src"
    shutil.rmtree(stage, ignore_errors=True)
    stage.mkdir(parents=True)

    def ignore(_dir: str, names: list[str]) -> set[str]:
        skipped = set()
        for name in names:
            if name in ("target", ".git", ".github"):
                skipped.add(name)
        return skipped

    shutil.copytree(root / "rust", stage / "rust", ignore=ignore)
    if (root / ".cargo").is_dir():
        shutil.copytree(root / ".cargo", stage / ".cargo")
    for name in (
        "openspades.desktop",
        "openspades.svg",
        "io.github.nicobm.OpenSpadesRs.appdata.xml",
        "LICENSE",
        "NOTICE",
    ):
        source = root / name
        if source.is_file():
            shutil.copy2(source, stage / name)

    # Make sure the lockfile the manifest asks for exists.
    run_or_fail(
        [
            "cargo",
            "generate-lockfile",
            "--manifest-path",
            str(stage / "rust" / "Cargo.toml"),
        ]
    )
    say(f"staged sources in {stage}")


def build_flatpak() -> None:
    clean = ["--force-clean"]
    if CLEAN:
        clean.append("--disable-cache")
    command = [
        "flatpak-builder",
        *clean,
        "--disable-rofiles-fuse",
        "--ccache",
        f"--repo={Path('repo').resolve()}",
        "build-dir",
        MANIFEST,
    ]

    build_env = dict(os.environ)
    build_env["LC_ALL"] = "C"
    build_env["LANG"] = "C"
    if VERBOSE:
        say("building the Flatpak...")
        run_checked(command, env=build_env)
        return

    say("building the Flatpak (the first build compiles the Rust workspace)...")
    with LOG.open("a") as log:
        process = subprocess.Popen(
            command, stdout=log, stderr=subprocess.STDOUT, env=build_env
        )
        last_module = ""
        if sys.stderr.isatty():
            start = time.monotonic()
            while process.poll() is None:
                module = ""
                last_line = ""
                try:
                    text = LOG.read_text(errors="replace")
                    matches = re.findall(r"Building module ([^ \n]+)", text)
                    if matches:
                        module = matches[-1]
                    lines = [line.strip() for line in text.splitlines() if line.strip()]
                    if lines:
                        last_line = lines[-1]
                except OSError:
                    pass
                if module and module != last_module:
                    last_module = module
                elapsed = int(time.monotonic() - start)
                activity = (
                    f"building {module}" if module else "preparing the Flatpak"
                )
                if not module and last_line:
                    activity = f"{activity}: {last_line[-90:]}"
                print(
                    f"\r\033[K  [{elapsed // 60:02d}:{elapsed % 60:02d}] "
                    f"{activity}",
                    end="",
                    file=sys.stderr,
                    flush=True,
                )
                time.sleep(2)
            print("\r\033[K", end="", file=sys.stderr)
            sys.stderr.flush()
        status = process.wait()
    if status != 0:
        say("build failed; last 40 lines of the build log:")
        tail_log(40)
        raise SystemExit(status)


def install_flatpak() -> None:
    repo_uri = Path("repo").resolve().as_uri()
    run_or_fail(
        [
            "flatpak",
            "remote-add",
            "--user",
            "--if-not-exists",
            "--no-gpg-verify",
            "--no-use-for-deps",
            LOCAL_REMOTE,
            repo_uri,
        ]
    )
    run_quiet(["flatpak", "remote-modify", "--user", "--enable", LOCAL_REMOTE])
    run_or_fail(
        [
            "flatpak",
            "install",
            "--user",
            "--reinstall",
            "--noninteractive",
            "--no-deps",
            LOCAL_REMOTE,
            f"{APP_ID}//stable",
        ]
    )
    if DEBUG:
        run_or_fail(
            [
                "flatpak",
                "install",
                "--user",
                "--reinstall",
                "--noninteractive",
                "--no-deps",
                LOCAL_REMOTE,
                f"{APP_ID}.Debug//stable",
            ]
        )
    # Keep the local remote hidden from `flatpak remotes`; it is only needed
    # while installing. With --show-disabled it is still visible.
    run_quiet(["flatpak", "remote-modify", "--user", "--disable", LOCAL_REMOTE])

    exports = (
        Path(os.environ.get("XDG_DATA_HOME") or (Path.home() / ".local" / "share"))
        / "flatpak"
        / "exports"
    )
    entry = exports / "share" / "applications" / f"{APP_ID}.desktop"
    icon = exports / "share" / "icons" / "hicolor" / "scalable" / "apps" / f"{APP_ID}.svg"
    if entry.is_file() and icon.is_file():
        if which("update-desktop-database"):
            subprocess.run(
                ["update-desktop-database", str(exports / "share" / "applications")],
                stdout=subprocess.DEVNULL,
                stderr=subprocess.DEVNULL,
                check=False,
            )
        if which("gtk-update-icon-cache"):
            subprocess.run(
                ["gtk-update-icon-cache", "-q", "-t", str(exports / "share" / "icons" / "hicolor")],
                stdout=subprocess.DEVNULL,
                stderr=subprocess.DEVNULL,
                check=False,
            )
    else:
        say(f"warning: Flatpak did not export {APP_ID}.desktop / {APP_ID}.svg")


def main(argv: list[str]) -> int:
    global LOG
    parsed = parse_args(argv)
    if parsed >= 0:
        return parsed
    os.chdir(Path(__file__).resolve().parent)
    os.environ["OPENSPADES_VERBOSE"] = "1" if VERBOSE else "0"
    os.environ["GIT_CONFIG_COUNT"] = "1"
    os.environ["GIT_CONFIG_KEY_0"] = "advice.defaultBranchName"
    os.environ["GIT_CONFIG_VALUE_0"] = "false"

    try:
        LOG.write_text("")
    except OSError:
        LOG = Path("/tmp/fedora-openspades-build.log")
        try:
            LOG.write_text("")
        except OSError:
            pass
    atexit.register(lambda: LOG.unlink(missing_ok=True))

    toolbox_reexec(argv)
    ensure_tools()
    ensure_cargo()
    done_step("Flatpak tools ready (flatpak, flatpak-builder, cargo)")

    ensure_flathub_remote()
    done_step("System Flathub remote ready")
    for ref in BUILD_REFS:
        install_ref(ref)
    done_step("GNOME runtime and SDK ready")

    prepare_source()
    done_step("Rust workspace staged")

    build_flatpak()
    done_step("Flatpak built")

    install_flatpak()
    done_step(f"Flatpak installed ({APP_ID})")
    say()
    say("start the game:")
    say(f"  flatpak run {APP_ID}")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
