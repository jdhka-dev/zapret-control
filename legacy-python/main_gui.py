import sys
import time
from datetime import datetime
from pathlib import Path
from typing import Dict, List, Optional

from PyQt5.QtCore import QObject, Qt, QThread, QTimer, pyqtSignal
from PyQt5.QtGui import QColor, QFont, QIcon, QPainter, QPen, QPixmap
from PyQt5.QtWidgets import (
    QAction,
    QApplication,
    QCheckBox,
    QComboBox,
    QFileDialog,
    QFrame,
    QHBoxLayout,
    QHeaderView,
    QLabel,
    QMainWindow,
    QMenu,
    QMessageBox,
    QProgressBar,
    QPushButton,
    QSystemTrayIcon,
    QTableWidget,
    QTableWidgetItem,
    QTextEdit,
    QVBoxLayout,
    QWidget,
)

from zapret_manager import (
    AppConfig,
    StrategyResult,
    ZapretManager,
    is_admin,
    relaunch_as_admin,
)


def make_status_icon(running: bool) -> QIcon:
    """Draw a crisp circular shield-dot tray/window icon without external assets."""
    pixmap = QPixmap(64, 64)
    pixmap.fill(Qt.transparent)
    painter = QPainter(pixmap)
    painter.setRenderHint(QPainter.Antialiasing)

    bg_color = QColor("#10b981") if running else QColor("#ef4444")
    ring_color = QColor("#34d399") if running else QColor("#f87171")

    painter.setBrush(QColor("#0f172a"))
    painter.setPen(QPen(ring_color, 5))
    painter.drawEllipse(4, 4, 56, 56)

    painter.setBrush(bg_color)
    painter.setPen(Qt.NoPen)
    painter.drawEllipse(16, 16, 32, 32)
    painter.end()
    return QIcon(pixmap)


class ScanWorker(QThread):
    progress = pyqtSignal(int, int, object)
    finished_scan = pyqtSignal(list)

    def __init__(self, manager: ZapretManager):
        super().__init__()
        self.manager = manager
        self._stop_requested = False

    def request_stop(self) -> None:
        self._stop_requested = True

    def run(self) -> None:
        results = self.manager.scan_all_strategies(
            on_progress=lambda cur, tot, res: self.progress.emit(cur, tot, res),
            should_stop=lambda: self._stop_requested,
        )
        self.finished_scan.emit(results)


class QuickPingWorker(QThread):
    finished_ping = pyqtSignal(int, int, object, dict)

    def __init__(self, manager: ZapretManager):
        super().__init__()
        self.manager = manager

    def run(self) -> None:
        passed, total, avg_ms, details = self.manager.benchmark_current_connection()
        self.finished_ping.emit(passed, total, avg_ms, details)


