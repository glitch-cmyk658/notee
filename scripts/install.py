"""Linux source and binary installer. All managed paths are relative to one prefix."""
import argparse
import fcntl
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile

try:
    import tomllib
except ModuleNotFoundError:  # Python < 3.11
    tomllib = None

ROOT = Path(__file__).resolve().parents[1]
BIN = "bin/notee"
DESKTOP = "share/applications/notee.desktop"
ICON = "share/icons/hicolor/scalable/apps/notee.svg"
UNIT = "share/systemd/user/notee-daemon.service"
PLUGIN = "share/nvim/site/pack/notee/start/notee/lua/notee/"
MANIFEST = "share/notee/install.json"

_LANGUAGE = "en"


def tr(zh, en):
    return zh if _LANGUAGE == "zh-CN" else en


def preference(argv):
    """Read --lang before argparse builds localized help text."""
    args = list(argv)
    for index, arg in enumerate(args):
        if arg == "--":
            break
        if arg == "--lang" and index + 1 < len(args):
            return args[index + 1]
        if arg.startswith("--lang="):
            return arg.split("=", 1)[1]
    return None


def locale_language():
    for key in ("LC_ALL", "LC_MESSAGES", "LANG"):
        value = os.environ.get(key, "")
        if value:
            code = re.split(r"[_.@-]", value, maxsplit=1)[0]
            return "zh-CN" if code.lower() == "zh" else "en"
    return "en"


def settings_language():
    base = Path(os.environ.get("XDG_CONFIG_HOME") or (Path.home() / ".config"))
    path = base / "notee" / "settings.toml"
    try:
        text = path.read_text(encoding="utf-8")
    except (OSError, UnicodeError):
        return None
    if tomllib is not None:
        try:
            data = tomllib.loads(text)
        except ValueError:
            return None
        value = data.get("language") if isinstance(data, dict) else None
        return value if value in ("zh-CN", "en") else None
    # Python 3.9/3.10 fallback: only top-level keys precede the first table.
    top = text.split("\n[", 1)[0]
    match = re.search(r'(?m)^\s*language\s*=\s*["\'](zh-CN|en|auto)["\']', top)
    return match.group(1) if match and match.group(1) != "auto" else None


def resolve_language(value):
    if value == "zh-CN":
        return "zh-CN"
    if value == "en":
        return "en"
    if value == "auto":
        return locale_language()
    return settings_language() or locale_language()


# argparse uses gettext even for generated headings and errors. Translate
# its templates before interpolation so paths and user arguments stay intact.
ARGPARSE_ZH = {
    "usage: ": "用法：",
    "options": "选项",
    "optional arguments": "可选参数",
    "show this help message and exit": "显示此帮助并退出",
    "argument %(argument_name)s: %(message)s": "参数 %(argument_name)s：%(message)s",
    "unrecognized arguments: %s": "无法识别的参数：%s",
    "expected one argument": "需要一个参数",
    "ignored explicit argument %r": "不接受参数值 %r",
    "invalid choice: %(value)r (choose from %(choices)s)": "无效选项 %(value)r（可选值：%(choices)s）",
}


class Parser(argparse.ArgumentParser):
    def error(self, message):
        sys.exit(f"install: {message}")


def options(argv):
    global _LANGUAGE
    _LANGUAGE = resolve_language(preference(argv))
    gettext = argparse._
    try:
        argparse._ = lambda text: tr(ARGPARSE_ZH.get(text, text), text)
        return parse_options(argv)
    finally:
        argparse._ = gettext


