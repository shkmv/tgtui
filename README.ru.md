# tgtui

[![Tests](https://github.com/shkmv/tgtui/actions/workflows/test.yml/badge.svg?branch=master)](https://github.com/shkmv/tgtui/actions/workflows/test.yml?query=branch%3Amaster)

Минимальный Telegram-клиент для терминала на Linux с управлением с клавиатуры.

![Список чатов и открытая переписка с фото, ответом и реакциями](docs/screens/chat.ru.png)

[English version](README.md) · [Полное руководство](docs/manual.ru.md)

- Клавиши в духе Vim, работают и на русской раскладке; интерфейс на русском или английском
- Папки, нечёткий поиск чатов, поиск по всем сообщениям и переход к следующему чату, где вас ждут
- Ответы, пересылка, реакции, фото и черновики с Markdown
- Живые обновления, статус набора текста и отметки о прочтении
- Личные сводки чатов через любой API, совместимый с OpenAI, в том числе через локальную модель
- Цвета текущей темы [Omarchy](https://omarchy.org)

![Нечёткий поиск чатов с последним сообщением](docs/screens/search.ru.png)

![Личная сводка чата](docs/screens/summary.ru.png)

Чаты на скриншотах выдуманы. Это неофициальный клиент, он не связан с Telegram.

## Установка

Скачайте из [последнего релиза](https://github.com/shkmv/tgtui/releases/latest) архив для своего процессора, `x86_64` или `aarch64`, и файл `SHA256SUMS`. Бинарники статические и работают в любом дистрибутиве Linux. В каталоге загрузки:

```sh
sha256sum --check --ignore-missing SHA256SUMS
tar -xzf tgtui-*-linux-musl.tar.gz
install -Dm755 tgtui-*-linux-musl/tgtui ~/.local/bin/tgtui
```

Каталог `~/.local/bin` должен быть в `PATH`. Проверить, что архив собран этим репозиторием: `gh attestation verify <архив> --repo shkmv/tgtui`.

### Из исходного кода

Нужны стабильный Rust ([rustup](https://rustup.rs)) и компилятор C. В Arch и Omarchy: `sudo pacman -S --needed rustup base-devel && rustup default stable`.

```sh
git clone https://github.com/shkmv/tgtui
cd tgtui
./install.sh
```

Для обновления запустите скрипт ещё раз после `git pull`. `./install.sh --uninstall` удаляет программу и оставляет ваши данные.

Для фото нужен терминал с True Color, в Kitty они и их превью видны в полном качестве, в том числе внутри herdr. Для вставки изображений нужен `wl-clipboard` (Wayland) или `xclip` (X11).

## Первый запуск

Получите свои `api_id` и `api_hash` на [my.telegram.org/apps](https://my.telegram.org/apps) и запустите `tgtui`. Клиент спросит их, телефон, код входа и пароль 2FA, если он включён. Следующие запуски ничего не спрашивают.

Сессия хранится в `~/.local/share/tgtui/`. **Никому не передавайте этот каталог: его копия даёт доступ к аккаунту.** Чтобы отозвать доступ, завершите сеанс в разделе «Устройства» Telegram.

Язык интерфейса берётся из локали. Язык, звук, ИИ-провайдер для сводок и другие настройки открываются клавишей `,`. Переменные `TGTUI_LANG=ru` или `en` и `TGTUI_SOUND=0` важнее настроек.

Все клавиши, настройка сводок и остальные подробности описаны в [руководстве](docs/manual.ru.md).

## Лицензия

[MIT](LICENSE)
