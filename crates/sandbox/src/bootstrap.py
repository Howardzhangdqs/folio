# Folio Isolated Python Science Sandbox Bootstrapper
# Executed under `python -I` inside Wasmtime WASI p1 with zero host mounts and zero network.

import gc
import io
import json
import os
import sys
import traceback
import types

# 1. Grab the built-in WASI host door BEFORE installing ImportBlocker
from host import tools as _host_tools  # type: ignore

# Clear any environment entries in Python's mapping view as defense-in-depth
os.environ.clear()


def _rpc(tool_name, **kwargs):
    fn = getattr(_host_tools, tool_name, None)
    if fn is None:
        raise RuntimeError(f"folio host RPC `{tool_name}` is not registered")
    return fn(**kwargs)


def _ensure_pandas():
    import pandas as pd
    return pd


def _json_safe(val):
    if val is None or isinstance(val, (bool, int, str)):
        return val
    if isinstance(val, float):
        if val != val or val in (float("inf"), float("-inf")):
            return None
        return val
    if hasattr(val, "item"):
        try:
            return _json_safe(val.item())
        except Exception:
            pass
    if isinstance(val, dict):
        return {str(k): _json_safe(v) for k, v in val.items()}
    if isinstance(val, (list, tuple)):
        return [_json_safe(v) for v in val]
    return str(val)


# 2. Construct the read-only `folio` SDK module inside sys.modules
folio_mod = types.ModuleType("folio")
folio_mod.__doc__ = "Folio controlled financial data & structured emission SDK."


def get_watchlist():
    """Return user's SQLite watchlist tickers and latest quotes as list[dict]."""
    return _rpc("get_watchlist")


def get_quote(symbol):
    """Return real-time quote dict for a single ticker."""
    return _rpc("get_quote", symbol=str(symbol))


def get_quotes(symbols):
    """Batch fetch quote dicts for multiple tickers."""
    return _rpc("get_quotes", symbols=[str(s) for s in symbols])


def _candles_to_df(pd, payload):
    cols = ["date", "open", "high", "low", "close", "volume"]
    if not payload:
        return pd.DataFrame(columns=cols)
    if isinstance(payload, list):
        df = pd.DataFrame(payload)
        if df.empty or "date" not in df.columns:
            return pd.DataFrame(columns=cols)
        df["date"] = pd.to_datetime(df["date"])
        return df
    if isinstance(payload, dict) and payload.get("date"):
        df = pd.DataFrame(payload)
        df["date"] = pd.to_datetime(df["date"])
        return df
    return pd.DataFrame(columns=cols)


def get_candles(symbol, range="1Y", days=None, limit=None, interval=None):
    """Return historical daily OHLCV DataFrame for symbol (1M/3M/6M/1Y/2Y/3Y/5Y or days/limit)."""
    pd = _ensure_pandas()
    kwargs = {"symbol": str(symbol), "range": str(range)}
    eff_days = days if days is not None else limit
    if eff_days is not None:
        kwargs["days"] = int(eff_days)
    if interval is not None:
        kwargs["interval"] = str(interval)
    payload = _rpc("get_candles", **kwargs)
    return _candles_to_df(pd, payload)


def get_candles_batch(symbols, range="1Y", days=None, limit=None, interval=None):
    """Batch fetch historical OHLCV DataFrames for multiple tickers."""
    pd = _ensure_pandas()
    kwargs = {"symbols": [str(s) for s in symbols], "range": str(range)}
    eff_days = days if days is not None else limit
    if eff_days is not None:
        kwargs["days"] = int(eff_days)
    if interval is not None:
        kwargs["interval"] = str(interval)
    batch = _rpc("get_candles_batch", **kwargs)
    out = {}
    for sym, payload in (batch or {}).items():
        if isinstance(payload, dict) and "error" in payload:
            out[sym] = pd.DataFrame(columns=["date", "open", "high", "low", "close", "volume"])
        else:
            out[sym] = _candles_to_df(pd, payload)
    return out


def get_financials(symbol, period="annual", limit=5):
    """Return financial statements dict[str, pd.DataFrame] for symbol."""
    pd = _ensure_pandas()
    raw = _rpc("get_financials", symbol=str(symbol), period=str(period), limit=int(limit))
    out = {}
    for key, rows in (raw or {}).items():
        out[key] = pd.DataFrame(rows) if rows else pd.DataFrame()
    return out