def parse_options(argv):
    global _LANGUAGE
    parser = Parser(
        allow_abbrev=False,
        prog="./install.sh",
        description=tr(
            "安装 NoteE（默认用户级，含桌面入口）",
            "Install NoteE (user-level by default, with a desktop entry)",
        ),
    )
    parser.add_argument(
        "--lang",
        choices=("auto", "zh-CN", "en"),
        help=tr(
            "默认读取全局配置，再看系统语言。auto 跳过配置",
            "Use global settings, then the system locale. auto skips settings.",
        ),
    )
    parser.add_argument(
        "--system",
        action="store_true",
        help=tr(
            "安装到 /usr/local，写入时使用 sudo",
            "Install under /usr/local; use sudo for writes",
        ),
    )
    parser.add_argument(
        "--nvim",
        action="store_true",
        help=tr("安装 Neovim 原生包", "Install the native Neovim package"),
    )
    parser.add_argument(
        "--daemon",
        action="store_true",
        help=tr("安装 systemd 用户服务，不启用", "Install the systemd user service without enabling it"),
    )
    parser.add_argument(
        "--all",
        action="store_true",
        help=tr("包含 nvim 和 daemon", "Include the nvim plugin and daemon service"),
    )
    parser.add_argument(
        "--binary",
        type=Path,
        help=tr("使用已有二进制，跳过 Cargo 构建", "Use an existing binary and skip the Cargo build"),
    )
    parser.add_argument(
        "--uninstall",
        action="store_true",
        help=tr("移除本脚本安装的文件", "Remove files installed by this script"),
    )
    parser.add_argument(
        "--dry-run",
        action="store_true",
        help=tr(
            "预览，不构建、不提权、不写入",
            "Preview only: do not build, elevate, or write",
        ),
    )
    args = parser.parse_args(argv)
    _LANGUAGE = resolve_language(args.lang)
    args.resolved_lang = _LANGUAGE
    if args.uninstall and (args.nvim or args.daemon or args.all or args.binary):
        parser.error(
            tr(
                "--uninstall 不能与安装组件或 --binary 合用",
                "--uninstall cannot be combined with install components or --binary",
            )
        )
    return args


def digest(data):
    return hashlib.sha256(data).hexdigest()


def read_file(path):
    if path.is_symlink() or (path.exists() and not path.is_file()):
        raise ValueError(
            tr(
                f"拒绝操作软链接或非常规文件 {path}",
                f"Refusing to operate on a symlink or non-regular file: {path}",
            )
        )
    try:
        return path.read_bytes()
    except FileNotFoundError:
        return None


def destination(prefix, name):
    # Even an in-prefix symlink can redirect uninstall into another plugin copy.
    path = prefix
    for part in Path(name).parts[:-1]:
        path = path / part
        if path.is_symlink() or (path.exists() and not path.is_dir()):
            raise ValueError(
                tr(
                    f"拒绝经过软链接或非目录 {path}",
                    f"Refusing to traverse a symlink or non-directory: {path}",
                )
            )
    return prefix / name


def components(args, base, previous):
    exe = str(base / BIN)
    if any(c in exe for c in '\n\r\t\\"\x00'):
        raise ValueError(
            tr("安装路径包含不支持的特殊字符", "Install path contains unsupported characters")
        )
    quoted = re.sub(r'([$\x60])', r'\\\\\1', exe.replace('%', '%%'))
    files = {
        BIN: None,
        ICON: (ROOT / "packaging/notee.svg").read_bytes(),
        DESKTOP: f"""[Desktop Entry]
Type=Application
Name=NoteE
Comment=Local Markdown notebook
Comment[zh_CN]=本地 Markdown 笔记工作台
Exec="{quoted}" tui
Terminal=true
Icon=notee
Categories=Office;
""".encode(),
    }
    if args.all or args.daemon or UNIT in previous:
        unit = (ROOT / "packaging/notee-daemon.service").read_text()
        command = exe.replace('%', '%%').replace('$', '$$')
        files[UNIT] = unit.replace('ExecStart=/path/to/notee ', f'ExecStart="{command}" ').encode()
    if args.all or args.nvim or any(k.startswith(PLUGIN) for k in previous):
        source = ROOT / "nvim/lua/notee"
        for path in sorted(source.rglob("*.lua")):
            files[PLUGIN + str(path.relative_to(source))] = path.read_bytes()
        if PLUGIN + "init.lua" not in files:
            raise ValueError(tr("缺少 nvim 插件源码", "Missing nvim plugin sources"))
    return files


def replace(path, data, mode):
    if data is None:
        path.unlink(missing_ok=True)
        return
    path.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.NamedTemporaryFile(dir=path.parent, delete=False) as temp:
        try:
            temp.write(data)
            temp.flush()
            os.fchmod(temp.fileno(), mode)
            os.replace(temp.name, path)
        finally:
            Path(temp.name).unlink(missing_ok=True)


