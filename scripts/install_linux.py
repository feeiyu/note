"""Install Note and its desktop integration for the current Linux user.

Source checkout: python3 scripts/install_linux.py --binary target/release/note
"""

import argparse
import os
from pathlib import Path
import shutil
import subprocess
import tempfile

APP_ID = "com.github.feeiyu.note"


def channel_identity(channel):
    if channel not in ("stable", "preview"):
        raise ValueError(f"Unknown release channel: {channel}")
    preview = channel == "preview"
    return (
        "Note Preview" if preview else "Note",
        APP_ID + ".preview" if preview else APP_ID,
        "note-preview" if preview else "note",
    )


def channel_desktop(template, channel, *, icon, exec_command=None):
    name, app_id, executable = channel_identity(channel)
    # Launchers such as Vicinae need not have indexed a newly installed icon.
    # Icon is a desktop string, not an Exec argument: no quoting or %% escaping.
    replacements = {
        "Name": name, "Exec": f"{exec_command or executable} %F",
        "Icon": str(icon).replace("\\", "\\\\"), "StartupWMClass": app_id,
    }
    lines = template.splitlines()
    for key in ("Exec", "Icon"):
        if sum(line.startswith(key + "=") for line in lines) != 1:
            raise ValueError(f"Desktop template must contain exactly one {key} entry")
    return "\n".join(
        f"{key}={replacements[key]}" if key in replacements else line
        for line in lines
        for key in [line.partition("=")[0]]
    ) + "\n"


def exec_argument(path):
    """Quote one Exec argument, including Desktop Entry's initial unescape pass."""
    value = str(path)
    if any(ord(char) < 32 for char in value):
        raise ValueError("Executable path must not contain control characters")
    value = value.replace("%", "%%")
    value = "".join("\\" + char if char in '\\\"`$' else char for char in value)
    return '"' + value.replace("\\", "\\\\") + '"'


def data_home():
    value = os.environ.get("XDG_DATA_HOME")
    if value and Path(value).is_absolute():
        return Path(value)
    return Path.home() / ".local/share"


def atomic_copy(source, destination, mode):
    destination.parent.mkdir(parents=True, exist_ok=True)
    # Replace rather than truncate: a previous installed Note may still be running.
    with tempfile.NamedTemporaryFile(dir=destination.parent, delete=False) as stream:
        temporary = Path(stream.name)
    try:
        shutil.copyfile(source, temporary)
        temporary.chmod(mode)
        temporary.replace(destination)
    finally:
        temporary.unlink(missing_ok=True)


def install(binary, svg, desktop, destination, refresh=True, channel="stable", notices=None):
    _, app_id, directory = channel_identity(channel)
    binary, svg, desktop = (Path(path).resolve(strict=True) for path in (binary, svg, desktop))
    if notices is not None:
        notices = Path(notices).resolve(strict=True)
    if not binary.is_file() or not os.access(binary, os.X_OK):
        raise ValueError(f"Not an executable file: {binary}")
    destination = Path(destination).resolve()
    executable = destination / directory / "bin" / directory
    launcher = destination / "applications" / f"{app_id}.desktop"
    icon = destination / "icons/hicolor/scalable/apps" / f"{app_id}.svg"
    content = channel_desktop(desktop.read_text(), channel, icon=icon,
                              exec_command=exec_argument(executable))
    # Validate before any installation writes.
    with tempfile.TemporaryDirectory() as directory:
        prepared = Path(directory) / f"{app_id}.desktop"
        prepared.write_text(content)
        validator = shutil.which("desktop-file-validate")
        if validator:
            subprocess.run([validator, str(prepared)], check=True)
        atomic_copy(binary, executable, 0o755)
        atomic_copy(svg, icon, 0o644)
        if notices is not None:
            atomic_copy(notices, executable.parent.parent / "THIRD_PARTY_NOTICES.txt", 0o644)
        # Publish launcher last, after its executable and icon are ready.
        atomic_copy(prepared, launcher, 0o644)
    if refresh:
        for command, arguments in (
            ("update-desktop-database", [str(launcher.parent)]),
            ("gtk-update-icon-cache", ["--force", "--ignore-theme-index",
                                       str(destination / "icons/hicolor")]),
        ):
            tool = shutil.which(command)
            if tool:
                result = subprocess.run([tool, *arguments], check=False)
                if result.returncode:
                    print(f"Warning: {command} exited with {result.returncode}; files are installed.")
    return executable, launcher, icon


def main():
    here = Path(__file__).resolve().parent
    source = here.parent / "crates/ui/assets/app"
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--channel", choices=("stable", "preview"),
                        default="stable", help="Channel used to build the executable")
    parser.add_argument("--binary", type=Path, required=True)
    parser.add_argument("--data-home", type=Path, default=data_home(),
                        help="XDG data root (defaults to XDG_DATA_HOME or ~/.local/share)")
    args = parser.parse_args()
    name, _, _ = channel_identity(args.channel)
    svg = source / "note.svg"
    desktop = source / f"{APP_ID}.desktop"
    notices = here.parent / "THIRD_PARTY_NOTICES.txt"
    for path in install(args.binary, svg, desktop, args.data_home, channel=args.channel, notices=notices):
        print(f"Installed: {path}")
    print(f"Restart {name}, then launch {name} from the application menu. Re-pin any old dock shortcut.")


if __name__ == "__main__":
    main()
