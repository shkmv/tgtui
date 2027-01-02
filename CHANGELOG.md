# Changelog

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and versions follow [Semantic Versioning](https://semver.org/).

## [0.5.0] - 2027-01-02

- New settings screen, opened with `,`: language, sound, one-line chat list and the AI provider for summaries
- AI providers to choose from: Ollama, OpenAI, Anthropic, Gemini, DeepSeek, Mistral, OpenRouter or any OpenAI-compatible server by its URL. Each keeps its own model and key

## [0.4.4] - 2027-01-01

- A calmer chat list: blank lines between chats, bold titles only for chats with `@` or `!`, colored initials without a fill, no "group", "channel" or "bot" after the title
- Muted unread chats are counted only in the folder picker, and the folder column shows both `@` and `!`
- No counters above the chat list next to the folder column, and the recipient above the input only while writing

## [0.4.3] - 2026-12-30

- `h` or ← in the chat list goes to the folder column, where the arrows pick a folder; narrow windows open the folder picker

## [0.4.2] - 2026-12-30

- "Attention" stays in the folder list when it is empty, so the digits have no gap
- The built-in "Unread" folder is hidden when a Telegram folder has the same name
- Next to the folder column, the counters above the chat list are about the open folder

## [0.4.1] - 2026-12-30

- The folder name above the chat list is hidden when the folder column shows it

## [0.4.0] - 2026-12-30

- New "Attention" folder with every chat that has a mention or an unmuted unread message
- Unread counters of muted chats without mentions are gray, and each chat is counted once: `@`, `!` or `●`
- The folder picker shows these counters for every folder
- Keys 1-9 open folders, and a folder keeps its digit when others become empty
- Terminals from 120 columns wide show all folders in a column of their own
- The chat list has no blank lines, and `t` switches it to one line per chat
- Archived chats are only in "Archive", "Attention" and the Telegram folders that include them; search and `n` still find them
- Archiving a chat on another device shows up at once
- Fixed a crash when a reload brings fewer chats, and a lost draft when it lacks the chat

## [0.3.1] - 2026-12-30

- Photo previews in the chat are real pictures in Kitty and herdr instead of colored blocks

## [0.3.0] - 2026-12-29

- Chat search also looks in the messages of all chats and opens the chat at the found message

## [0.2.0] - 2026-12-29

- Every chat has a tag with initials and its own color, groups, channels and bots are labeled
- The recipient is shown next to the input, in the large editor and in the forward confirmation
- Ctrl+Z deletes a just sent or forwarded message for everyone within 10 seconds
- Photos open in full quality inside herdr started from Kitty

## [0.1.0] - 2026-12-28

First public release.

- Chats, folders, fuzzy search, and a jump to the next chat with a mention or an unmuted unread message
- Replies, forwards, reactions, copying, and selecting several messages
- Photos: viewing in the terminal, sending from a file or the clipboard
- Drafts with Markdown, sent as Telegram formatting
- Live updates, typing status and read receipts
- Marking chats read and muting them from the list
- Optional private chat summaries through an OpenAI-compatible API
- English and Russian interface, colors of the current Omarchy theme
- `api_id` is asked for once and remembered after login

[0.5.0]: https://github.com/shkmv/tgtui/releases/tag/v0.5.0
[0.4.4]: https://github.com/shkmv/tgtui/releases/tag/v0.4.4
[0.4.3]: https://github.com/shkmv/tgtui/releases/tag/v0.4.3
[0.4.2]: https://github.com/shkmv/tgtui/releases/tag/v0.4.2
[0.4.1]: https://github.com/shkmv/tgtui/releases/tag/v0.4.1
[0.4.0]: https://github.com/shkmv/tgtui/releases/tag/v0.4.0
[0.3.1]: https://github.com/shkmv/tgtui/releases/tag/v0.3.1
[0.3.0]: https://github.com/shkmv/tgtui/releases/tag/v0.3.0
[0.2.0]: https://github.com/shkmv/tgtui/releases/tag/v0.2.0
[0.1.0]: https://github.com/shkmv/tgtui/releases/tag/v0.1.0