def get_peers(symbol):
    """Return peer comparison DataFrame for symbol."""
    pd = _ensure_pandas()
    rows = _rpc("get_peers", symbol=str(symbol))
    return pd.DataFrame(rows) if rows else pd.DataFrame()


def get_news(symbol, limit=10):
    """Return recent stock news list[dict] for symbol."""
    return _rpc("get_news", symbol=str(symbol), limit=int(limit))


def read_artifact(artifact_id):
    """Read an existing workspace artifact dict (content_json + markdown_body)."""
    return _rpc("read_artifact", artifact_id=str(artifact_id))


def list_workspace_files():
    """List user-imported local research files registered in the workspace."""
    return _rpc("list_workspace_files")


def read_workspace_file(file_id_or_name, as_json=False):
    """Read a user-imported workspace file by id or exact file name."""
    return _rpc(
        "read_workspace_file",
        file_id=str(file_id_or_name),
        as_json=bool(as_json),
    )


def load_artifact_tables(artifact_id):
    """Load `content_json.tables` from a prior QuantAnalysis artifact as dict[str, pd.DataFrame]."""
    pd = _ensure_pandas()
    art = read_artifact(artifact_id)
    content = (art or {}).get("content_json") or {}
    out = {}
    for tbl in content.get("tables") or []:
        if not isinstance(tbl, dict):
            continue
        title = str(tbl.get("title") or f"table_{len(out) + 1}")
        cols = [str(c) for c in (tbl.get("columns") or [])]
        rows = tbl.get("rows") or []
        out[title] = pd.DataFrame(rows, columns=cols if cols else None)
    return out


def load_artifact_series(artifact_id):
    """Load `content_json.series` from a prior QuantAnalysis artifact as dict[str, pd.DataFrame]."""
    pd = _ensure_pandas()
    art = read_artifact(artifact_id)
    content = (art or {}).get("content_json") or {}
    out = {}
    for item in content.get("series") or []:
        if not isinstance(item, dict):
            continue
        title = str(item.get("title") or f"series_{len(out) + 1}")
        labels = [str(x) for x in (item.get("x_labels") or [])]
        series_map = item.get("series") or {}
        data = {"label": labels} if labels else {}
        for sname, vals in series_map.items():
            data[str(sname)] = list(vals or [])
        out[title] = pd.DataFrame(data)
    return out


_USER_RESERVED_KEYS = frozenset({"__name__", "__package__", "__builtins__", "__doc__", "folio"})
_CLOSE_REQUESTED = False
_USER_GLOBALS = {}


def _inspect_user_vars():
    items = []
    for name, val in list(_USER_GLOBALS.items()):
        if name.startswith("_") or name in _USER_RESERVED_KEYS:
            continue
        if isinstance(val, types.ModuleType) or callable(val):
            continue
        tname = type(val).__name__
        shape = None
        columns = []
        approx_bytes = None
        try:
            mod_name = getattr(type(val), "__module__", "")
            if mod_name.startswith("pandas") and tname == "DataFrame":
                r, c = val.shape
                shape = f"{r}x{c}"
                columns = [str(col) for col in list(val.columns)[:12]]
                try:
                    approx_bytes = int(val.memory_usage(deep=False).sum())
                except Exception:
                    pass
            elif mod_name.startswith("pandas") and tname == "Series":
                shape = f"len={len(val)}"
                try:
                    approx_bytes = int(val.memory_usage(deep=False))
                except Exception:
                    pass
            elif mod_name.startswith("numpy") and tname == "ndarray":
                tname = f"ndarray[{val.dtype}]"
                shape = "x".join(str(d) for d in val.shape)
                approx_bytes = int(val.nbytes)
            elif isinstance(val, (list, tuple, dict, set, frozenset)):
                shape = f"len={len(val)}"
                try:
                    approx_bytes = int(sys.getsizeof(val))
                except Exception:
                    pass
            elif isinstance(val, (str, bytes)):
                shape = f"len={len(val)}"
                approx_bytes = int(len(val))
            elif isinstance(val, (int, float, bool)):
                approx_bytes = int(sys.getsizeof(val))
        except Exception:
            pass

        items.append({
            "name": str(name),
            "type_name": str(tname),
            "shape": shape,
            "columns": columns,
            "approx_bytes": approx_bytes,
        })
    items.sort(key=lambda x: x["name"])
    return items


