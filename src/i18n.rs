//! Interface language, picked from the settings or the locale. Only the client's own
//! labels are translated: messages, chat titles and summary data stay as they are.

/// Variables checked in order; the first non-empty one decides, like POSIX locales.
const VARS: [&str; 4] = ["TGTUI_LANG", "LC_ALL", "LC_MESSAGES", "LANG"];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Lang {
    #[default]
    En,
    Ru,
}

impl Lang {
    /// Russian for `ru`, `ru_RU.UTF-8`, `ru-RU`, `ru@latin` and the like, otherwise English,
    /// including `C` and `POSIX`.
    pub fn parse(value: &str) -> Self {
        let code = value.trim().split(['_', '-', '.', '@']).next();
        if code.is_some_and(|c| c.eq_ignore_ascii_case("ru")) {
            Self::Ru
        } else {
            Self::En
        }
    }
    /// The language of the first non-empty variable in `VARS`, read through `var`.
    pub fn detect(var: impl Fn(&str) -> Option<String>) -> Self {
        VARS.iter()
            .filter_map(|name| var(name))
            .find(|value| !value.trim().is_empty())
            .map_or(Self::En, |value| Self::parse(&value))
    }
    pub fn text(self) -> &'static Text {
        match self {
            Self::En => &EN,
            Self::Ru => &RU,
        }
    }
}

#[cfg(not(test))]
static LANG: std::sync::RwLock<Lang> = std::sync::RwLock::new(Lang::En);

/// Picks the language: `TGTUI_LANG`, then the `saved` choice, then the locale. Call before
/// any text is shown and after the choice changes.
pub fn init(saved: Option<&str>) {
    let var = |name: &str| std::env::var_os(name).map(|v| v.to_string_lossy().into_owned());
    let lang = Lang::detect(|name| {
        let value = var(name);
        if name == VARS[0] {
            value
                .filter(|v| !v.trim().is_empty())
                .or(saved.map(String::from))
        } else {
            value
        }
    });
    #[cfg(not(test))]
    {
        *LANG.write().unwrap() = lang
    }
    #[cfg(test)]
    TEST_LANG.set(lang);
}

#[cfg(not(test))]
pub fn lang() -> Lang {
    *LANG.read().unwrap()
}

#[cfg(test)]
thread_local! {
    /// Each test thread picks its own language; Russian matches the existing fixtures.
    static TEST_LANG: std::cell::Cell<Lang> = const { std::cell::Cell::new(Lang::Ru) };
}

#[cfg(test)]
pub fn lang() -> Lang {
    TEST_LANG.get()
}

/// Switches this test thread to `lang` until the guard drops.
#[cfg(test)]
pub fn scoped(lang: Lang) -> impl Drop {
    struct Restore(Lang);
    impl Drop for Restore {
        fn drop(&mut self) {
            TEST_LANG.set(self.0)
        }
    }
    Restore(TEST_LANG.replace(lang))
}

/// Texts of the current language.
pub fn t() -> &'static Text {
    lang().text()
}