def apply(args, prefix, base):
    manifest = destination(prefix, MANIFEST)
    raw = read_file(manifest)
    previous = json.loads(raw) if raw is not None else {}
    if not isinstance(previous, dict) or (raw is not None and BIN not in previous):
        raise ValueError(
            tr(f"安装清单损坏 {manifest}", f"Install manifest is corrupt: {manifest}")
        )
    for name in previous:
        if name not in (BIN, ICON, DESKTOP, UNIT) and not (
            name.startswith(PLUGIN) and name.endswith(".lua") and ".." not in Path(name).parts
        ):
            raise ValueError(tr(f"清单路径无效 {name}", f"Invalid manifest path: {name}"))
    if args.uninstall and raw is None:
        print(
            tr(
                f"没有安装清单，未删除任何文件 {manifest}",
                f"No install manifest; no files removed: {manifest}",
            )
        )
        return
    files = {} if args.uninstall else components(args, base, previous)
    names = sorted(set(previous) | set(files))
    backups = {}
    for name in names + [MANIFEST]:
        path = destination(prefix, name)
        data = read_file(path)
        if name != MANIFEST and data is not None and previous.get(name) != digest(data):
            raise ValueError(
                tr(
                    f"已有外部文件或本地修改，请先备份并移走 {path}",
                    f"Existing external file or local modification; back it up and move it aside first: {path}",
                )
            )
        backups[name] = (data, path.stat().st_mode & 0o777 if data is not None else 0)
        action = tr("安装", "Install") if name in files or (name == MANIFEST and files) else tr("移除", "Remove")
        print(action, path)
    if args.dry_run:
        return
    if files:
        files[BIN] = args.binary.read_bytes()
        files[MANIFEST] = json.dumps({k: digest(v) for k, v in files.items()}, indent=2).encode()
    written = []
    try:
        for name, (old, mode) in backups.items():
            new = files.get(name)
            desired = 0o755 if name == BIN else 0o644
            if old == new and (old is None or mode == desired):
                continue
            replace(prefix / name, new, desired)
            written.append(name)
    except BaseException:
        for name in reversed(written):
            replace(prefix / name, *backups[name])
        raise
    if UNIT in names:
        print(
            tr(
                "用户服务未自动启停。请在对应用户会话运行 systemctl --user daemon-reload",
                "The user service was not started or stopped automatically. Run "
                "`systemctl --user daemon-reload` in the corresponding user session.",
            )
        )
    if files:
        print(tr(f"启动 {prefix / BIN} tui", f"Start the TUI with: {prefix / BIN} tui"))


def main():
    args = options(sys.argv[1:])
    base = Path("/usr/local") if args.system else Path.home() / ".local"
    stage = os.environ.get("DESTDIR")
    if stage and not Path(stage).is_absolute():
        raise ValueError(tr("DESTDIR 必须是绝对路径", "DESTDIR must be an absolute path"))
    prefix = (Path(stage) / base.relative_to("/") if stage else base).resolve()
    if stage and not prefix.is_relative_to(Path(stage).resolve()):
        raise ValueError(tr("安装目录越出 DESTDIR", "Install prefix escapes DESTDIR"))
    if not args.dry_run and not args.uninstall:
        # A development symlink can point directly into the Cargo build tree.
        read_file(destination(prefix, BIN))
        if not args.binary and not (ROOT / "Cargo.toml").exists():
            args.binary = ROOT / BIN
        if not args.binary:
            if os.geteuid() == 0:
                raise ValueError(
                    tr(
                        "请用普通用户构建，或用 --binary 指定编译好的文件",
                        "Build as a normal user, or pass --binary with a compiled file",
                    )
                )
            target = Path(os.environ.get("CARGO_TARGET_DIR", ROOT / "target")).resolve()
            subprocess.run(["cargo", "build", "--locked", "--release", "-p", "notee",
                            "--target-dir", target], cwd=ROOT, check=True)
            args.binary = target / "release/notee"
        if not args.binary.is_file() or not os.access(args.binary, os.X_OK):
            raise ValueError(
                tr(f"找不到可执行文件 {args.binary}", f"Executable not found: {args.binary}")
            )
    if args.system and not stage and not args.dry_run and os.geteuid() != 0:
        rest = sys.argv[1:]
        if not args.uninstall and "--binary" not in rest and not any(x.startswith("--binary=") for x in rest):
            rest += ["--binary", str(args.binary)]
        # sudo may reset HOME, so preserve the already-resolved language.
        rest += ["--lang", args.resolved_lang]
        subprocess.run(["sudo", "--", "/usr/bin/python3", "-I", "-B", __file__, *rest], check=True)
        return
    if args.dry_run or (args.uninstall and not prefix.exists()):
        apply(args, prefix, base)
        return
    prefix.mkdir(parents=True, exist_ok=True)
    fd = os.open(prefix, os.O_DIRECTORY)
    try:
        fcntl.flock(fd, fcntl.LOCK_EX)
        apply(args, prefix, base)
    finally:
        os.close(fd)


if __name__ == "__main__":
    try:
        main()
    except (OSError, ValueError, subprocess.CalledProcessError) as exc:
        sys.exit(f"install: {exc}")