def vars_info():
    """Inspect persistent user variables currently stored in kernel memory."""
    return _inspect_user_vars()


def release(*names):
    """Delete specified variable names from persistent kernel memory and run gc.collect()."""
    removed = []
    for name in names:
        key = str(name)
        if key in _USER_GLOBALS and key not in _USER_RESERVED_KEYS:
            del _USER_GLOBALS[key]
            removed.append(key)
    gc.collect()
    return removed


def clear():
    """Clear all user variables in persistent kernel memory while keeping the kernel alive."""
    to_del = [
        k for k in list(_USER_GLOBALS.keys())
        if k not in _USER_RESERVED_KEYS
    ]
    for k in to_del:
        del _USER_GLOBALS[k]
    gc.collect()
    return len(to_del)


def close():
    """Clear user variables and mark this persistent kernel to terminate after the current cell."""
    global _CLOSE_REQUESTED
    cleared = clear()
    _CLOSE_REQUESTED = True
    return {"closed": True, "cleared": cleared}


def emit_metrics(title, data):
    """Emit structured KPI metrics dictionary back to host."""
    clean = {str(k): _json_safe(v) for k, v in dict(data).items()}
    return _rpc("emit_metrics", title=str(title), data=clean)


def emit_table(title, df_or_rows):
    """Emit pandas.DataFrame or list[dict] back to host."""
    if hasattr(df_or_rows, "columns") and hasattr(df_or_rows, "values"):
        cols = [str(c) for c in df_or_rows.columns.tolist()]
        rows = [[_json_safe(cell) for cell in row] for row in df_or_rows.values.tolist()]
    elif isinstance(df_or_rows, (list, tuple)):
        items = list(df_or_rows)
        if not items:
            cols, rows = [], []
        elif isinstance(items[0], dict):
            cols = [str(k) for k in items[0].keys()]
            rows = [[_json_safe(item.get(c)) for c in cols] for item in items]
        else:
            cols = [f"col_{i}" for i in range(len(items[0]))]
            rows = [[_json_safe(c) for c in row] for row in items]
    else:
        raise TypeError("emit_table expects a pandas.DataFrame or list of dicts/rows")
    return _rpc("emit_table", title=str(title), columns=cols, rows=rows)


def emit_series(title, x_labels, series):
    """Emit time-series / distribution curves dict[str, list[float]] back to host."""
    labels = [str(x) for x in list(x_labels)]
    clean_series = {}
    for name, vals in dict(series).items():
        clean_series[str(name)] = [
            0.0 if _json_safe(v) is None else float(v) for v in list(vals)
        ]
    return _rpc("emit_series", title=str(title), x_labels=labels, series=clean_series)


folio_mod.get_watchlist = get_watchlist
folio_mod.get_quote = get_quote
folio_mod.get_quotes = get_quotes
folio_mod.get_candles = get_candles
folio_mod.get_candles_batch = get_candles_batch
folio_mod.get_financials = get_financials
folio_mod.get_peers = get_peers
folio_mod.get_news = get_news
folio_mod.read_artifact = read_artifact
folio_mod.list_workspace_files = list_workspace_files
folio_mod.read_workspace_file = read_workspace_file
folio_mod.load_artifact_tables = load_artifact_tables
folio_mod.load_artifact_series = load_artifact_series
folio_mod.vars = vars_info
folio_mod.release = release
folio_mod.clear = clear
folio_mod.close = close
folio_mod.emit_metrics = emit_metrics
folio_mod.emit_table = emit_table
folio_mod.emit_series = emit_series
sys.modules["folio"] = folio_mod

# 3. Fetch the initial boot mode/script BEFORE locking meta_path/blocking raw host module
_SCRIPT_PAYLOAD = _rpc("get_script")
_BOOT_MODE = str(_SCRIPT_PAYLOAD.get("mode") or "oneshot")
_USER_CODE = _SCRIPT_PAYLOAD.get("code") or ""

