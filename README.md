# tgtui

[![Tests](https://github.com/shkmv/tgtui/actions/workflows/test.yml/badge.svg?branch=master)](https://github.com/shkmv/tgtui/actions/workflows/test.yml?query=branch%3Amaster)

A minimal, keyboard-driven Telegram client for the Linux terminal.

![Chat list and an open conversation with a photo, replies and reactions](docs/screens/chat.en.png)

[Русская версия](README.ru.md) · [Full manual, in Russian](docs/manual.ru.md)

- Vim-like keys that also work on the Russian layout; the interface is in English or Russian
- Folders, fuzzy chat search, search in all messages, and a jump to the next chat that needs you
- Replies, forwards, reactions, photos, and drafts with Markdown
- Live updates, typing status and read receipts
- Optional private chat summaries through any OpenAI-compatible API, including a local model
- Follows the current [Omarchy](https://omarchy.org) theme

![Fuzzy chat search with a preview of the last message](docs/screens/search.en.png)

The chats in the screenshots are made up. This is an unofficial client, not affiliated with Telegram.

## Install

Download the archive for your CPU, `x86_64` or `aarch64`, and `SHA256SUMS` from the [latest release](https://github.com/shkmv/tgtui/releases/latest). The binaries are static and run on any Linux distribution. In the download directory:

```sh
sha256sum --check --ignore-missing SHA256SUMS
tar -xzf tgtui-*-linux-musl.tar.gz
install -Dm755 tgtui-*-linux-musl/tgtui ~/.local/bin/tgtui
```

`~/.local/bin` must be in your `PATH`. To check that an archive was built by this repository, run `gh attestation verify <archive> --repo shkmv/tgtui`.

### From source

You need stable Rust ([rustup](https://rustup.rs)) and a C compiler. On Arch and Omarchy: `sudo pacman -S --needed rustup base-devel && rustup default stable`.

```sh
git clone https://github.com/shkmv/tgtui
cd tgtui
./install.sh
```

Run it again after `git pull` to update. `./install.sh --uninstall` removes the program and keeps your data.

Photos need a terminal with true color; Kitty shows them and their previews in full quality, also inside herdr. Pasting images needs `wl-clipboard` (Wayland) or `xclip` (X11).

## First run

Get your own `api_id` and `api_hash` at [my.telegram.org/apps](https://my.telegram.org/apps), then run `tgtui`. It asks for them, your phone number, the login code and the 2FA password if you have one. Later runs ask for nothing.

The session is stored in `~/.local/share/tgtui/`. **Keep that directory private: a copy of it gives access to your account.** To revoke access, end the session under Devices in Telegram.

The interface language follows your locale. Press `,` to change it, the bell and other settings. `TGTUI_LANG=en` or `ru` and `TGTUI_SOUND=0` override the settings.

## Keys

| Key | Action |
| --- | --- |
| j / k, h / l | Move, switch between folders, chats and messages |
| Ctrl+P, Space or / | Find a chat by title or by its messages |
| f, [ and ], 1-9 | Pick a folder, previous and next folder, folder by its digit |
| n | Next chat with a mention or an unmuted unread message |
| U / M / t | Toggle read, toggle mute, one line per chat (chat list) |
| i, then F2 or Ctrl+Enter | Write and send; Enter only starts a new line |
| Ctrl+E / Ctrl+O / Ctrl+V | Large editor, attach a photo, paste text or an image |
| R / F / e / y / v | Reply, forward, react, copy, select several |
| Ctrl+Z | Delete the message you just sent or forwarded, for everyone (10 seconds) |
| s | Chat summary |
| , | Settings |
| Esc / q | Back, quit |

Hints at the bottom of the screen show what works in the current mode.

## Chat summaries

Off until you press `,` and choose an AI provider: Ollama, OpenAI, Anthropic, Gemini, DeepSeek, Mistral, OpenRouter, or any OpenAI-compatible server by its URL. Then enter the model and, if the server needs one, the API key. Each provider keeps its own model and key.

The settings are saved in `~/.config/tgtui/config.json`, which you can also edit by hand:

```json
{
  "ai_url": "http://127.0.0.1:11434/v1",
  "ai_model": "local-model"
}
```

The key is `"ai_key"`. It is stored as plain text, so `chmod 600` a file you create yourself. Remote servers must use HTTPS.

Message texts are sent to the server you configure, and only after you confirm each request. Summaries are written in Russian and saved locally.

## License

[MIT](LICENSE)
