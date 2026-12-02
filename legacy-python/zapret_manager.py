import ctypes
import json
import os
import re
import shlex
import subprocess
import sys
import time
import urllib3
from concurrent.futures import ThreadPoolExecutor, as_completed
from dataclasses import dataclass, field
from pathlib import Path
from typing import Callable, Dict, List, Optional, Tuple

import psutil
import requests

urllib3.disable_warnings(urllib3.exceptions.InsecureRequestWarning)

CREATE_NO_WINDOW = 0x08000000
CONFIG_FILENAME = "zapret_gui_config.json"
IPSET_UPDATE_URL = (
    "https://raw.githubusercontent.com/Flowseal/zapret-discord-youtube/"
    "refs/heads/main/.service/ipset-service.txt"
)
TASK_NAME = "ZapretGUIManager"


def get_app_base_dir() -> Path:
    """Return the directory where the script or frozen .exe resides."""
    if getattr(sys, "frozen", False):
        return Path(sys.executable).resolve().parent
    return Path(__file__).resolve().parent


def is_admin() -> bool:
    """Check if the current process has Administrator privileges."""
    try:
        return bool(ctypes.windll.shell32.IsUserAnAdmin())
    except Exception:
        return False


def relaunch_as_admin() -> bool:
    """Relaunch the current script/executable with UAC elevation."""
    try:
        if getattr(sys, "frozen", False):
            exe = sys.executable
            params = " ".join(f'"{arg}"' for arg in sys.argv[1:])
        else:
            exe = sys.executable
            script = str(Path(__file__).resolve().parent / "main_gui.py")
            params = " ".join([f'"{script}"'] + [f'"{arg}"' for arg in sys.argv[1:]])
        ret = ctypes.windll.shell32.ShellExecuteW(None, "runas", exe, params, None, 1)
        return ret > 32
    except Exception:
        return False


def find_zapret_dir(custom_path: Optional[str] = None) -> Optional[Path]:
    """Locate the zapret-discord-youtube folder containing bin/winws.exe."""
    candidates: List[Path] = []
    if custom_path:
        candidates.append(Path(custom_path))

    base = get_app_base_dir()
    candidates.append(base)
    candidates.append(base / "zapret")

    zapret_sub = base / "zapret"
    if zapret_sub.is_dir():
        for child in sorted(zapret_sub.iterdir(), reverse=True):
            if child.is_dir():
                candidates.append(child)

    for child in sorted(base.iterdir(), reverse=True):
        if child.is_dir() and "zapret" in child.name.lower():
            candidates.append(child)

    for path in candidates:
        if (path / "bin" / "winws.exe").is_file():
            return path.resolve()
    return None


@dataclass
class ScanTarget:
    name: str
    url: str
    is_ping_only: bool = False


@dataclass
class StrategyResult:
    name: str
    bat_path: Path
    status: str = "pending"  # pending, testing, ok, partial, failed, error
    passed: int = 0
    total: int = 0
    avg_ping_ms: Optional[float] = None
    details: Dict[str, Optional[float]] = field(default_factory=dict)
    error_msg: str = ""


class AppConfig:
    """Persistent JSON configuration stored next to the app."""

    def __init__(self, path: Optional[Path] = None):
        self.path = path or (get_app_base_dir() / CONFIG_FILENAME)
        self.data: Dict = {
            "zapret_dir": "",
            "last_strategy": "general.bat",
            "minimize_to_tray": True,
            "start_minimized": False,
            "scan_results": {},
        }
        self.load()

    def load(self) -> None:
        if self.path.is_file():
            try:
                loaded = json.loads(self.path.read_text(encoding="utf-8"))
                if isinstance(loaded, dict):
                    self.data.update(loaded)
            except Exception:
                pass

    def save(self) -> None:
        try:
            self.path.write_text(
                json.dumps(self.data, indent=2, ensure_ascii=False),
                encoding="utf-8",
            )
        except Exception:
            pass


