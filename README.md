# Zapret Control

Лёгкий и современный GUI-менеджер на **Rust (`eframe/egui` + `tray-icon`)** для управления [Flowseal/zapret-discord-youtube](https://github.com/Flowseal/zapret-discord-youtube) на Windows.

## Возможности
- **Мгновенное включение / выключение** `winws.exe` с главной вкладки и из системного трея.
- **Выбор стратегии** прямо на главной вкладке или в таблице всех `general*.bat`.
- **⚡ Скан самых быстрых путей**: автоматический перебор всех `general*.bat`, замер пинга до Discord и YouTube и автоприменение самой быстрой рабочей стратегии.
- **📡 Быстрая проверка серверов**: детальный пинг до Discord, Discord Gateway/CDN, YouTube и Cloudflare.
- **Game Filter** (`disabled` / `all` / `tcp` / `udp`) и **IPSet** (`loaded` / `none` / `any` + обновление списка с GitHub).
- **Автообновление из GitHub Releases**: программа сама проверяет выход новых версий `zapret-control` на GitHub и позволяет обновиться и перезапуститься в один клик прямо из интерфейса (с проверкой SHA-256).
- **Системный трей** (индикатор статуса, быстрый вкл/выкл, скан, сворачивание при закрытии) и **автозапуск с Windows** (через Планировщик задач с повышенными правами).

## Установка и запуск
1. Скачайте **`ZapretControl-Setup.exe`** из [последнего релиза](https://github.com/jdhka-dev/zapret-control/releases/latest) и установите программу (ярлыки, меню «Пуск», удаление через «Программы и компоненты»). При первом запуске программа сама скачает [zapret-discord-youtube](https://github.com/Flowseal/zapret-discord-youtube/releases).
   > **Примечание о Windows SmartScreen:** у программы нет платной коммерческой цифровой подписи (Code Signing), поэтому при первом запуске файла, скачанного из браузера, Windows может показать экран SmartScreen. Нажмите **«Подробнее» → «Выполнить в любом случае»** или перед запуском откройте **Свойства файла → Разблокировать**.

## Структура проекта
- `zapret-ui/` — основное приложение на Rust (`eframe/egui` + `tray-icon`) и ассеты иконки (`assets/zapret.ico`, `assets/zapret.png`)
- `zapret-installer/` — автономный графический установщик и деинсталлятор для Windows (`ZapretControl-Setup.exe`)
- `legacy-python/` — ранний прототип на Python (`PyQt5`)

## Сборка из исходников (Rust)
```powershell
cd zapret-ui
cargo build --release
cd ..\zapret-installer
cargo build --release
```
Готовые бинарники появятся в `zapret-ui\target\release\zapret-control.exe` и `zapret-installer\target\release\zapret-control-setup.exe`.

## Лицензия
Проект распространяется под лицензией [MIT](LICENSE). Сторонние компоненты указаны в [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md). Политика безопасности — в [SECURITY.md](SECURITY.md).