class ZapretMainWindow(QMainWindow):
    def __init__(self, start_minimized: bool = False):
        super().__init__()
        self.config = AppConfig()
        self.manager = ZapretManager(self.config)
        self.scan_worker: Optional[ScanWorker] = None
        self.ping_worker: Optional[QuickPingWorker] = None
        self.strategy_rows: Dict[str, int] = {}
        self.is_scanning = False

        self.setWindowTitle("Zapret Control — Discord & YouTube")
        self.setMinimumSize(860, 660)
        self.resize(920, 720)

        self._setup_ui()
        self._apply_dark_theme()
        self._setup_tray()
        self._load_initial_state()

        # Poll process status every 1.5s
        self.status_timer = QTimer(self)
        self.status_timer.timeout.connect(self.refresh_status)
        self.status_timer.start(1500)

        if start_minimized:
            QTimer.singleShot(0, self.hide)

    # ------------------------------------------------------------------
    # UI Construction
    # ------------------------------------------------------------------
    def _setup_ui(self) -> None:
        central = QWidget()
        self.setCentralWidget(central)
        root = QVBoxLayout(central)
        root.setContentsMargins(18, 18, 18, 18)
        root.setSpacing(14)

        # Admin warning banner (hidden if admin)
        self.admin_banner = QFrame()
        self.admin_banner.setObjectName("WarningBanner")
        banner_lay = QHBoxLayout(self.admin_banner)
        banner_lay.setContentsMargins(12, 8, 12, 8)
        lbl_warn = QLabel(
            "⚠ Приложение запущено без прав администратора — WinDivert/winws.exe не сможет перехватывать трафик."
        )
        lbl_warn.setWordWrap(True)
        btn_elevate = QPushButton("Перезапустить от имени администратора")
        btn_elevate.setObjectName("WarnButton")
        btn_elevate.clicked.connect(self._on_elevate_clicked)
        banner_lay.addWidget(lbl_warn, 1)
        banner_lay.addWidget(btn_elevate)
        self.admin_banner.setVisible(not is_admin())
        root.addWidget(self.admin_banner)

        # Hero Status & Primary Action Card
        hero = QFrame()
        hero.setObjectName("Card")
        hero_lay = QHBoxLayout(hero)
        hero_lay.setContentsMargins(20, 18, 20, 18)
        hero_lay.setSpacing(16)

        status_col = QVBoxLayout()
        status_col.setSpacing(4)

        status_row = QHBoxLayout()
        self.status_dot = QLabel("●")
        self.status_dot.setFont(QFont("Segoe UI", 16))
        self.status_title = QLabel("ЗАПРЕТ ВЫКЛЮЧЕН")
        self.status_title.setFont(QFont("Segoe UI", 15, QFont.Bold))
        status_row.addWidget(self.status_dot)
        status_row.addWidget(self.status_title)
        status_row.addStretch()

        self.status_sub = QLabel("Стратегия: не выбрана")
        self.status_sub.setObjectName("MutedText")
        self.zapret_path_lbl = QLabel("")
        self.zapret_path_lbl.setObjectName("MutedText")

        status_col.addLayout(status_row)
        status_col.addWidget(self.status_sub)
        status_col.addWidget(self.zapret_path_lbl)
        hero_lay.addLayout(status_col, 1)

        # Action Buttons
        btn_col = QHBoxLayout()
        btn_col.setSpacing(10)

        self.btn_toggle = QPushButton("ВКЛЮЧИТЬ ЗАПРЕТ")
        self.btn_toggle.setMinimumHeight(46)
        self.btn_toggle.setMinimumWidth(190)
        self.btn_toggle.setCursor(Qt.PointingHandCursor)
        self.btn_toggle.clicked.connect(self.toggle_zapret)

        self.btn_scan = QPushButton("⚡ Скан самых быстрых путей")
        self.btn_scan.setObjectName("ScanButton")
        self.btn_scan.setMinimumHeight(46)
        self.btn_scan.setMinimumWidth(220)
        self.btn_scan.setCursor(Qt.PointingHandCursor)
        self.btn_scan.clicked.connect(self.toggle_scan)

        btn_col.addWidget(self.btn_toggle)
        btn_col.addWidget(self.btn_scan)
        hero_lay.addLayout(btn_col)
        root.addWidget(hero)

        # Scan Progress Bar
        self.scan_progress_frame = QFrame()
        self.scan_progress_frame.setObjectName("Card")
        prog_lay = QVBoxLayout(self.scan_progress_frame)
        prog_lay.setContentsMargins(14, 10, 14, 10)
        prog_lay.setSpacing(6)
        self.scan_progress_lbl = QLabel("Подготовка к сканированию...")
        self.scan_progress_bar = QProgressBar()
        self.scan_progress_bar.setTextVisible(True)
        prog_lay.addWidget(self.scan_progress_lbl)
        prog_lay.addWidget(self.scan_progress_bar)
        self.scan_progress_frame.setVisible(False)
        root.addWidget(self.scan_progress_frame)

        # Strategies Table Card
        table_card = QFrame()
        table_card.setObjectName("Card")
        table_lay = QVBoxLayout(table_card)
        table_lay.setContentsMargins(14, 14, 14, 14)
        table_lay.setSpacing(10)

        table_hdr = QHBoxLayout()
        lbl_strat = QLabel("Стратегии обхода (general*.bat)")
        lbl_strat.setFont(QFont("Segoe UI", 11, QFont.Bold))
        table_hdr.addWidget(lbl_strat)
        table_hdr.addStretch()

        self.btn_quick_ping = QPushButton("Проверить текущий пинг")
        self.btn_quick_ping.setObjectName("SecondaryButton")
        self.btn_quick_ping.clicked.connect(self.run_quick_ping)
        table_hdr.addWidget(self.btn_quick_ping)
        table_lay.addLayout(table_hdr)

        self.table = QTableWidget(0, 5)
        self.table.setHorizontalHeaderLabels(
            ["Стратегия", "Статус", "Доступность", "Средний пинг", "Действие"]
        )
        self.table.verticalHeader().setVisible(False)
        self.table.setSelectionBehavior(QTableWidget.SelectRows)
        self.table.setEditTriggers(QTableWidget.NoEditTriggers)
        self.table.setAlternatingRowColors(True)
        self.table.doubleClicked.connect(self._on_table_double_click)

        header = self.table.horizontalHeader()
        header.setSectionResizeMode(0, QHeaderView.Stretch)
        header.setSectionResizeMode(1, QHeaderView.ResizeToContents)
        header.setSectionResizeMode(2, QHeaderView.ResizeToContents)
        header.setSectionResizeMode(3, QHeaderView.ResizeToContents)
        header.setSectionResizeMode(4, QHeaderView.Fixed)
        self.table.setColumnWidth(4, 115)

        table_lay.addWidget(self.table, 1)
        root.addWidget(table_card, 1)

        # Settings & Filters Card
        settings_card = QFrame()
        settings_card.setObjectName("Card")
        set_lay = QHBoxLayout(settings_card)
        set_lay.setContentsMargins(14, 12, 14, 12)
        set_lay.setSpacing(14)

        # Game Filter
        gf_box = QVBoxLayout()
        gf_lbl = QLabel("Game Filter:")
        gf_lbl.setObjectName("MutedText")
        self.combo_game_filter = QComboBox()
        self.combo_game_filter.addItem("Выключен", "disabled")
        self.combo_game_filter.addItem("TCP + UDP (1024-65535)", "all")
        self.combo_game_filter.addItem("Только TCP", "tcp")
        self.combo_game_filter.addItem("Только UDP", "udp")
        self.combo_game_filter.currentIndexChanged.connect(self._on_game_filter_changed)
        gf_box.addWidget(gf_lbl)
        gf_box.addWidget(self.combo_game_filter)
        set_lay.addLayout(gf_box)

        # IPSet Filter
        ip_box = QVBoxLayout()
        ip_lbl = QLabel("IPSet фильтр:")
        ip_lbl.setObjectName("MutedText")
        ip_row = QHBoxLayout()
        self.combo_ipset = QComboBox()
        self.combo_ipset.addItem("loaded (по списку)", "loaded")
        self.combo_ipset.addItem("none (отключён)", "none")
        self.combo_ipset.addItem("any (весь трафик)", "any")
        self.combo_ipset.currentIndexChanged.connect(self._on_ipset_changed)

        self.btn_update_ipset = QPushButton("↻")
        self.btn_update_ipset.setToolTip("Обновить ipset-all.txt с GitHub")
        self.btn_update_ipset.setObjectName("SecondaryButton")
        self.btn_update_ipset.setFixedWidth(34)
        self.btn_update_ipset.clicked.connect(self._on_update_ipset)

        ip_row.addWidget(self.combo_ipset)
        ip_row.addWidget(self.btn_update_ipset)
        ip_box.addWidget(ip_lbl)
        ip_box.addLayout(ip_row)
        set_lay.addLayout(ip_box)

        # Checkboxes
        chk_box = QVBoxLayout()
        self.chk_autostart = QCheckBox("Автозапуск с Windows")
        self.chk_autostart.stateChanged.connect(self._on_autostart_toggled)
        self.chk_tray = QCheckBox("Сворачивать в трей при закрытии")
        self.chk_tray.stateChanged.connect(self._on_tray_pref_changed)
        chk_box.addWidget(self.chk_autostart)
        chk_box.addWidget(self.chk_tray)
        set_lay.addLayout(chk_box)

        set_lay.addStretch()

        self.btn_folder = QPushButton("Папка zapret…")
        self.btn_folder.setObjectName("SecondaryButton")
        self.btn_folder.clicked.connect(self._on_choose_folder)
        set_lay.addWidget(self.btn_folder)

        root.addWidget(settings_card)

        # Compact Log Box
        self.log_box = QTextEdit()
        self.log_box.setReadOnly(True)
        self.log_box.setMaximumHeight(105)
        self.log_box.setPlaceholderText("Журнал событий...")
        root.addWidget(self.log_box)

    def _apply_dark_theme(self) -> None:
        self.setStyleSheet(
            """
            QMainWindow, QWidget {
                background-color: #0f172a;
                color: #f8fafc;
                font-family: "Segoe UI", sans-serif;
                font-size: 13px;
            }
            QFrame#Card {
                background-color: #1e293b;
                border: 1px solid #334155;
                border-radius: 12px;
            }
            QFrame#WarningBanner {
                background-color: #451a03;
                border: 1px solid #d97706;
                border-radius: 10px;
            }
            QLabel#MutedText {
                color: #94a3b8;
                font-size: 12px;
            }
            QPushButton {
                background-color: #334155;
                color: #f8fafc;
                border: none;
                border-radius: 8px;
                padding: 8px 14px;
                font-weight: 600;
            }
            QPushButton:hover {
                background-color: #475569;
            }
            QPushButton:disabled {
                background-color: #1e293b;
                color: #64748b;
            }
            QPushButton#StartButton {
                background-color: #10b981;
                color: #022c22;
                font-size: 14px;
            }
            QPushButton#StartButton:hover {
                background-color: #34d399;
            }
            QPushButton#StopButton {
                background-color: #ef4444;
                color: #ffffff;
                font-size: 14px;
            }
            QPushButton#StopButton:hover {
                background-color: #f87171;
            }
            QPushButton#ScanButton {
                background-color: #6366f1;
                color: #ffffff;
                font-size: 13px;
            }
            QPushButton#ScanButton:hover {
                background-color: #818cf8;
            }
            QPushButton#WarnButton {
                background-color: #d97706;
                color: #ffffff;
            }
            QPushButton#WarnButton:hover {
                background-color: #f59e0b;
            }
            QTableWidget {
                background-color: #0f172a;
                alternate-background-color: #162033;
                border: 1px solid #334155;
                border-radius: 8px;
                gridline-color: #1e293b;
                selection-background-color: #334155;
            }
            QHeaderView::section {
                background-color: #1e293b;
                color: #cbd5e1;
                border: none;
                border-bottom: 1px solid #334155;
                padding: 7px 10px;
                font-weight: 600;
            }
            QComboBox {
                background-color: #0f172a;
                border: 1px solid #334155;
                border-radius: 6px;
                padding: 5px 10px;
                min-width: 155px;
            }
            QComboBox QAbstractItemView {
                background-color: #1e293b;
                border: 1px solid #334155;
                selection-background-color: #4f46e5;
            }
            QProgressBar {
                background-color: #0f172a;
                border: 1px solid #334155;
                border-radius: 6px;
                text-align: center;
                height: 20px;
            }
            QProgressBar::chunk {
                background-color: #6366f1;
                border-radius: 5px;
            }
            QTextEdit {
                background-color: #0b1120;
                border: 1px solid #334155;
                border-radius: 8px;
                color: #cbd5e1;
                font-family: "Consolas", "Cascadia Mono", monospace;
                font-size: 11.5px;
                padding: 6px;
            }
            """
        )

    def _setup_tray(self) -> None:
        self.tray = QSystemTrayIcon(make_status_icon(False), self)
        self.tray_menu = QMenu()

        self.tray_status_act = QAction("Статус: выключен", self)
        self.tray_status_act.setEnabled(False)

        self.tray_toggle_act = QAction("Включить Запрет", self)
        self.tray_toggle_act.triggered.connect(self.toggle_zapret)

        self.tray_scan_act = QAction("Скан самых быстрых путей", self)
        self.tray_scan_act.triggered.connect(self._tray_scan)

        self.tray_show_act = QAction("Открыть окно", self)
        self.tray_show_act.triggered.connect(self._show_window)

        self.tray_exit_act = QAction("Выход", self)
        self.tray_exit_act.triggered.connect(self._quit_app)

        self.tray_menu.addAction(self.tray_status_act)
        self.tray_menu.addSeparator()
        self.tray_menu.addAction(self.tray_toggle_act)
        self.tray_menu.addAction(self.tray_scan_act)
        self.tray_menu.addSeparator()
        self.tray_menu.addAction(self.tray_show_act)
        self.tray_menu.addAction(self.tray_exit_act)

        self.tray.setContextMenu(self.tray_menu)
        self.tray.activated.connect(self._on_tray_activated)
        self.tray.show()

    # ------------------------------------------------------------------
    # State Loading & Logging
    # ------------------------------------------------------------------
    def log(self, message: str) -> None:
        ts = datetime.now().strftime("%H:%M:%S")
        self.log_box.append(f"[{ts}] {message}")

    def _load_initial_state(self) -> None:
        if self.manager.zapret_dir:
            self.zapret_path_lbl.setText(f"Папка: {self.manager.zapret_dir}")
            self.log(f"Найдена папка zapret: {self.manager.zapret_dir}")
        else:
            self.zapret_path_lbl.setText("Папка zapret не найдена — укажите путь")
            self.log("⚠ Папка zapret не найдена! Нажмите «Папка zapret…» и выберите папку.")

        # Block signals while syncing controls
        self.combo_game_filter.blockSignals(True)
        gf_mode, _, _ = self.manager.get_game_filter()
        idx = self.combo_game_filter.findData(gf_mode)
        if idx >= 0:
            self.combo_game_filter.setCurrentIndex(idx)
        self.combo_game_filter.blockSignals(False)

        self.combo_ipset.blockSignals(True)
        ip_mode = self.manager.get_ipset_status()
        idx = self.combo_ipset.findData(ip_mode)
        if idx >= 0:
            self.combo_ipset.setCurrentIndex(idx)
        self.combo_ipset.blockSignals(False)

        self.chk_autostart.blockSignals(True)
        self.chk_autostart.setChecked(self.manager.is_autostart_enabled())
        self.chk_autostart.blockSignals(False)

        self.chk_tray.blockSignals(True)
        self.chk_tray.setChecked(bool(self.config.data.get("minimize_to_tray", True)))
        self.chk_tray.blockSignals(False)

        self._populate_strategies_table()
        self.refresh_status()

    def _populate_strategies_table(self) -> None:
        bats = self.manager.list_strategies()
        saved_scan = self.config.data.get("scan_results", {})

        self.table.setRowCount(0)
        self.strategy_rows.clear()

        for row, bat in enumerate(bats):
            self.table.insertRow(row)
            self.strategy_rows[bat.name] = row

            name_item = QTableWidgetItem(bat.name)
            name_item.setData(Qt.UserRole, bat.name)

            cached = saved_scan.get(bat.name)
            if isinstance(cached, dict):
                status_text = cached.get("status_text", "—")
                avail_text = cached.get("avail", "—")
                ping_text = cached.get("ping", "—")
            else:
                status_text, avail_text, ping_text = "Не проверено", "—", "—"

            self.table.setItem(row, 0, name_item)
            self.table.setItem(row, 1, QTableWidgetItem(status_text))
            self.table.setItem(row, 2, QTableWidgetItem(avail_text))
            self.table.setItem(row, 3, QTableWidgetItem(ping_text))

            btn_apply = QPushButton("Включить")
            btn_apply.setCursor(Qt.PointingHandCursor)
            btn_apply.clicked.connect(lambda _, n=bat.name: self.apply_strategy(n))
            self.table.setCellWidget(row, 4, btn_apply)

    def refresh_status(self) -> None:
        running = self.manager.is_running()
        last_strat = self.manager.active_strategy or self.config.data.get("last_strategy") or "general.bat"

        if self.is_scanning:
            self.status_dot.setStyleSheet("color: #818cf8;")
            self.status_title.setText("СКАНИРОВАНИЕ ПУТЕЙ...")
            self.status_sub.setText(f"Текущая проверка: {last_strat}")
        elif running:
            self.status_dot.setStyleSheet("color: #10b981;")
            self.status_title.setText("ЗАПРЕТ ВКЛЮЧЁН")
            self.status_sub.setText(f"Активная стратегия: {last_strat}")
            self.btn_toggle.setText("ВЫКЛЮЧИТЬ ЗАПРЕТ")
            self.btn_toggle.setObjectName("StopButton")
            self.tray_status_act.setText(f"Статус: включён ({last_strat})")
            self.tray_toggle_act.setText("Выключить Запрет")
        else:
            self.status_dot.setStyleSheet("color: #ef4444;")
            self.status_title.setText("ЗАПРЕТ ВЫКЛЮЧЁН")
            self.status_sub.setText(f"Выбрана стратегия: {last_strat}")
            self.btn_toggle.setText("ВКЛЮЧИТЬ ЗАПРЕТ")
            self.btn_toggle.setObjectName("StartButton")
            self.tray_status_act.setText("Статус: выключен")
            self.tray_toggle_act.setText("Включить Запрет")

        # Re-polish button so objectName style change takes effect immediately
        self.btn_toggle.style().unpolish(self.btn_toggle)
        self.btn_toggle.style().polish(self.btn_toggle)

        icon = make_status_icon(running)
        self.setWindowIcon(icon)
        self.tray.setIcon(icon)

    # ------------------------------------------------------------------
    # Actions
    # ------------------------------------------------------------------
    def toggle_zapret(self) -> None:
        if self.is_scanning:
            return
        if self.manager.is_running():
            ok, msg = self.manager.stop_zapret()
            self.log(msg)
        else:
            strategy = self.config.data.get("last_strategy") or "general.bat"
            ok, msg = self.manager.start_zapret(strategy)
            self.log(msg)
            if not ok:
                QMessageBox.warning(self, "Ошибка запуска", msg)
        self.refresh_status()

    def apply_strategy(self, strategy_name: str) -> None:
        if self.is_scanning:
            return
        ok, msg = self.manager.start_zapret(strategy_name)
        self.log(msg)
        if not ok:
            QMessageBox.warning(self, "Ошибка запуска", msg)
        self.refresh_status()

    def _on_table_double_click(self, index) -> None:
        item = self.table.item(index.row(), 0)
        if item:
            self.apply_strategy(item.data(Qt.UserRole))

    # ------------------------------------------------------------------
    # Fastest Paths Scanner
    # ------------------------------------------------------------------
    def toggle_scan(self) -> None:
        if self.is_scanning:
            if self.scan_worker:
                self.scan_worker.request_stop()
                self.scan_progress_lbl.setText("Остановка сканирования...")
                self.btn_scan.setEnabled(False)
            return

        if not self.manager.zapret_dir:
            QMessageBox.warning(self, "Ошибка", "Папка zapret не найдена!")
            return

        bats = self.manager.list_strategies()
        if not bats:
            QMessageBox.warning(self, "Ошибка", "В папке zapret не найдены файлы general*.bat")
            return

        self.is_scanning = True
        self.btn_toggle.setEnabled(False)
        self.btn_quick_ping.setEnabled(False)
        self.btn_scan.setText("⏹ Остановить скан")
        self.scan_progress_frame.setVisible(True)
        self.scan_progress_bar.setMaximum(len(bats))
        self.scan_progress_bar.setValue(0)
        self.log(f"Запущен скан {len(bats)} стратегий на самый быстрый путь...")

        self.scan_worker = ScanWorker(self.manager)
        self.scan_worker.progress.connect(self._on_scan_progress)
        self.scan_worker.finished_scan.connect(self._on_scan_finished)
        self.scan_worker.start()
        self.refresh_status()

    def _on_scan_progress(self, current: int, total: int, res: StrategyResult) -> None:
        self.scan_progress_bar.setValue(current)
        if res.status == "testing":
            self.scan_progress_lbl.setText(
                f"Проверка ({current + 1}/{total}): {res.name}..."
            )
            self._update_table_row(res)
        else:
            self._update_table_row(res)

    def _update_table_row(self, res: StrategyResult) -> None:
        row = self.strategy_rows.get(res.name)
        if row is None:
            return

        status_map = {
            "testing": ("⏳ Тест...", QColor("#818cf8")),
            "ok": ("✅ Работает", QColor("#10b981")),
            "partial": ("⚠ Частично", QColor("#f59e0b")),
            "failed": ("❌ Не отвечает", QColor("#ef4444")),
            "error": ("❌ Ошибка", QColor("#ef4444")),
        }
        st_text, st_color = status_map.get(res.status, ("—", QColor("#94a3b8")))

        st_item = QTableWidgetItem(st_text)
        st_item.setForeground(st_color)
        self.table.setItem(row, 1, st_item)

        if res.status == "testing":
            self.table.setItem(row, 2, QTableWidgetItem("..."))
            self.table.setItem(row, 3, QTableWidgetItem("..."))
        else:
            avail = f"{res.passed}/{res.total}" if res.total else "—"
            ping = f"{res.avg_ping_ms:.0f} ms" if res.avg_ping_ms is not None else "—"
            self.table.setItem(row, 2, QTableWidgetItem(avail))
            self.table.setItem(row, 3, QTableWidgetItem(ping))

    def _on_scan_finished(self, results: List[StrategyResult]) -> None:
        self.is_scanning = False
        self.btn_toggle.setEnabled(True)
        self.btn_quick_ping.setEnabled(True)
        self.btn_scan.setEnabled(True)
        self.btn_scan.setText("⚡ Скан самых быстрых путей")
        self.scan_progress_frame.setVisible(False)

        # Save scan cache & re-sort table fastest-first
        cache = {}
        self.table.setRowCount(0)
        self.strategy_rows.clear()

        for row, res in enumerate(results):
            self.table.insertRow(row)
            self.strategy_rows[res.name] = row

            label = f"🏆 {res.name}" if row == 0 and res.passed > 0 else res.name
            name_item = QTableWidgetItem(label)
            name_item.setData(Qt.UserRole, res.name)
            self.table.setItem(row, 0, name_item)

            self._update_table_row(res)

            btn_apply = QPushButton("Включить")
            btn_apply.setCursor(Qt.PointingHandCursor)
            btn_apply.clicked.connect(lambda _, n=res.name: self.apply_strategy(n))
            self.table.setCellWidget(row, 4, btn_apply)

            cache[res.name] = {
                "status_text": self.table.item(row, 1).text(),
                "avail": self.table.item(row, 2).text(),
                "ping": self.table.item(row, 3).text(),
            }

        self.config.data["scan_results"] = cache
        self.config.save()

        # Automatically apply the #1 fastest working strategy
        best = next((r for r in results if r.passed > 0), None)
        if best:
            ok, msg = self.manager.start_zapret(best.name)
            ping_str = f"{best.avg_ping_ms:.0f} ms" if best.avg_ping_ms is not None else "—"
            self.log(
                f"🏆 Самая быстрая стратегия: {best.name} ({best.passed}/{best.total}, {ping_str}). {msg}"
            )
            self.tray.showMessage(
                "Скан завершён",
                f"Выбрана самая быстрая: {best.name} ({ping_str})",
                QSystemTrayIcon.Information,
                4000,
            )
        else:
            self.manager.stop_zapret()
            self.log("⚠ Ни одна стратегия не смогла достучаться до серверов.")
            QMessageBox.warning(
                self,
                "Скан завершён",
                "Не удалось найти рабочую стратегию. Проверьте подключение к интернету и права администратора.",
            )

        self.refresh_status()

    def run_quick_ping(self) -> None:
        if self.is_scanning:
            return
        self.btn_quick_ping.setEnabled(False)
        self.btn_quick_ping.setText("Проверка...")
        self.ping_worker = QuickPingWorker(self.manager)
        self.ping_worker.finished_ping.connect(self._on_quick_ping_done)
        self.ping_worker.start()

    def _on_quick_ping_done(self, passed: int, total: int, avg_ms, details: dict) -> None:
        self.btn_quick_ping.setEnabled(True)
        self.btn_quick_ping.setText("Проверить текущий пинг")
        ping_str = f"{avg_ms:.0f} ms" if avg_ms is not None else "нет ответа"
        strat = self.manager.active_strategy or ("выключен" if not self.manager.is_running() else "запущен")
        self.log(f"Пинг ({strat}): {passed}/{total} серверов, среднее: {ping_str}")

    # ------------------------------------------------------------------
    # Settings Handlers
    # ------------------------------------------------------------------
    def _on_game_filter_changed(self) -> None:
        mode = self.combo_game_filter.currentData()
        _, tcp_r, udp_r = self.manager.get_game_filter()
        self.manager.set_game_filter(mode, tcp_r, udp_r)
        self.log(f"Game Filter изменён на: {mode}")
        if self.manager.is_running():
            ok, msg = self.manager.start_zapret(self.manager.active_strategy)
            self.log(f"Перезапуск для применения Game Filter: {msg}")

    def _on_ipset_changed(self) -> None:
        target = self.combo_ipset.currentData()
        ok, msg = self.manager.set_ipset_mode(target)
        self.log(msg)
        if not ok:
            QMessageBox.warning(self, "IPSet", msg)
            self.combo_ipset.blockSignals(True)
            idx = self.combo_ipset.findData(self.manager.get_ipset_status())
            if idx >= 0:
                self.combo_ipset.setCurrentIndex(idx)
            self.combo_ipset.blockSignals(False)
        elif self.manager.is_running():
            self.manager.start_zapret(self.manager.active_strategy)

    def _on_update_ipset(self) -> None:
        self.btn_update_ipset.setEnabled(False)
        ok, msg = self.manager.update_ipset_list()
        self.btn_update_ipset.setEnabled(True)
        self.log(msg)
        if ok:
            self.combo_ipset.blockSignals(True)
            idx = self.combo_ipset.findData(self.manager.get_ipset_status())
            if idx >= 0:
                self.combo_ipset.setCurrentIndex(idx)
            self.combo_ipset.blockSignals(False)
        else:
            QMessageBox.warning(self, "Ошибка обновления IPSet", msg)

    def _on_autostart_toggled(self, state: int) -> None:
        enabled = state == Qt.Checked
        ok, msg = self.manager.set_autostart(enabled)
        self.log(msg)
        if not ok:
            QMessageBox.warning(self, "Автозапуск", msg)
            self.chk_autostart.blockSignals(True)
            self.chk_autostart.setChecked(self.manager.is_autostart_enabled())
            self.chk_autostart.blockSignals(False)

    def _on_tray_pref_changed(self, state: int) -> None:
        self.config.data["minimize_to_tray"] = state == Qt.Checked
        self.config.save()

    def _on_choose_folder(self) -> None:
        folder = QFileDialog.getExistingDirectory(
            self, "Выберите папку zapret-discord-youtube"
        )
        if folder:
            if self.manager.set_zapret_dir(Path(folder)):
                self._load_initial_state()
                self.log(f"Папка zapret изменена: {folder}")
            else:
                QMessageBox.warning(
                    self,
                    "Неверная папка",
                    "В выбранной папке не найден файл bin\\winws.exe",
                )

    def _on_elevate_clicked(self) -> None:
        if relaunch_as_admin():
            QApplication.quit()
        else:
            QMessageBox.warning(
                self, "Ошибка", "Не удалось запросить права администратора."
            )

    # ------------------------------------------------------------------
    # Tray & Close Behavior
    # ------------------------------------------------------------------
    def _on_tray_activated(self, reason) -> None:
        if reason == QSystemTrayIcon.DoubleClick:
            if self.isVisible():
                self.hide()
            else:
                self._show_window()

    def _show_window(self) -> None:
        self.showNormal()
        self.activateWindow()
        self.raise_()

    def _tray_scan(self) -> None:
        self._show_window()
        if not self.is_scanning:
            self.toggle_scan()

    def closeEvent(self, event) -> None:
        if self.config.data.get("minimize_to_tray", True):
            event.ignore()
            self.hide()
            self.tray.showMessage(
                "Zapret Control",
                "Приложение свёрнуто в трей",
                QSystemTrayIcon.Information,
                2000,
            )
        else:
            self._quit_app()

    def _quit_app(self) -> None:
        if self.scan_worker and self.scan_worker.isRunning():
            self.scan_worker.request_stop()
            self.scan_worker.wait(2000)
        self.manager.stop_zapret()
        self.tray.hide()
        QApplication.quit()


def main() -> None:
    app = QApplication(sys.argv)
    app.setQuitOnLastWindowClosed(False)
    start_minimized = "--minimized" in sys.argv
    window = ZapretMainWindow(start_minimized=start_minimized)
    if not start_minimized:
        window.show()
    sys.exit(app.exec_())


if __name__ == "__main__":
    main()