class ZapretManager:
    """Controls winws.exe processes, strategies, Game Filter, IPSet, and scanning."""

    def __init__(self, config: Optional[AppConfig] = None):
        self.config = config or AppConfig()
        self.zapret_dir: Optional[Path] = find_zapret_dir(
            self.config.data.get("zapret_dir") or None
        )
        self.current_process: Optional[subprocess.Popen] = None
        self.active_strategy: Optional[str] = None
        self.started_at: Optional[float] = None

    def set_zapret_dir(self, path: Path) -> bool:
        if (path / "bin" / "winws.exe").is_file():
            self.zapret_dir = path.resolve()
            self.config.data["zapret_dir"] = str(self.zapret_dir)
            self.config.save()
            return True
        return False

    def ensure_user_lists(self) -> None:
        if not self.zapret_dir:
            return
        lists_dir = self.zapret_dir / "lists"
        lists_dir.mkdir(parents=True, exist_ok=True)

        ipset_excl = lists_dir / "ipset-exclude-user.txt"
        if not ipset_excl.exists():
            ipset_excl.write_text("203.0.113.113/32\n", encoding="utf-8")

        list_gen = lists_dir / "list-general-user.txt"
        if not list_gen.exists():
            list_gen.write_text(
                "# Never leave this file empty\ndomain.example.abc\n",
                encoding="utf-8",
            )

        list_excl = lists_dir / "list-exclude-user.txt"
        if not list_excl.exists():
            list_excl.write_text("domain.example.abc\n", encoding="utf-8")

    # ------------------------------------------------------------------
    # Game Filter
    # ------------------------------------------------------------------
    def get_game_filter(self) -> Tuple[str, str, str]:
        """Return (mode, tcp_range, udp_range). mode in disabled|all|tcp|udp."""
        mode = "disabled"
        tcp_range = "1024-65535"
        udp_range = "1024-65535"
        if not self.zapret_dir:
            return mode, tcp_range, udp_range

        flag_file = self.zapret_dir / "utils" / "game_filter.enabled"
        if not flag_file.is_file():
            return mode, tcp_range, udp_range

        try:
            for raw in flag_file.read_text(encoding="utf-8", errors="ignore").splitlines():
                line = raw.strip()
                if "=" not in line:
                    if line.lower() in ("all", "tcp", "udp"):
                        mode = line.lower()
                    continue
                k, v = line.split("=", 1)
                k = k.strip().lower()
                v = v.strip()
                if k == "mode" and v.lower() in ("disabled", "all", "tcp", "udp"):
                    mode = v.lower()
                elif k == "tcp" and v:
                    tcp_range = v
                elif k == "udp" and v:
                    udp_range = v
        except Exception:
            pass
        return mode, tcp_range, udp_range

    def set_game_filter(
        self, mode: str, tcp_range: str = "1024-65535", udp_range: str = "1024-65535"
    ) -> None:
        if not self.zapret_dir:
            return
        flag_file = self.zapret_dir / "utils" / "game_filter.enabled"
        flag_file.parent.mkdir(parents=True, exist_ok=True)
        content = f"mode={mode}\ntcp={tcp_range}\nudp={udp_range}\n"
        flag_file.write_text(content, encoding="utf-8")

    def _get_game_filter_vars(self) -> Tuple[str, str, str]:
        mode, tcp_range, udp_range = self.get_game_filter()
        if mode == "all":
            return tcp_range, tcp_range, udp_range
        if mode == "tcp":
            return tcp_range, tcp_range, "12"
        if mode == "udp":
            return udp_range, "12", udp_range
        return "12", "12", "12"

    # ------------------------------------------------------------------
    # IPSet Filter
    # ------------------------------------------------------------------
    def get_ipset_status(self) -> str:
        """Return 'loaded', 'none', 'any', or 'missing'."""
        if not self.zapret_dir:
            return "missing"
        list_file = self.zapret_dir / "lists" / "ipset-all.txt"
        if not list_file.is_file():
            return "any"
        text = list_file.read_text(encoding="utf-8", errors="ignore").strip()
        if not text:
            return "any"
        if "203.0.113.113/32" in text:
            return "none"
        return "loaded"

    def set_ipset_mode(self, target_mode: str) -> Tuple[bool, str]:
        """Switch ipset-all.txt between 'loaded', 'none', 'any'."""
        if not self.zapret_dir:
            return False, "Папка zapret не найдена"
        list_file = self.zapret_dir / "lists" / "ipset-all.txt"
        backup_file = self.zapret_dir / "lists" / "ipset-all.txt.backup"
        current = self.get_ipset_status()

        if current == target_mode:
            return True, f"Уже в режиме {target_mode}"

        if current == "loaded" and list_file.is_file():
            if backup_file.exists():
                backup_file.unlink()
            list_file.rename(backup_file)

        if target_mode == "none":
            list_file.write_text("203.0.113.113/32\n", encoding="utf-8")
            return True, "IPSet переключён в режим: none"
        elif target_mode == "any":
            list_file.write_text("", encoding="utf-8")
            return True, "IPSet переключён в режим: any"
        elif target_mode == "loaded":
            if backup_file.is_file():
                if list_file.exists():
                    list_file.unlink()
                backup_file.rename(list_file)
                return True, "IPSet восстановлен в режим: loaded"
            return False, "Нет резервной копии ipset-all.txt.backup — нажмите «Обновить IPSet»"
        return False, f"Неизвестный режим: {target_mode}"

    def update_ipset_list(self) -> Tuple[bool, str]:
        if not self.zapret_dir:
            return False, "Папка zapret не найдена"
        list_file = self.zapret_dir / "lists" / "ipset-all.txt"
        try:
            resp = requests.get(IPSET_UPDATE_URL, timeout=15)
            resp.raise_for_status()
            list_file.write_text(resp.text, encoding="utf-8")
            return True, "Список ipset-all.txt успешно обновлён"
        except Exception as exc:
            return False, f"Ошибка обновления IPSet: {exc}"

    # ------------------------------------------------------------------
    # Strategies & Execution
    # ------------------------------------------------------------------
    def list_strategies(self) -> List[Path]:
        if not self.zapret_dir:
            return []
        bats = sorted(self.zapret_dir.glob("general*.bat"), key=lambda p: p.name.lower())
        return bats

    def parse_bat_args(self, bat_path: Path) -> Tuple[Path, List[str]]:
        """Parse winws.exe path and argument list from a general*.bat file."""
        if not self.zapret_dir:
            raise RuntimeError("Папка zapret не найдена")

        raw = bat_path.read_text(encoding="utf-8", errors="ignore")
        # Join batch line continuations (`^` at end of line)
        joined = re.sub(r"\^\r?\n", " ", raw)

        winws_line = ""
        for line in joined.splitlines():
            if "winws.exe" in line.lower() or "winws2.exe" in line.lower():
                winws_line = line.strip()
                break

        if not winws_line:
            raise ValueError(f"Не найдена команда winws.exe в {bat_path.name}")

        # Extract everything after winws.exe" or winws.exe
        m = re.search(r'winws2?\.exe"?\s+(.*)$', winws_line, flags=re.IGNORECASE)
        if not m:
            raise ValueError(f"Не удалось разобрать аргументы в {bat_path.name}")

        exe_name = "winws2.exe" if "winws2.exe" in winws_line.lower() else "winws.exe"
        exe_path = self.zapret_dir / "bin" / exe_name

        args_str = m.group(1)
        gf, gf_tcp, gf_udp = self._get_game_filter_vars()
        bin_dir = str(self.zapret_dir / "bin") + "\\"
        lists_dir = str(self.zapret_dir / "lists") + "\\"

        replacements = {
            "%BIN%": bin_dir,
            "%LISTS%": lists_dir,
            "%GameFilter%": gf,
            "%GameFilterTCP%": gf_tcp,
            "%GameFilterUDP%": gf_udp,
        }
        for key, val in replacements.items():
            args_str = args_str.replace(key, val)

        # Split Windows-style command line respecting quotes
        args = shlex.split(args_str, posix=False)
        cleaned_args = []
        for a in args:
            if len(a) >= 2 and a.startswith('"') and a.endswith('"'):
                cleaned_args.append(a[1:-1])
            else:
                # Handle --flag="value" where quotes are inside the token
                cleaned_args.append(a.replace('"', ""))

        return exe_path, cleaned_args

    def get_running_winws(self) -> List[psutil.Process]:
        procs = []
        for proc in psutil.process_iter(["pid", "name"]):
            try:
                name = (proc.info["name"] or "").lower()
                if name in ("winws.exe", "winws2.exe"):
                    procs.append(proc)
            except (psutil.NoSuchProcess, psutil.AccessDenied):
                pass
        return procs

    def is_running(self) -> bool:
        return len(self.get_running_winws()) > 0

    def stop_zapret(self) -> Tuple[bool, str]:
        """Stop Windows zapret service (if any) and kill all winws.exe processes."""
        try:
            subprocess.run(
                ["sc", "stop", "zapret"],
                stdout=subprocess.DEVNULL,
                stderr=subprocess.DEVNULL,
                creationflags=CREATE_NO_WINDOW,
                timeout=5,
            )
        except Exception:
            pass

        procs = self.get_running_winws()
        for proc in procs:
            try:
                proc.terminate()
            except Exception:
                pass

        gone, alive = psutil.wait_procs(procs, timeout=2.5)
        for proc in alive:
            try:
                proc.kill()
            except Exception:
                pass

        self.current_process = None
        self.started_at = None
        if self.is_running():
            return False, "Не удалось остановить winws.exe (нужны права администратора)"
        return True, "Запрет остановлен"

    def start_zapret(self, strategy_name: Optional[str] = None) -> Tuple[bool, str]:
        """Start winws.exe using the specified strategy .bat file."""
        if not self.zapret_dir:
            return False, "Папка zapret не найдена"

        target_name = strategy_name or self.config.data.get("last_strategy") or "general.bat"
        bat_path = self.zapret_dir / target_name
        if not bat_path.is_file():
            bats = self.list_strategies()
            if not bats:
                return False, "Не найдены файлы стратегий general*.bat"
            bat_path = bats[0]
            target_name = bat_path.name

        self.ensure_user_lists()
        self.stop_zapret()

        try:
            exe_path, args = self.parse_bat_args(bat_path)
            if not exe_path.is_file():
                return False, f"Файл не найден: {exe_path}"

            proc = subprocess.Popen(
                [str(exe_path)] + args,
                cwd=str(self.zapret_dir / "bin"),
                stdout=subprocess.DEVNULL,
                stderr=subprocess.DEVNULL,
                creationflags=CREATE_NO_WINDOW,
            )
            time.sleep(0.6)
            if proc.poll() is not None:
                return (
                    False,
                    f"winws.exe завершился сразу (код {proc.returncode}). Проверьте права администратора.",
                )

            self.current_process = proc
            self.active_strategy = target_name
            self.started_at = time.time()
            self.config.data["last_strategy"] = target_name
            self.config.save()
            return True, f"Запущена стратегия: {target_name}"
        except Exception as exc:
            return False, f"Ошибка запуска {target_name}: {exc}"

    # ------------------------------------------------------------------
    # Targets & Fastest Path Scanner
    # ------------------------------------------------------------------
    def load_scan_targets(self) -> List[ScanTarget]:
        """Load HTTP/HTTPS targets from utils/targets.txt (or defaults)."""
        defaults = [
            ScanTarget("DiscordMain", "https://discord.com"),
            ScanTarget("DiscordGateway", "https://gateway.discord.gg"),
            ScanTarget("DiscordCDN", "https://cdn.discordapp.com"),
            ScanTarget("YouTubeWeb", "https://www.youtube.com"),
            ScanTarget("YouTubeImage", "https://i.ytimg.com"),
            ScanTarget("CloudflareWeb", "https://www.cloudflare.com"),
        ]
        if not self.zapret_dir:
            return defaults

        targets_file = self.zapret_dir / "utils" / "targets.txt"
        if not targets_file.is_file():
            return defaults

        parsed: List[ScanTarget] = []
        pattern = re.compile(r'^([A-Za-z0-9_]+)\s*=\s*"([^"]+)"')
        for line in targets_file.read_text(encoding="utf-8", errors="ignore").splitlines():
            line = line.strip()
            if not line or line.startswith("#"):
                continue
            m = pattern.match(line)
            if not m:
                continue
            name, val = m.group(1), m.group(2)
            if val.startswith("PING:"):
                continue  # Focus HTTP/TLS targets for DPI bypass speed check
            parsed.append(ScanTarget(name, val))
        return parsed if parsed else defaults

    @staticmethod
    def _probe_http(target: ScanTarget, timeout: float = 3.0) -> Tuple[str, Optional[float]]:
        t0 = time.perf_counter()
        try:
            resp = requests.get(
                target.url,
                timeout=timeout,
                allow_redirects=False,
                verify=False,
                headers={"User-Agent": "Mozilla/5.0"},
            )
            elapsed_ms = (time.perf_counter() - t0) * 1000.0
            if resp.status_code < 500:
                return target.name, round(elapsed_ms, 1)
            return target.name, None
        except Exception:
            return target.name, None

    def benchmark_current_connection(
        self, targets: Optional[List[ScanTarget]] = None, timeout: float = 3.0
    ) -> Tuple[int, int, Optional[float], Dict[str, Optional[float]]]:
        targets = targets or self.load_scan_targets()
        details: Dict[str, Optional[float]] = {}
        latencies: List[float] = []

        with ThreadPoolExecutor(max_workers=min(8, max(1, len(targets)))) as pool:
            futures = [pool.submit(self._probe_http, t, timeout) for t in targets]
            for fut in as_completed(futures):
                name, ms = fut.result()
                details[name] = ms
                if ms is not None:
                    latencies.append(ms)

        passed = len(latencies)
        total = len(targets)
        avg_ms = round(sum(latencies) / passed, 1) if passed > 0 else None
        return passed, total, avg_ms, details

    def scan_all_strategies(
        self,
        on_progress: Optional[Callable[[int, int, StrategyResult], None]] = None,
        should_stop: Optional[Callable[[], bool]] = None,
        timeout: float = 2.8,
    ) -> List[StrategyResult]:
        """Benchmark every general*.bat strategy and return results sorted fastest-first."""
        bats = self.list_strategies()
        targets = self.load_scan_targets()
        results: List[StrategyResult] = []
        total_bats = len(bats)

        for idx, bat in enumerate(bats):
            if should_stop and should_stop():
                break

            res = StrategyResult(name=bat.name, bat_path=bat, status="testing", total=len(targets))
            if on_progress:
                on_progress(idx, total_bats, res)

            ok, msg = self.start_zapret(bat.name)
            if not ok:
                res.status = "error"
                res.error_msg = msg
                results.append(res)
                if on_progress:
                    on_progress(idx + 1, total_bats, res)
                continue

            # Give WinDivert a moment to stabilize
            time.sleep(0.5)
            passed, total, avg_ms, details = self.benchmark_current_connection(targets, timeout=timeout)
            res.passed = passed
            res.total = total
            res.avg_ping_ms = avg_ms
            res.details = details

            if passed == total and total > 0:
                res.status = "ok"
            elif passed > 0:
                res.status = "partial"
            else:
                res.status = "failed"

            results.append(res)
            if on_progress:
                on_progress(idx + 1, total_bats, res)

        # Sort: highest passed count first, then lowest avg_ping_ms
        results.sort(
            key=lambda r: (
                -r.passed,
                r.avg_ping_ms if r.avg_ping_ms is not None else 999999.0,
            )
        )
        return results

    # ------------------------------------------------------------------
    # Windows Autostart (Task Scheduler with Highest Privileges)
    # ------------------------------------------------------------------
    @staticmethod
    def is_autostart_enabled() -> bool:
        try:
            res = subprocess.run(
                ["schtasks", "/query", "/tn", TASK_NAME],
                stdout=subprocess.DEVNULL,
                stderr=subprocess.DEVNULL,
                creationflags=CREATE_NO_WINDOW,
                timeout=5,
            )
            return res.returncode == 0
        except Exception:
            return False

    @staticmethod
    def set_autostart(enabled: bool) -> Tuple[bool, str]:
        if enabled:
            if getattr(sys, "frozen", False):
                cmd = f'"{sys.executable}" --minimized'
            else:
                script = str(Path(__file__).resolve().parent / "main_gui.py")
                cmd = f'"{sys.executable}" "{script}" --minimized'
            try:
                res = subprocess.run(
                    [
                        "schtasks",
                        "/create",
                        "/tn",
                        TASK_NAME,
                        "/tr",
                        cmd,
                        "/sc",
                        "onlogon",
                        "/rl",
                        "highest",
                        "/f",
                    ],
                    capture_output=True,
                    text=True,
                    creationflags=CREATE_NO_WINDOW,
                    timeout=10,
                )
                if res.returncode == 0:
                    return True, "Автозапуск включён"
                return False, f"Ошибка автозапуска: {res.stderr.strip() or res.stdout.strip()}"
            except Exception as exc:
                return False, f"Ошибка автозапуска: {exc}"
        else:
            try:
                subprocess.run(
                    ["schtasks", "/delete", "/tn", TASK_NAME, "/f"],
                    stdout=subprocess.DEVNULL,
                    stderr=subprocess.DEVNULL,
                    creationflags=CREATE_NO_WINDOW,
                    timeout=10,
                )
                return True, "Автозапуск отключён"
            except Exception as exc:
                return False, f"Ошибка отключения автозапуска: {exc}"