# 4. Install strict ImportBlocker (Deny network/pkg/process/GUI libs + lock direct host)
_FORBIDDEN_ROOTS = frozenset({
    "socket", "_socket", "ssl", "_ssl", "http", "ftplib", "poplib",
    "imaplib", "smtplib", "nntplib", "telnetlib", "socketserver", "xmlrpc",
    "asyncio", "_asyncio",
    "pip", "ensurepip", "setuptools", "wheel", "venv", "pkg_resources", "distutils",
    "matplotlib", "mpl_toolkits", "seaborn", "plotly", "bokeh", "altair",
    "tkinter", "_tkinter", "idlelib", "turtle", "webbrowser", "antigravity",
    "host", "sqlite3", "_sqlite3", "dbm", "pty", "tty", "termios",
    "syslog", "pwd", "grp",
})

# scipy/pandas/joblib top-level helpers reference these modules for exceptions, URL parsing,
# or fallback paths, though WASI has no fork/exec/dlopen/network. Allow ONLY when imported
# directly inside trusted scientific package files, and unconditionally block user scripts.
_CONDITIONAL_SCI_DEPS = frozenset({
    "subprocess", "_posixsubprocess", "multiprocessing", "_multiprocessing",
    "concurrent", "ctypes", "_ctypes", "cffi", "signal", "msvcrt",
    "select", "selectors", "fcntl", "urllib",
})

_TRUSTED_SCI_PREFIXES = tuple(
    f"/usr/local/lib/python315.zip/{pkg}/"
    for pkg in (
        "numpy", "pandas", "scipy", "statsmodels", "sklearn",
        "patsy", "joblib", "formulaic", "dateutil", "xarray",
    )
)


def _is_trusted_sci_internal_import():
    try:
        frame = sys._getframe(2)
    except Exception:
        return False
    while frame is not None:
        fn = frame.f_code.co_filename
        if fn == "<folio_analysis>":
            return False
        if fn.startswith(_TRUSTED_SCI_PREFIXES):
            return True
        frame = frame.f_back
    return False

_ALLOWED_ROOTS = frozenset({
    "folio",
    # Scientific stack
    "numpy", "pandas", "scipy", "statsmodels", "sklearn", "patsy",
    "formulaic", "interface_meta", "wrapt", "cloudpickle", "narwhals",
    "sympy", "mpmath", "xarray", "networkx", "more_itertools", "toolz", "tlz",
    "dateutil", "pytz", "tzdata", "zoneinfo", "_zoneinfo", "joblib",
    "threadpoolctl", "packaging", "six", "cython_runtime",
    "typing_extensions", "typing_inspection", "annotationlib", "yaml", "orjson", "regex",
    "pydantic", "pydantic_core", "annotated_types", "tabulate",
    # Math & safe standard library + CPython/NumPy/SciPy/Pandas import dependencies
    "math", "cmath", "statistics", "decimal", "_decimal", "fractions", "random", "_random",
    "datetime", "_datetime", "_pydatetime", "time", "calendar", "json", "_json", "csv", "_csv",
    "collections", "_collections", "_collections_abc", "itertools", "functools", "_functools",
    "operator", "_operator", "re", "_sre", "sre_compile", "sre_parse", "sre_constants",
    "io", "_io", "_pyio", "typing", "dataclasses", "copy", "copyreg", "numbers", "bisect", "_bisect",
    "heapq", "_heapq", "array", "struct", "_struct", "abc", "_abc", "enum", "warnings",
    "contextlib", "contextvars", "_contextvars", "types", "sys", "builtins", "string", "_string",
    "textwrap", "unicodedata", "codecs", "encodings", "locale", "_locale", "errno", "stat", "_stat",
    "posix", "posixpath", "genericpath", "ntpath", "os", "inspect", "platform", "pickle", "_pickle",
    "hashlib", "_hashlib", "hmac", "secrets", "zlib", "gzip", "bz2", "_bz2", "lzma", "_lzma",
    "compression", "mmap", "logging", "threading", "_thread", "_threading_local", "queue",
    "weakref", "_weakref", "gc", "atexit", "traceback", "linecache", "tokenize", "token",
    "pydoc", "pydoc_data", "keyword", "ast", "_ast", "dis", "opcode",
    "code", "codeop", "compileall", "symtable", "reprlib", "pprint", "difflib", "uuid", "tomllib",
    "base64", "binascii", "quopri", "fnmatch", "shlex", "gettext", "mimetypes", "html", "xml",
    "email", "configparser", "colorsys", "ipaddress", "pkgutil", "plistlib",
    "__future__", "glob", "pathlib", "shutil", "tempfile", "tarfile", "zipfile",
    "argparse", "optparse", "getopt", "fileinput", "doctest", "unittest", "importlib",
    "_frozen_importlib", "_frozen_importlib_external", "sysconfig",
    "_sysconfigdata__wasi_wasm32-wasi", "_imp", "marshal", "_warnings",
    "_codecs", "_weakrefset", "zipimport", "_compression", "_compat_pickle",
})


