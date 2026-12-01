"""Load app settings from an INI file."""
import configparser

DEFAULTS = {"debug": False, "workers": 2, "name": "app"}


def load(path):
    cp = configparser.ConfigParser()
    cp.read(path)
    s = dict(DEFAULTS)
    if cp.has_section("app"):
        sec = cp["app"]
        if "debug" in sec:
            s["debug"] = bool(sec.get("debug"))
        if "workers" in sec:
            s["workers"] = int(sec.get("workers"))
        if "name" in sec:
            s["name"] = sec.get("name")
    return s
