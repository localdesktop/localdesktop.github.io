"""Settings storage for the tweak tool. No Qt in here, so it can move to Qt 6 or a CLI unchanged.

Two places hold settings:
  * /etc/androlomiri/androlomiri.toml: the `[session]` section the Android app reads at launch
    (sound, gpu, mode). Changes apply the next time the session starts.
  * GSettings: Lomiri's own options, edited through the `gsettings` command.
"""

import ast
import re
import subprocess
from pathlib import Path

CONFIG_FILE = Path("/etc/androlomiri/androlomiri.toml")
SESSION_KEYS = {"sound": bool, "gpu": bool, "mode": str, "grid_unit": int}
WALLPAPER_DIR = Path("/usr/share/backgrounds")
MODES = ("auto", "phone", "tablet", "desktop")


def _toml_value(value):
    if isinstance(value, bool):
        return "true" if value else "false"
    if isinstance(value, int):
        return str(value)
    return '"%s"' % str(value).replace("\\", "\\\\").replace('"', '\\"')


def read_session(path=CONFIG_FILE):
    """The `[session]` settings, with the app's defaults for anything not set.

    `grid_unit` is Lomiri's grid unit in pixels; 0 means "derive it from the screen density".
    """
    settings = {"sound": True, "gpu": True, "mode": "auto", "grid_unit": 0}
    try:
        text = path.read_text()
    except OSError:
        return settings
    in_session = False
    for line in text.splitlines():
        line = line.strip()
        if line.startswith("["):
            in_session = line == "[session]"
        elif in_session and "=" in line and not line.startswith("#"):
            key, _, value = line.partition("=")
            key, value = key.strip(), value.strip()
            if key in SESSION_KEYS:
                kind = SESSION_KEYS[key]
                if kind is bool:
                    settings[key] = value == "true"
                elif kind is int:
                    settings[key] = int(value) if value.isdigit() else 0
                else:
                    settings[key] = value.strip('"')
    return settings


def write_session(key, value, path=CONFIG_FILE):
    """Set one `[session]` key, keeping everything else in the file as it is."""
    if key not in SESSION_KEYS:
        raise KeyError(key)
    path.parent.mkdir(parents=True, exist_ok=True)
    lines = path.read_text().splitlines() if path.exists() else []
    entry = "%s = %s" % (key, _toml_value(value))

    start = next((i for i, line in enumerate(lines) if line.strip() == "[session]"), None)
    if start is None:
        lines += ([""] if lines else []) + ["[session]", entry]
    else:
        end = next((i for i in range(start + 1, len(lines)) if lines[i].strip().startswith("[")), len(lines))
        existing = [i for i in range(start + 1, end) if re.match(r"\s*%s\s*=" % key, lines[i])]
        if existing:
            lines[existing[0]] = entry
        else:
            lines.insert(end if end == len(lines) else start + 1, entry)
    path.write_text("\n".join(lines) + "\n")


def _gsettings(*arguments):
    """Output of a `gsettings` command, or None if it failed (an unknown schema or key, say)."""
    try:
        result = subprocess.run(["gsettings", *arguments], capture_output=True, text=True)
    except OSError:
        return None
    return result.stdout if result.returncode == 0 else None


def parse_value(raw):
    """A value as `gsettings` prints it (GVariant text) to bool, int, float, str or list."""
    raw = raw.strip()
    if raw in ("true", "false"):
        return raw == "true"
    if raw.startswith("@"):  # an empty array carries its type: `@as []`
        raw = raw.split(" ", 1)[1]
    else:
        raw = re.sub(r"^(byte|u?int(16|32|64)|double) ", "", raw)
    return ast.literal_eval(raw)


def _quote(value):
    return "'%s'" % str(value).replace("\\", "\\\\").replace("'", "\\'")


def format_value(kind, value, whole=False):
    """The GVariant text for a value coming from a row of the given `catalog` kind."""
    if kind == "bool":
        return "true" if value else "false"
    if kind == "number":
        return str(int(round(float(value)))) if whole else str(round(float(value), 2))
    if kind == "list":
        items = [item.strip() for item in str(value).split(",") if item.strip()]
        return "[%s]" % ", ".join(map(_quote, items)) if items else "@as []"
    return _quote(value)


def read_schema(schema):
    """{key: value} of one schema; empty if it is not installed."""
    values = {}
    for line in (_gsettings("list-recursively", schema) or "").splitlines():
        parts = line.split(" ", 2)
        if len(parts) == 3 and parts[0] == schema:
            try:
                values[parts[1]] = parse_value(parts[2])
            except (ValueError, SyntaxError):
                continue
    return values


def gsettings_set(schema, key, value):
    return _gsettings("set", schema, key, value) is not None


def gsettings_reset(schema, key):
    return _gsettings("reset", schema, key) is not None


def wallpapers(root=WALLPAPER_DIR):
    """The installed pictures, as (uri, name)."""
    found = sorted(p for p in root.rglob("*") if p.suffix.lower() in (".jpg", ".jpeg", ".png", ".svg"))
    return [(p.as_uri(), p.stem.replace("_", " ").replace("-", " ")) for p in found]


def page_rows(page, read=read_schema):
    """A catalog page's rows with their current values, minus what this system does not have."""
    schemas = {}
    rows, heading = [], None
    for row in page["rows"]:
        if row["kind"] == "section":
            heading = row
            continue
        values = schemas.setdefault(row["schema"], None)
        if values is None:
            values = schemas[row["schema"]] = read(row["schema"])
        if row["key"] not in values:
            continue
        row = dict(row, value=values[row["key"]])
        if row["kind"] == "list":
            row["value"] = ", ".join(row["value"])
        if row.get("source") == "wallpapers":
            pictures = wallpapers()
            if not pictures:
                continue
            row["values"] = [uri for uri, _ in pictures]
            row["labels"] = [name for _, name in pictures]
        if heading:
            rows.append(heading)
            heading = None
        rows.append(row)
    return rows


def set_setting(row, value):
    """Write a new value for one row. False if gsettings refused it."""
    whole = row["kind"] == "number" and isinstance(row.get("step"), int)
    return gsettings_set(row["schema"], row["key"], format_value(row["kind"], value, whole))


def reset_page(page):
    for row in page["rows"]:
        if row["kind"] == "section":
            continue
        if "reset_to" in row:
            gsettings_set(row["schema"], row["key"], row["reset_to"])
        else:
            gsettings_reset(row["schema"], row["key"])