class _FolioImportBlocker:
    def find_spec(self, fullname, path=None, target=None):
        root = fullname.split(".", 1)[0]
        if root in _FORBIDDEN_ROOTS:
            raise ModuleNotFoundError(
                f"Module `{fullname}` is blocked by Folio sandbox security policy.",
                name=fullname,
            )
        if root in _CONDITIONAL_SCI_DEPS:
            if not _is_trusted_sci_internal_import():
                raise ModuleNotFoundError(
                    f"Module `{fullname}` is blocked by Folio sandbox security policy.",
                    name=fullname,
                )
            return None
        if root not in _ALLOWED_ROOTS and not root.startswith("_"):
            raise ModuleNotFoundError(
                f"Module `{fullname}` is not in the Folio scientific Python allowlist.",
                name=fullname,
            )
        return None


# Remove cached `host` references from sys.modules so user code cannot `import host`
for _k in [k for k in list(sys.modules.keys()) if k == "host" or k.startswith("host.")]:
    del sys.modules[_k]

sys.meta_path.insert(0, _FolioImportBlocker())

_USER_GLOBALS.clear()
_USER_GLOBALS.update({
    "__name__": "__main__",
    "__package__": None,
    "folio": folio_mod,
})

if _BOOT_MODE == "persistent":
    _ORIG_STDOUT = sys.stdout
    _ORIG_STDERR = sys.stderr
    while True:
        _next = _rpc("next_cell")
        _action = str((_next or {}).get("action") or "shutdown")
        if _action != "exec":
            break

        _cell_code = str((_next or {}).get("code") or "")
        _CLOSE_REQUESTED = False
        _out_buf = io.StringIO()
        _err_buf = io.StringIO()
        _ok = True
        _err_msg = ""

        sys.stdout = _out_buf
        sys.stderr = _err_buf
        try:
            _compiled = compile(_cell_code, "<folio_analysis>", "exec")
            exec(_compiled, _USER_GLOBALS, _USER_GLOBALS)
        except SystemExit as _se:
            _code_val = _se.code
            if _code_val not in (None, 0):
                _ok = False
                _err_msg = f"SystemExit({_code_val})"
                _err_buf.write(f"SystemExit: {_code_val}\n")
        except BaseException as _exc:
            _ok = False
            _err_msg = f"{type(_exc).__name__}: {_exc}"
            traceback.print_exc(file=_err_buf)
        finally:
            sys.stdout = _ORIG_STDOUT
            sys.stderr = _ORIG_STDERR

        _vars_snapshot = [] if _CLOSE_REQUESTED else _inspect_user_vars()
        _rpc(
            "cell_done",
            ok=_ok,
            stdout=_out_buf.getvalue(),
            stderr=_err_buf.getvalue(),
            error_message=_err_msg,
            closed=bool(_CLOSE_REQUESTED),
            variables=_vars_snapshot,
        )
        if _CLOSE_REQUESTED:
            break
else:
    try:
        _compiled = compile(_USER_CODE, "<folio_analysis>", "exec")
        exec(_compiled, _USER_GLOBALS, _USER_GLOBALS)
    except SystemExit:
        raise
    except BaseException:
        traceback.print_exc(file=sys.stderr)
        sys.exit(1)
