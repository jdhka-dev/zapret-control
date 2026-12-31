# Zapret Control

![Windows x64](https://img.shields.io/badge/Windows-x64-2563eb)
![Rust](https://img.shields.io/badge/Rust-egui-e97436)
[![MIT](https://img.shields.io/badge/License-MIT-059669)](LICENSE)

Графический менеджер для [Flowseal/zapret-discord-youtube](https://github.com/Flowseal/zapret-discord-youtube) на Windows. Управляйте движком с главного экрана или из системного трея, сравнивайте стратегии и проверяйте соединение с Discord и YouTube.

**[Скачать установщик](https://github.com/jdhka-dev/zapret-control/releases/latest/download/ZapretControl-Setup.exe)** · [Все версии](https://github.com/jdhka-dev/zapret-control/releases) · [Что изменилось](RELEASE.md)

## Установка

1. Скачайте `ZapretControl-Setup.exe` и `SHA256SUMS.txt` из одного релиза. Установщик не подписан. Сравните результат команды PowerShell с суммой для установщика.
   ```powershell
   Get-FileHash .\ZapretControl-Setup.exe -Algorithm SHA256
   ```
2. Запустите установщик, если доверяете источнику. Для работы программы нужны права администратора.
3. При первом запуске дождитесь загрузки движка с GitHub, если он ещё не установлен. Выберите стратегию и проверьте соединение. Подробности фоновых запросов приведены в [SECURITY.md](SECURITY.md).

## Компактное окно и оформление

Нажмите **Компактный режим** внизу боковой панели. Чтобы вернуть обычный размер, нажмите **Полное окно**.

![Компактный режим](docs/compact.png)

В разделе **Настройки → Оформление и уведомления** выберите цвет акцента. Кнопка **Проверить** отправляет пробное уведомление Windows. Если системные уведомления выключены, сообщения по-прежнему появляются внутри программы. Цвет, уведомления и режим окна сохраняются в локальном файле настроек.

## Интерфейс

![Переход между экранами](docs/demo.gif)

Демонстрационные данные без подключения к сети. [Главная](docs/dashboard.png) · [Стратегии](docs/strategies.png) · [Настройки](docs/settings.png)

| Вкладка | Возможности |
| --- | --- |
| Главная | Запуск и остановка, выбор стратегии, проверка доступности серверов |
| Стратегии | Перебор general*.bat и сравнение результатов |
| Настройки | Автозапуск, Game Filter, IPSet, пользовательские домены и watchdog |
| Журнал | Просмотр и копирование сообщений |

## Сборка для Windows x64

Установите стабильный Rust MSVC и Visual Studio Build Tools с компонентами C++ и Windows SDK. Запустите команды из корня проекта. Установщик встраивает готовый файл приложения, поэтому порядок сборки важен.

```powershell
cargo test --locked --release --manifest-path zapret-ui/Cargo.toml
cargo build --locked --release --manifest-path zapret-ui/Cargo.toml
cargo test --locked --release --manifest-path zapret-installer/Cargo.toml
cargo build --locked --release --manifest-path zapret-installer/Cargo.toml
```

Результат сборки находится в `zapret-ui/target/release/zapret-control.exe` и `zapret-installer/target/release/zapret-control-setup.exe`.

В `zapret-ui/src` каждый экран вынесен в отдельный модуль. Фоновые задачи находятся в `background.rs`, сетевые проверки в `backend/checks.rs`, загрузка и обновления в `backend/updates.rs`. Ранний прототип на Python хранится в `legacy-python`.

[Лицензия MIT](LICENSE) · [Сторонние компоненты](THIRD_PARTY_NOTICES.md)