/// Russian noun form for `n`: one, few, many.
fn ru_plural(n: usize, [one, few, many]: [&'static str; 3]) -> &'static str {
    match (n % 10, n % 100) {
        (1, 11) | (2..=4, 12..=14) => many,
        (1, _) => one,
        (2..=4, _) => few,
        _ => many,
    }
}

/// Every interface text. Hints are `key action` pairs separated by three spaces.
pub struct Text {
    // Startup.
    pub ask_id: &'static str,
    pub bad_tg_id: &'static str,
    pub ask_hash: &'static str,
    pub ask_phone: &'static str,
    pub ask_code: &'static str,
    pub ask_password: &'static str,
    // Messages and chats.
    pub forwarded: &'static str,
    pub photo: &'static str,
    pub sticker: &'static str,
    pub file: &'static str,
    pub poll: &'static str,
    pub attachment: &'static str,
    pub unavailable: &'static str,
    pub rich_part: &'static str,
    pub event: &'static str,
    pub you: &'static str,
    pub unnamed: &'static str,
    pub reply_to_message: &'static str,
    /// Formats for dates other than today; today shows the time only.
    pub short_date: &'static str,
    pub long_date: &'static str,
    // Built-in folders.
    pub all_chats: &'static str,
    pub attention: &'static str,
    pub sections: &'static str,
    pub no_section: &'static str,
    pub unread_folder: &'static str,
    pub pinned: &'static str,
    pub private: &'static str,
    pub groups: &'static str,
    pub channels: &'static str,
    pub bots: &'static str,
    pub archive: &'static str,
    // Statuses and errors.
    pub live_lost: &'static str,
    pub reaction_failed: &'static str,
    pub folders_unavailable: &'static str,
    pub thumbnail_only: &'static str,
    pub photo_failed: &'static str,
    pub image_too_big: &'static str,
    pub nothing_to_copy: &'static str,
    pub copied: &'static str,
    pub copy_failed: &'static str,
    #[cfg_attr(test, allow(dead_code))]
    pub no_clipboard_tool: &'static str,
    pub no_paste_tool: &'static str,
    pub clipboard_empty: &'static str,
    pub tool_failed: &'static str,
    pub tool_silent: &'static str,
    pub no_unread: &'static str,
    /// `n` found no other chat marked `@` or `!`.
    pub no_waiting: &'static str,
    pub no_waiting_yet: &'static str,
    /// Changes of a whole chat from the list.
    pub changing_chat: &'static str,
    pub chat_failed: &'static str,
    pub chat_read: &'static str,
    pub chat_unread: &'static str,
    pub chat_muted: &'static str,
    pub chat_unmuted: &'static str,
    pub too_long: &'static str,
    pub caption_too_long: &'static str,
    pub photo_unreadable: &'static str,
    pub not_a_file: &'static str,
    pub photo_size: &'static str,
    pub photo_format: &'static str,
    pub photo_shape: &'static str,
    pub read_failed: &'static str,
    pub chats_incomplete: &'static str,
    pub opening_summary: &'static str,
    pub sending: &'static str,
    pub refreshing: &'static str,
    pub sending_reaction: &'static str,
    pub loading_photo: &'static str,
    pub check_history: &'static str,
    pub photo_upload_timeout: &'static str,
    pub timed_out: &'static str,
    pub forwarding: &'static str,
    pub forward_done: &'static str,
    /// Followed by the number of messages, like `marked` and `mark_limit`.
    pub forward_done_many: &'static str,
    pub marked: &'static str,
    pub mark_limit: &'static str,
    pub forward_unconfirmed: &'static str,
    pub forward_protected: &'static str,
    pub forward_forbidden: &'static str,
    pub forward_failed: &'static str,
    pub undoing: &'static str,
    pub undone: &'static str,
    pub undo_failed: &'static str,
    pub no_mention: &'static str,
    /// The selected mention is a voice, round or self-destructing message.
    pub mention_fragile: &'static str,
    pub reading_mention: &'static str,
    pub mention_done: &'static str,
    pub mention_failed: &'static str,
    // Screen.
    pub enlarge: &'static str,
    pub preview: &'static str,
    pub editor: &'static str,
    pub reply: &'static str,
    /// The attached photo and the prompt for its path, above the input.
    pub attached: &'static str,
    pub photo_path: &'static str,
    pub draft_empty: &'static str,
    pub folders: &'static str,
    pub chat_search: &'static str,
    pub forward_to: &'static str,
    pub forward_title: &'static str,
    pub forward_dest: &'static str,
    pub forward_message: &'static str,
    /// Kinds after the chat title. Private chats have none.
    pub group: &'static str,
    pub channel: &'static str,
    pub bot: &'static str,
    pub no_matches: &'static str,
    /// Headings of the chats found by their messages.
    pub in_messages: &'static str,
    pub searching: &'static str,
    pub search_none: &'static str,
    pub search_failed: &'static str,
    pub found_message: &'static str,
    pub chats: &'static str,
    pub last_message: &'static str,
    pub folder_stats: fn(usize) -> String,
    /// Counters of chats: with unread mentions, other unread unmuted, unread muted.
    pub mentions_label: &'static str,
    pub alerts_label: &'static str,
    pub quiet_label: &'static str,
    pub no_messages: &'static str,
    pub no_chats: &'static str,
    pub typing: &'static str,
    pub draft: &'static str,
    pub select_chat: &'static str,
    pub remove_reaction: &'static str,
    pub reaction: &'static str,
    pub write_message: &'static str,
    pub loading: &'static str,
    pub first_message: &'static str,
    pub unread_divider: &'static str,
    pub new_divider: &'static str,
    // Hints.
    pub hint_photo: &'static str,
    pub hint_folders: &'static str,
    pub hint_chats: &'static str,
    pub hint_search: &'static str,
    pub hint_forward_pick: &'static str,
    pub hint_forward: &'static str,
    pub hint_marked: &'static str,
    pub hint_react: &'static str,
    pub hint_photo_post: &'static str,
    pub hint_unread: &'static str,
    pub hint_mentions: &'static str,
    pub hint_history: &'static str,
    pub hint_preview: &'static str,
    pub hint_editor: &'static str,
    pub hint_reply: &'static str,
    pub hint_write: &'static str,
    pub hint_path: &'static str,
    /// Followed by the chat title.
    pub hint_undo: &'static str,
    // Summaries screen. The prompt, the model output and saved files are not translated.
    pub summary_title: &'static str,
    pub risk: &'static str,
    pub important: &'static str,
    pub decision: &'static str,
    pub question: &'static str,
    pub need_ai_url: &'static str,
    pub need_ai_model: &'static str,
    pub bad_ai_url: &'static str,
    pub bad_ai_model: &'static str,
    pub api_http: &'static str,
    pub api_too_big: &'static str,
    pub api_no_text: &'static str,
    pub api_empty: &'static str,
    pub nothing_to_summarize: &'static str,
    pub no_summary_path: &'static str,
    /// Saved summary header from its date and model, scope and message count.
    pub summary_header: fn(&str, bool, usize) -> String,
    /// No saved summary yet, given the message and character limits.
    pub no_summary: fn(usize, usize) -> String,
    /// Consent screen: URL, model, unread only, message and character limits.
    pub summary_consent: fn(&str, &str, bool, usize, usize) -> String,
    pub hint_consent: &'static str,
    pub hint_notice: &'static str,
    pub hint_summary: &'static str,
    pub hint_abort: &'static str,
    // Settings screen.
    pub settings_title: &'static str,
    /// Headings above the first row and above the AI provider.
    pub settings_heads: [&'static str; 2],
    /// Label and description of each row, in the order of `settings::ROWS`.
    pub settings_rows: [(&'static str, &'static str); 7],
    pub hint_settings: &'static str,
    pub hint_settings_edit: &'static str,
    pub on: &'static str,
    pub off: &'static str,
    pub auto: &'static str,
    pub not_set: &'static str,
    /// Followed by the name of the environment variable.
    pub set_by: &'static str,
    pub own_server: &'static str,
    pub pick_provider: &'static str,
    pub server_changed: &'static str,
    pub preparing: &'static str,
    pub save_failed: &'static str,
    pub error: &'static str,
    pub aborted: &'static str,
}

pub const EN: Text = Text {
    ask_id: "api_id from my.telegram.org/apps: ",
    bad_tg_id: "api_id must be the number from my.telegram.org/apps",
    ask_hash: "API hash from my.telegram.org/apps (input hidden): ",
    ask_phone: "Phone number with country code (input hidden): ",
    ask_code: "Telegram code: ",
    ask_password: "2FA password: ",
    forwarded: "↪ Forwarded",
    photo: "▧ Photo",
    sticker: "Sticker",
    file: "File",
    poll: "Poll",
    attachment: "Attachment",
    unavailable: "Content unavailable",
    rich_part: "… only part of the message is shown",
    event: "Event",
    you: "You",
    unnamed: "Unnamed",
    reply_to_message: "Reply to a message",
    short_date: "%b %-d",
    long_date: "%b %-d %H:%M",
    all_chats: "All chats",
    attention: "Attention",
    sections: "Folders",
    no_section: "no such folder, or it is empty now",
    unread_folder: "Unread",
    pinned: "Pinned",
    private: "Private",
    groups: "Groups",
    channels: "Channels",
    bots: "Bots",
    archive: "Archive",
    live_lost: "No live updates",
    reaction_failed: "Reaction failed",
    folders_unavailable: "Telegram folders unavailable · r to retry",
    thumbnail_only: "Thumbnail only",
    photo_failed: "Photo failed",
    image_too_big: "Image limit is 12 MiB",
    nothing_to_copy: "No text to copy",
    copied: "Text copied",
    copy_failed: "Copy failed",
    no_clipboard_tool: "no wl-copy, xclip, xsel or pbcopy",
    no_paste_tool: "Paste needs wl-paste (Wayland) or xclip (X11)",
    clipboard_empty: "No PNG, JPEG or text on the clipboard",
    tool_failed: "failed",
    tool_silent: "did not respond",
    no_unread: "No unread messages",
    no_waiting: "No other chats with @ or !",
    no_waiting_yet: "None with @ or ! yet, chats are still loading",
    changing_chat: "Updating the chat…",
    chat_failed: "Could not update the chat",
    chat_read: "Chat marked read",
    chat_unread: "Chat marked unread",
    chat_muted: "Chat muted",
    chat_unmuted: "Chat unmuted",
    too_long: "4096 characters at most",
    caption_too_long: "A photo caption takes 1024 characters at most",
    photo_unreadable: "Cannot read the file",
    not_a_file: "Not a file",
    photo_size: "Photo limit is 10 MB",
    photo_format: "Only JPEG or PNG photos",
    photo_shape: "Photo sides must total 10000 px at most, ratio 20 at most",
    read_failed: "Failed to mark as read",
    chats_incomplete: "Not all chats loaded",
    opening_summary: "Opening personal summary…",
    sending: "Sending… Esc abort",
    refreshing: "Refreshing…",
    sending_reaction: "Sending reaction…",
    loading_photo: "Loading photo…",
    check_history: "Check the history before sending again",
    photo_upload_timeout: "Photo upload timed out, nothing sent",
    timed_out: "Timed out",
    forwarding: "Forwarding…",
    forward_done: "Message forwarded",
    forward_done_many: "Messages forwarded",
    marked: "Marked",
    mark_limit: "Most messages to mark at once",
    forward_unconfirmed: "Telegram did not confirm the forward, check the chat",
    forward_protected: "Forwarding from this chat is restricted",
    forward_forbidden: "No permission to post",
    forward_failed: "Forward failed",
    undoing: "Deleting for everyone…",
    undone: "Deleted for everyone",
    undo_failed: "Could not delete, check the chat",
    no_mention: "The selected message has no unread mention",
    mention_fragile: "Voice, round and self-destructing messages stay unread here",
    reading_mention: "Marking the mention read…",
    mention_done: "Mention marked read",
    mention_failed: "Could not mark the mention read",
    enlarge: "Enlarge window",
    preview: " Preview ",
    editor: " Editor ",
    reply: "↩ Reply · ",
    attached: "📎 Photo · ",
    photo_path: "📎 Photo path: ",
    draft_empty: "Draft is empty",
    folders: " Folders ",
    chat_search: " Chat search ",
    forward_to: " Forward to ",
    forward_title: " Forward ",
    forward_dest: "To",
    forward_message: "Message",
    group: "group",
    channel: "channel",
    bot: "bot",
    no_matches: " No matches",
    in_messages: "In messages",
    searching: "Searching messages…",
    search_none: "Nothing in messages",
    search_failed: "Message search failed",
    found_message: " Found message ",
    chats: " Chats ",
    last_message: " Last message ",
    folder_stats: |chats| {
        let noun = if chats == 1 { "chat" } else { "chats" };
        format!("{chats} {noun}")
    },
    mentions_label: "mentions",
    alerts_label: "notifying",
    quiet_label: "muted",
    no_messages: "No messages",
    no_chats: "No chats",
    typing: "typing…",
    draft: "Draft  ",
    select_chat: "Select a chat",
    remove_reaction: "✕ remove",
    reaction: "Reaction ",
    write_message: "Write a message…",
    loading: "Loading…",
    first_message: "Write the first message",
    unread_divider: " Unread ",
    new_divider: " New ",
    hint_photo: "Esc close photo",
    hint_folders: "j/k folder   l open   Esc back   1-9 folder   / search   n next chat   , settings   q quit",
    hint_chats: "h folders   f folders   1-9 folder   / search   n next chat   s summary   , settings   j/k chats   l open   U read/unread   M mute/unmute   t one line   q quit",
    hint_search: "↑↓ select   Enter open   Esc back   Ctrl+n/p select",
    hint_forward_pick: "↑↓ select   Enter choose   Esc cancel   Ctrl+n/p select",
    hint_forward: "F2 forward   Esc cancel",
    hint_marked: "v mark   y copy   F forward   Esc unmark all   j/k history",
    hint_react: "←→ reaction   Enter pick   Esc cancel",
    hint_photo_post: "Enter photo   i insert   R reply   F forward   e react   y copy   v mark   s summary   j/k history   n next chat   h chats   u unread",
    hint_unread: "u unread   R reply   F forward   e react   y copy   v mark   s summary   G bottom   j/k history   i insert   n next chat   h chats",
    hint_mentions: "m read mention   u unread   R reply   F forward   e react   y copy   v mark   s summary   j/k history   i insert   n next chat   h chats",
    hint_history: "i insert   R reply   F forward   e react   y copy   v mark   s summary   j/k history   n next chat   h chats   f folders   / search   r refresh",
    hint_preview: "↑↓ PgUp/PgDn scroll   F3/Esc edit   Ctrl+E collapse",
    hint_editor: "F2 send   F3 preview   Enter newline   ↑↓ lines   Ctrl+X no reply   Ctrl+E/Esc collapse",
    hint_reply: "F2 reply   Ctrl+O photo   Enter newline   Ctrl+X drop   Ctrl+E editor   Esc collapse   Tab chats",
    hint_write: "F2 send   Enter newline   Ctrl+E editor   Ctrl+O photo   Ctrl+V paste   Esc collapse   Tab chats",
    hint_path: "Enter attach, empty detaches   Esc cancel",
    hint_undo: "undo",
    summary_title: " Personal summary  ",
    risk: "▲ Risk",
    important: "◆ Important",
    decision: "✓ Decision",
    question: "? Question",
    need_ai_url: "Choose an AI provider and a model in the settings: the , key in the chat list.",
    need_ai_model: "Set the model in the settings or in TGTUI_AI_MODEL",
    bad_ai_url: "Use a base HTTPS URL without a key or parameters. HTTP is allowed only for localhost.",
    bad_ai_model: "Check the model in the settings or in TGTUI_AI_MODEL",
    api_http: "API returned HTTP",
    api_too_big: "API response too large",
    api_no_text: "No text in the API response",
    api_empty: "Empty API response",
    nothing_to_summarize: "No text messages available for a summary",
    no_summary_path: "No path for the summary",
    summary_header: |head, unread, count| {
        let scope = if unread { "Unread" } else { "Latest" };
        let noun = if count == 1 { "message" } else { "messages" };
        format!("{head}  ·  {scope}  ·  {count} {noun}")
    },
    no_summary: |limit, chars| {
        format!(
            "No summary yet.\n\nr   Latest messages\nu   Unread\n\nUp to {limit} messages and {chars} characters. The summary stays on this device."
        )
    },
    summary_consent: |url, model, unread, limit, chars| {
        let scope = if unread { "Unread" } else { "Latest messages" };
        format!(
            "{url}\n{model}\n\n{scope} · up to {limit} latest messages, {chars} characters at most.\n\nThe API receives texts and captions with numbered authors. The text may still contain personal data. The provider may keep the request and the response.\n\nThe new summary replaces the previous one on this device only. Nothing is posted to Telegram."
        )
    },
    hint_consent: "y confirm sending to the API   Esc cancel",
    hint_notice: "Esc back   j/k scroll",
    hint_summary: "r latest   u unread   j/k scroll   Esc back",
    hint_abort: "Esc abort",
    settings_title: " Settings ",
    settings_heads: ["Interface", "AI for chat summaries"],
    settings_rows: [
        ("Language", "Auto follows the system locale."),
        (
            "Sound",
            "Terminal bell for new messages in chats that are not muted.",
        ),
        (
            "One-line chat list",
            "Hides the last messages, so more chats fit.",
        ),
        (
            "Provider",
            "Each server keeps its own model and key. Messages are sent only after you confirm a summary.",
        ),
        (
            "Server URL",
            "Any OpenAI-compatible API. An empty URL removes the server together with its key.",
        ),
        ("Model", "The model name exactly as the provider lists it."),
        (
            "API key",
            "Kept as plain text in config.json, which only you can read. Local models usually need none.",
        ),
    ],
    hint_settings: "j/k select   Enter change   h/l previous, next   Esc back",
    hint_settings_edit: "Enter save   Esc cancel   Ctrl+V paste   Ctrl+U clear",
    on: "on",
    off: "off",
    auto: "auto",
    not_set: "not set",
    set_by: "Set by the variable",
    own_server: "own server",
    pick_provider: "Choose a provider or enter a server URL first",
    server_changed: "The server was changed outside this screen, nothing saved. Check it and try again.",
    preparing: "Preparing summary…",
    save_failed: "Could not save the summary",
    error: "Error",
    aborted: "Request aborted. Data already sent cannot be recalled.",
};

pub const RU: Text = Text {
    ask_id: "api_id с my.telegram.org/apps: ",
    bad_tg_id: "api_id должен быть числом с my.telegram.org/apps",
    ask_hash: "API hash с my.telegram.org/apps (ввод скрыт): ",
    ask_phone: "Телефон с кодом страны (ввод скрыт): ",
    ask_code: "Код Telegram: ",
    ask_password: "Пароль 2FA: ",
    forwarded: "↪ Переслано",
    photo: "▧ Фото",
    sticker: "Стикер",
    file: "Файл",
    poll: "Опрос",
    attachment: "Вложение",
    unavailable: "Содержимое недоступно",
    rich_part: "… показана только часть сообщения",
    event: "Событие",
    you: "Вы",
    unnamed: "Без имени",
    reply_to_message: "Ответ на сообщение",
    short_date: "%d.%m",
    long_date: "%d.%m %H:%M",
    all_chats: "Все чаты",
    attention: "Внимание",
    sections: "Разделы",
    no_section: "такого раздела нет или он сейчас пуст",
    unread_folder: "Непрочитанные",
    pinned: "Закреплённые",
    private: "Личные",
    groups: "Группы",
    channels: "Каналы",
    bots: "Боты",
    archive: "Архив",
    live_lost: "Нет живых обновлений",
    reaction_failed: "Ошибка реакции",
    folders_unavailable: "Папки Telegram недоступны · r повторить",
    thumbnail_only: "Только миниатюра",
    photo_failed: "Ошибка фото",
    image_too_big: "Лимит изображения — 12 МиБ",
    nothing_to_copy: "Нет текста для копирования",
    copied: "Текст скопирован",
    copy_failed: "Ошибка копирования",
    no_clipboard_tool: "нет wl-copy, xclip, xsel или pbcopy",
    no_paste_tool: "Для вставки нужен wl-paste (Wayland) или xclip (X11)",
    clipboard_empty: "В буфере обмена нет PNG, JPEG или текста",
    tool_failed: "не сработал",
    tool_silent: "не ответил",
    no_unread: "Нет непрочитанных сообщений",
    no_waiting: "Других чатов с @ или ! нет",
    no_waiting_yet: "Чатов с @ или ! пока нет, список ещё загружается",
    changing_chat: "Обновляю чат…",
    chat_failed: "Не удалось изменить чат",
    chat_read: "Чат отмечен прочитанным",
    chat_unread: "Чат отмечен непрочитанным",
    chat_muted: "Уведомления чата выключены",
    chat_unmuted: "Уведомления чата включены",
    too_long: "Максимум 4096 символов",
    caption_too_long: "В подписи к фото максимум 1024 символа",
    photo_unreadable: "Не удалось прочитать файл",
    not_a_file: "Это не файл",
    photo_size: "Лимит фото — 10 МБ",
    photo_format: "Только фото JPEG или PNG",
    photo_shape: "Сумма сторон фото — до 10000 px, соотношение — до 20",
    read_failed: "Ошибка отметки прочтения",
    chats_incomplete: "Не все чаты загружены",
    opening_summary: "Открываю личную сводку…",
    sending: "Отправка… Esc прервать",
    refreshing: "Обновление…",
    sending_reaction: "Отправка реакции…",
    loading_photo: "Загрузка фото…",
    check_history: "Проверьте историю перед повторной отправкой",
    photo_upload_timeout: "Фото не загрузилось за 2 минуты, ничего не отправлено",
    timed_out: "Время ожидания истекло",
    forwarding: "Пересылка…",
    forward_done: "Сообщение переслано",
    forward_done_many: "Переслано сообщений",
    marked: "Выделено",
    mark_limit: "Больше выделить нельзя, предел",
    forward_unconfirmed: "Telegram не подтвердил пересылку, проверьте чат",
    forward_protected: "Пересылка из этого чата запрещена",
    forward_forbidden: "Нет права писать",
    forward_failed: "Ошибка пересылки",
    undoing: "Удаление у всех…",
    undone: "Удалено у всех",
    undo_failed: "Не удалось удалить, проверьте чат",
    no_mention: "В выбранном сообщении нет непрочитанного упоминания",
    mention_fragile: "Голосовые, кружки и исчезающие сообщения здесь не отмечаются",
    reading_mention: "Отмечаю упоминание…",
    mention_done: "Упоминание отмечено прочитанным",
    mention_failed: "Не удалось отметить упоминание",
    enlarge: "Увеличьте окно",
    preview: " Предпросмотр ",
    editor: " Редактор ",
    reply: "↩ Ответ · ",
    attached: "📎 Фото · ",
    photo_path: "📎 Путь к фото: ",
    draft_empty: "Черновик пуст",
    folders: " Папки ",
    chat_search: " Поиск чатов ",
    forward_to: " Переслать в ",
    forward_title: " Пересылка ",
    forward_dest: "Куда",
    forward_message: "Что",
    group: "группа",
    channel: "канал",
    bot: "бот",
    no_matches: " Нет совпадений",
    in_messages: "В сообщениях",
    searching: "Поиск в сообщениях…",
    search_none: "В сообщениях ничего нет",
    search_failed: "Поиск в сообщениях не удался",
    found_message: " Найденное сообщение ",
    chats: " Чаты ",
    last_message: " Последнее сообщение ",
    folder_stats: |chats| {
        let noun = ru_plural(chats, ["чат", "чата", "чатов"]);
        format!("{chats} {noun}")
    },
    mentions_label: "упомин.",
    alerts_label: "со звуком",
    quiet_label: "тихих",
    no_messages: "Нет сообщений",
    no_chats: "Нет чатов",
    typing: "печатает…",
    draft: "Черновик  ",
    select_chat: "Выберите чат",
    remove_reaction: "✕ убрать",
    reaction: "Реакция ",
    write_message: "Написать сообщение…",
    loading: "Загрузка…",
    first_message: "Напишите первое сообщение",
    unread_divider: " Непрочитанные ",
    new_divider: " Новые ",
    hint_photo: "Esc закрыть фото",
    hint_folders: "j/k папка   l открыть   Esc назад   1-9 раздел   / поиск   n следующий чат   , настройки   q выход",
    hint_chats: "h папки   f папки   1-9 раздел   / поиск   n следующий чат   s сводка   , настройки   j/k чаты   l открыть   U прочитано/нет   M звук   t в одну строку   q выход",
    hint_search: "↑↓ выбор   Enter открыть   Esc назад   Ctrl+n/p выбор",
    hint_forward_pick: "↑↓ выбор   Enter выбрать   Esc отмена   Ctrl+n/p выбор",
    hint_forward: "F2 переслать   Esc отмена",
    hint_marked: "v выделить   y копия   F переслать   Esc снять всё   j/k история",
    hint_react: "←→ реакция   Enter выбрать   Esc отмена",
    hint_photo_post: "Enter фото   i ввод   R ответить   F переслать   e реакция   y копия   v выделить   s сводка   j/k история   n следующий чат   h чаты   u непрочитанные",
    hint_unread: "u непрочитанные   R ответить   F переслать   e реакция   y копия   v выделить   s сводка   G вниз   j/k история   i ввод   n следующий чат   h чаты",
    hint_mentions: "m прочитать упоминание   u непрочитанные   R ответить   F переслать   e реакция   y копия   v выделить   s сводка   j/k история   i ввод   n следующий чат   h чаты",
    hint_history: "i ввод   R ответить   F переслать   e реакция   y копия   v выделить   s сводка   j/k история   n следующий чат   h чаты   f папки   / поиск   r обновить",
    hint_preview: "↑↓ PgUp/PgDn прокрутка   F3/Esc править   Ctrl+E свернуть",
    hint_editor: "F2 отправить   F3 просмотр   Enter строка   ↑↓ строки   Ctrl+X без ответа   Ctrl+E/Esc свернуть",
    hint_reply: "F2 ответ   Ctrl+O фото   Enter строка   Ctrl+X снять   Ctrl+E редактор   Esc свернуть   Tab чаты",
    hint_write: "F2 отправить   Enter строка   Ctrl+E редактор   Ctrl+O фото   Ctrl+V вставить   Esc свернуть   Tab чаты",
    hint_path: "Enter прикрепить, пустой снимает   Esc отмена",
    hint_undo: "отменить",
    summary_title: " Личная сводка  ",
    risk: "▲ Риск",
    important: "◆ Важно",
    decision: "✓ Решение",
    question: "? Вопрос",
    need_ai_url: "Выберите ИИ-провайдера и модель в настройках: клавиша , в списке чатов.",
    need_ai_model: "Задайте модель в настройках или в TGTUI_AI_MODEL",
    bad_ai_url: "Нужен базовый HTTPS URL без ключа и параметров. HTTP разрешён только для localhost.",
    bad_ai_model: "Проверьте модель в настройках или в TGTUI_AI_MODEL",
    api_http: "API вернул HTTP",
    api_too_big: "Слишком большой ответ API",
    api_no_text: "Нет текста в ответе API",
    api_empty: "Пустой ответ API",
    nothing_to_summarize: "Нет доступных текстовых сообщений для сводки",
    no_summary_path: "Нет пути для сводки",
    summary_header: |head, unread, count| {
        let scope = if unread {
            "Непрочитанные"
        } else {
            "Последние"
        };
        format!("{head}  ·  {scope}  ·  сообщений {count}")
    },
    no_summary: |limit, chars| {
        format!(
            "Сводки пока нет.\n\nr   Последние сообщения\nu   Непрочитанные\n\nДо {limit} сообщений и {chars} символов. Сводка останется на этом устройстве."
        )
    },
    summary_consent: |url, model, unread, limit, chars| {
        let scope = if unread {
            "Непрочитанные"
        } else {
            "Последние сообщения"
        };
        format!(
            "{url}\n{model}\n\n{scope} · до {limit} последних сообщений, максимум {chars} символов.\n\nAPI получит тексты и подписи с номерами авторов. В тексте могут остаться личные данные. Провайдер может сохранить запрос и ответ.\n\nГотовая сводка заменит предыдущую только на этом устройстве. В Telegram ничего не публикуется."
        )
    },
    hint_consent: "y подтвердить передачу в API   Esc отменить",
    hint_notice: "Esc назад   j/k прокрутка",
    hint_summary: "r последние   u непрочитанные   j/k прокрутка   Esc назад",
    hint_abort: "Esc прервать",
    settings_title: " Настройки ",
    settings_heads: ["Интерфейс", "ИИ для сводок чатов"],
    settings_rows: [
        ("Язык", "Авто — по локали системы."),
        (
            "Звук",
            "Сигнал терминала о новых сообщениях в чатах с включёнными уведомлениями.",
        ),
        (
            "Чаты в одну строку",
            "Скрывает последние сообщения, и на экран помещается больше чатов.",
        ),
        (
            "Провайдер",
            "У каждого сервера свои модель и ключ. Сообщения передаются, только когда вы подтвердите сводку.",
        ),
        (
            "Адрес сервера",
            "Любой API, совместимый с OpenAI. Пустой адрес удаляет сервер вместе с ключом.",
        ),
        ("Модель", "Имя модели точно как у провайдера."),
        (
            "Ключ API",
            "Хранится открытым текстом в config.json, доступном только вам. Локальным моделям обычно не нужен.",
        ),
    ],
    hint_settings: "j/k выбор   Enter изменить   h/l назад, вперёд   Esc закрыть",
    hint_settings_edit: "Enter сохранить   Esc отмена   Ctrl+V вставить   Ctrl+U очистить",
    on: "вкл",
    off: "выкл",
    auto: "авто",
    not_set: "не задано",
    set_by: "Задано переменной",
    own_server: "свой сервер",
    pick_provider: "Сначала выберите провайдера или введите адрес сервера",
    server_changed: "Сервер изменён вне этого экрана, ничего не сохранено. Проверьте его и повторите.",
    preparing: "Готовлю сводку…",
    save_failed: "Не удалось сохранить сводку",
    error: "Ошибка",
    aborted: "Запрос прерван. Уже переданные данные отозвать нельзя.",
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn locale_names() {
        for ru in [
            "ru",
            "RU",
            "ru_RU.UTF-8",
            "ru-RU",
            "ru_UA",
            "ru@latin",
            " ru_RU ",
        ] {
            assert_eq!(Lang::parse(ru), Lang::Ru, "{ru}");
        }
        for en in [
            "en_US.UTF-8",
            "C",
            "POSIX",
            "C.UTF-8",
            "rus",
            "uk_UA",
            "de-RU",
        ] {
            assert_eq!(Lang::parse(en), Lang::En, "{en}");
        }
    }

    #[test]
    fn locale_precedence() {
        let detect = |vars: &[(&str, &str)]| {
            Lang::detect(|name| {
                (vars.iter())
                    .find(|(n, _)| *n == name)
                    .map(|(_, v)| v.to_string())
            })
        };
        assert_eq!(detect(&[]), Lang::En);
        assert_eq!(detect(&[("LANG", "ru_RU.UTF-8")]), Lang::Ru);
        assert_eq!(
            detect(&[("LC_MESSAGES", "ru"), ("LANG", "en_US")]),
            Lang::Ru
        );
        assert_eq!(
            detect(&[("LC_ALL", "C"), ("LC_MESSAGES", "ru_RU")]),
            Lang::En
        );
        assert_eq!(detect(&[("LC_ALL", "ru-RU"), ("LANG", "C")]), Lang::Ru);
        let all = [("LC_ALL", "ru_RU"), ("LC_MESSAGES", "ru"), ("LANG", "ru")];
        assert_eq!(
            detect(&[[("TGTUI_LANG", "en")].as_slice(), &all].concat()),
            Lang::En
        );
        assert_eq!(detect(&[("TGTUI_LANG", "ru"), ("LC_ALL", "C")]), Lang::Ru);
        // Empty values are skipped, not taken as English.
        let empty = [("TGTUI_LANG", ""), ("LC_ALL", " "), ("LC_MESSAGES", "")];
        assert_eq!(
            detect(&[empty.as_slice(), &[("LANG", "ru_RU")]].concat()),
            Lang::Ru
        );
        assert_eq!(detect(&[("LANG", "POSIX")]), Lang::En);
    }

    #[test]
    fn plurals_and_hints() {
        let stats = |lang: Lang, n| (lang.text().folder_stats)(n);
        assert_eq!(stats(Lang::Ru, 1), "1 чат");
        assert_eq!(stats(Lang::Ru, 3), "3 чата");
        assert_eq!(stats(Lang::Ru, 11), "11 чатов");
        assert_eq!(stats(Lang::Ru, 21), "21 чат");
        assert_eq!(stats(Lang::En, 1), "1 chat");
        assert_eq!(stats(Lang::En, 5), "5 chats");
        // The footer splits hints into `key action` pairs.
        for text in [&EN, &RU] {
            for hint in [
                text.hint_photo,
                text.hint_chats,
                text.hint_search,
                text.hint_forward_pick,
                text.hint_forward,
                text.hint_marked,
                text.hint_react,
                text.hint_photo_post,
                text.hint_unread,
                text.hint_mentions,
                text.hint_history,
                text.hint_preview,
                text.hint_editor,
                text.hint_reply,
                text.hint_write,
                text.hint_path,
            ] {
                assert!(hint.split("   ").all(|pair| pair.split_once(' ').is_some()));
            }
            // 80 columns minus the ` INSERT ` label and padding show the reply keys.
            let shown = text.hint_reply.find("   Esc").unwrap();
            assert!(text.hint_reply[..shown].chars().count() <= 70);
        }
    }

    #[test]
    fn narrow_warning_fits() {
        // The app shows it below 16 columns.
        for text in [&EN, &RU] {
            assert!(text.enlarge.chars().count() <= 14, "{}", text.enlarge);
        }
    }

    #[test]
    fn test_threads_switch_language() {
        assert_eq!(lang(), Lang::Ru);
        {
            let _en = scoped(Lang::En);
            assert_eq!(t().you, "You");
        }
        assert_eq!(t().you, "Вы");
    }
}
