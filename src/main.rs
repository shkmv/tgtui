mod folders;
mod photo;
mod picker;
mod summary;
mod ui;

use crossterm::{
    event::{self, Event, KeyCode as K, KeyModifiers as Mod},
    execute,
};
use grammers_client::{
    Client, SenderPool, SignInError,
    media::Media,
    message::Message,
    peer::{Dialog, Peer},
    tl,
};
use grammers_session::{
    storages::SqliteSession,
    types::{PeerKind, PeerRef},
};
use ratatui::DefaultTerminal;
use std::{
    collections::HashMap,
    env, fs, io,
    os::unix::fs::{DirBuilderExt, PermissionsExt},
    path::PathBuf,
    sync::Arc,
    time::Duration,
};
use tokio::time::{Instant, timeout};
use unicode_segmentation::UnicodeSegmentation;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;

fn data_dir() -> Result<PathBuf> {
    Ok(PathBuf::from(env::var("HOME")?).join(".local/share/tgtui"))
}

async fn login() -> Result<Client> {
    let id: i32 = env::var("TG_ID")
        .map_err(|_| "Задайте TG_ID из my.telegram.org/apps")?
        .parse()?;
    let dir = data_dir()?;
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&dir)?;
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o700))?;
    let session = Arc::new(SqliteSession::open(dir.join("telegram.session")).await?);
    let SenderPool { runner, handle, .. } = SenderPool::new(session, id);
    let client = Client::new(handle);
    tokio::spawn(runner.run());
    if !client.is_authorized().await? {
        let hash = match env::var("TG_HASH") {
            Ok(hash) => hash,
            Err(_) => rpassword::prompt_password("API hash с my.telegram.org/apps (ввод скрыт): ")?,
        };
        let phone = rpassword::prompt_password("Телефон с кодом страны (ввод скрыт): ")?;
        let token = client.request_login_code(phone.trim(), hash.trim()).await?;
        let code = rpassword::prompt_password("Код Telegram: ")?;
        match client.sign_in(&token, code.trim()).await {
            Err(SignInError::PasswordRequired(token)) => {
                let password = rpassword::prompt_password("Пароль 2FA: ")?;
                client.check_password(token, password).await?;
            }
            result => {
                result?;
            }
        }
    }
    Ok(client)
}

/// Drops terminal control characters but keeps line breaks.
fn printable(c: &char) -> bool {
    !c.is_control() || *c == '\n'
}

fn clean(s: &str) -> String {
    s.chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect()
}

fn name(peer: &Peer) -> String {
    match peer {
        Peer::User(user) => clean(&user.full_name()),
        _ => clean(peer.name().unwrap_or_default()),
    }
}

#[derive(Clone)]
struct Reaction {
    emoji: String,
    custom: Option<i64>,
    count: i32,
    mine: bool,
}

fn reactions(m: &Message) -> Vec<Reaction> {
    use tl::enums::{Message as Raw, MessageReactions, Reaction as Kind, ReactionCount};
    let Some(MessageReactions::Reactions(summary)) = (match &m.raw {
        Raw::Message(m) => m.reactions.as_ref(),
        Raw::Service(m) => m.reactions.as_ref(),
        Raw::Empty(_) => None,
    }) else {
        return Vec::new();
    };
    summary
        .results
        .iter()
        .filter_map(|ReactionCount::Count(item)| {
            if item.count <= 0 {
                return None;
            }
            let (emoji, custom) = match &item.reaction {
                Kind::Empty => return None,
                Kind::Emoji(e) => (clean(&e.emoticon), None),
                Kind::Paid => ("⭐".into(), None),
                Kind::CustomEmoji(e) => ("✦".into(), Some(e.document_id)),
            };
            Some(Reaction {
                emoji,
                custom,
                count: item.count,
                mine: item.chosen_order.is_some(),
            })
        })
        .collect()
}

fn forward_label(mut m: Message) -> Option<String> {
    let tl::enums::MessageFwdHeader::Header(header) = m.forward_header()?;
    let mut source = header.from_name;
    if let Some(id) = header.from_id
        && let tl::enums::Message::Message(raw) = &mut m.raw
    {
        // grammers exposes its peer cache only through accessors on the owned message.
        raw.from_id = Some(id);
        source = m.sender().map(name).filter(|s| !s.is_empty()).or(source);
    }
    let source = source.or(header.post_author).or(header.saved_from_name);
    Some(match source {
        Some(s) if !s.trim().is_empty() => format!("↪ Переслано · {}", clean(&s)),
        _ => "↪ Переслано".into(),
    })
}

#[derive(Clone)]
struct Post {
    id: i32,
    forward: Option<String>,
    reactions: Vec<Reaction>,
    sender: String,
    out: bool,
    date: jiff::Timestamp,
    text: String,
    photo: Option<Media>,
    preview: Option<image::DynamicImage>,
}

impl From<Message> for Post {
    fn from(m: Message) -> Self {
        let media = m.media();
        let mut text = match &media {
            Some(media) if photo::supported(media) => "▧ Фото  ".to_owned(),
            Some(Media::WebPage(_)) | None if !m.text().is_empty() => String::new(),
            Some(Media::Sticker(s)) => format!("Стикер  {}  ", clean(s.emoji())),
            Some(Media::Document(d)) => clean(d.name().unwrap_or("Файл")),
            Some(Media::Poll(p)) => {
                let tl::enums::TextWithEntities::Entities(question) = p.question();
                format!("Опрос  {}", clean(&question.text))
            }
            Some(_) => "Вложение  ".to_owned(),
            None if m.forward_header().is_some() => "Содержимое недоступно".to_owned(),
            None => "Событие".to_owned(),
        };
        if !text.is_empty() && !text.ends_with(' ') && !m.text().is_empty() {
            text.push('\n');
        }
        text.extend(m.text().chars().filter(printable));
        Self {
            id: m.id(),
            sender: if m.outgoing() {
                "Вы".into()
            } else {
                m.sender().map(name).unwrap_or_default()
            },
            out: m.outgoing(),
            date: m.date(),
            text,
            preview: media
                .as_ref()
                .filter(|m| photo::supported(m))
                .and_then(photo::preview),
            photo: media.filter(photo::supported),
            reactions: reactions(&m),
            forward: forward_label(m),
        }
    }
}

#[derive(Default)]
struct Draft {
    text: String,
    cursor: usize,
}
impl Draft {
    fn insert(&mut self, text: &str) {
        self.text.insert_str(self.cursor, text);
        self.cursor += text.len();
    }
    fn key(&mut self, key: K) {
        let left = self.text[..self.cursor]
            .grapheme_indices(true)
            .next_back()
            .map_or(0, |(i, _)| i);
        let right = self.cursor
            + self.text[self.cursor..]
                .graphemes(true)
                .next()
                .map_or(0, str::len);
        match key {
            K::Left => self.cursor = left,
            K::Right => self.cursor = right,
            K::Home => self.cursor = 0,
            K::End => self.cursor = self.text.len(),
            K::Backspace => {
                self.text.drain(left..self.cursor);
                self.cursor = left;
            }
            K::Delete => {
                self.text.drain(self.cursor..right);
            }
            K::Char(c) if !c.is_control() => self.insert(&c.to_string()),
            _ => {}
        }
    }
}

struct Chat {
    info: folders::Info,
    peer: PeerRef,
    title: String,
    unread: i32,
    read_until: i32,
    last: Option<Post>,
    draft: Draft,
}
impl Chat {
    fn from_dialog(d: Dialog) -> Option<Self> {
        let title = name(d.peer());
        let (unread, read_until) = match &d.raw {
            tl::enums::Dialog::Dialog(d) => (d.unread_count, d.read_inbox_max_id),
            _ => (0, 0),
        };
        Some(Self {
            info: folders::Info::new(d.peer(), &d.raw)?,
            peer: d.peer_ref(),
            title: if title.trim().is_empty() {
                "Без имени".into()
            } else {
                title
            },
            unread,
            read_until,
            last: d.last_message.map(Post::from),
            draft: Draft::default(),
        })
    }
}

struct Receipt {
    peer: PeerRef,
    max_id: i32,
    remaining: i32,
    marked: bool,
}

impl Receipt {
    async fn send(self, client: Client) -> Result<Self> {
        let peer = self.peer;
        let max_id = self.max_id;
        if max_id > 0 {
            if peer.id.kind() == PeerKind::Channel {
                client
                    .invoke(&tl::functions::channels::ReadHistory {
                        channel: peer.into(),
                        max_id,
                    })
                    .await?;
            } else {
                client
                    .invoke(&tl::functions::messages::ReadHistory {
                        peer: peer.into(),
                        max_id,
                    })
                    .await?;
            }
        }
        if self.marked {
            client
                .invoke(&tl::functions::messages::MarkDialogUnread {
                    unread: false,
                    parent_peer: None,
                    peer: tl::types::InputDialogPeer { peer: peer.into() }.into(),
                })
                .await?;
        }
        Ok(self)
    }
}

const PAGE: usize = 50;

#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum Load {
    #[default]
    Open,
    Latest,
    After(i32),
}

struct Batch {
    posts: Vec<Post>,
    more: bool,
    /// Custom emoji alt texts; "✦" marks ids Telegram answered without one.
    emoji: HashMap<i64, String>,
}

async fn latest(client: &Client, peer: PeerRef) -> Result<Vec<Post>> {
    let mut iter = client.iter_messages(peer).limit(PAGE);
    let mut posts = Vec::new();
    while let Some(m) = iter.next().await? {
        posts.push(m.into())
    }
    Ok(posts)
}

async fn history(
    client: Client,
    peer: PeerRef,
    load: Load,
    unread: i32,
    read_until: i32,
    mut known: HashMap<i64, String>,
) -> Result<Batch> {
    let mut posts: Vec<Post> = Vec::new();
    let mut after = match load {
        Load::After(id) => Some(id),
        Load::Open if unread >= PAGE as i32 => Some(read_until),
        _ => None,
    };
    if after.is_none() {
        posts = latest(&client, peer).await?;
        if load == Load::Open
            && unread > 0
            && posts.len() == PAGE
            && posts.last().is_some_and(|p| p.id > read_until)
        {
            after = Some(read_until);
        }
    }
    let mut more = false;
    if let Some(id) = after {
        let mut iter = client.iter_messages(peer).offset_id(id).reverse(true);
        posts.clear();
        while let Some(m) = iter.next().await? {
            if m.id() <= id || (load == Load::Open && posts.is_empty() && m.outgoing()) {
                continue;
            }
            if posts.len() == PAGE {
                more = true;
                break;
            }
            posts.push(m.into());
        }
        posts.reverse();
        if posts.is_empty() && load == Load::Open {
            posts = latest(&client, peer).await?;
        }
    }
    let mut ids: Vec<_> = posts
        .iter()
        .flat_map(|p| &p.reactions)
        .filter_map(|r| r.custom)
        .filter(|id| !known.contains_key(id))
        .collect();
    ids.sort_unstable();
    ids.dedup();
    for batch in ids.chunks(100) {
        let request = tl::functions::messages::GetCustomEmojiDocuments {
            document_id: batch.to_vec(),
        };
        let Ok(Ok(docs)) = timeout(Duration::from_secs(2), client.invoke(&request)).await else {
            break;
        };
        for &id in batch {
            known.insert(id, "✦".into());
        }
        for doc in docs {
            if let tl::enums::Document::Document(d) = doc {
                for attr in d.attributes {
                    if let tl::enums::DocumentAttribute::CustomEmoji(e) = attr
                        && !e.alt.is_empty()
                    {
                        known.insert(d.id, clean(&e.alt));
                    }
                }
            }
        }
    }
    for reaction in posts.iter_mut().flat_map(|p| &mut p.reactions) {
        if let Some(emoji) = reaction.custom.and_then(|id| known.get(&id)) {
            reaction.emoji.clone_from(emoji);
        }
    }
    Ok(Batch {
        posts,
        more,
        emoji: known,
    })
}

#[derive(Default, PartialEq, Eq, Clone, Copy)]
enum Focus {
    #[default]
    Chats,
    Search,
    History,
    Write,
}
#[derive(Default)]
struct App {
    chats: Vec<Chat>,
    folders: Vec<folders::Folder>,
    folder: usize,
    filters: Vec<tl::enums::DialogFilter>,
    more: Option<tokio::task::JoinHandle<Result<Vec<Chat>>>>,
    /// The `more` job holds a full refresh that replaces `chats` instead of extending it.
    replace: bool,
    first: usize,
    picker: picker::Picker,
    focus: Focus,
    posts: Option<Vec<Post>>,
    load: Load,
    unread_id: Option<i32>,
    selected: usize,
    bottom: usize,
    receipt: Option<Receipt>,
    scroll: u16,
    image: Option<image::DynamicImage>,
    status: String,
    pending_g: bool,
    summaries: PathBuf,
    emoji: HashMap<i64, String>,
}

impl App {
    fn index(&self) -> Option<usize> {
        let folder = self.folders.get(self.folder)?;
        folder.rows.get(folder.row).copied()
    }
    fn chat_position(&self) -> Option<(grammers_session::types::PeerId, i32, i32)> {
        let chat = &self.chats[self.index()?];
        Some((chat.peer.id, chat.read_until, chat.unread))
    }
    fn visible_receipt(&self, end: usize) -> Option<Receipt> {
        let chat = &self.chats[self.index()?];
        let posts = self.posts.as_ref()?;
        let incoming = |p: &&Post| !p.out && p.id > chat.read_until;
        let max_id = posts[self.bottom..end]
            .iter()
            .find(incoming)
            .map_or(0, |p| p.id);
        if max_id == 0 && !chat.info.marked {
            return None;
        }
        let remaining = if max_id == 0 {
            chat.unread
        } else if self.load == Load::Latest {
            posts[..self.bottom].iter().filter(incoming).count() as i32
        } else {
            (chat.unread - posts[self.bottom..].iter().filter(incoming).count() as i32).max(0)
        };
        Some(Receipt {
            peer: chat.peer,
            max_id,
            remaining,
            marked: chat.info.marked,
        })
    }

    fn confirm_read(&mut self, receipt: Receipt) {
        let Some(chat) = self.chats.iter_mut().find(|c| c.peer.id == receipt.peer.id) else {
            return;
        };
        let was_unread = chat.unread();
        if receipt.max_id > chat.read_until {
            chat.read_until = receipt.max_id;
            chat.unread = receipt.remaining;
        }
        if receipt.marked {
            chat.info.marked = false;
        }
        if was_unread != chat.unread() {
            self.update_folders();
        }
    }

    fn apply_history(&mut self, mut batch: Batch) {
        let Some(i) = self.index() else { return };
        let chat = &mut self.chats[i];
        if !batch.more
            && let Some(post) = batch.posts.first()
        {
            chat.last = Some(post.clone());
        }
        if self.load == Load::Open {
            self.unread_id = None;
            if chat.unread > 0
                && let Some(pos) = batch
                    .posts
                    .iter()
                    .rposition(|p| !p.out && p.id > chat.read_until)
            {
                self.unread_id = Some(batch.posts[pos].id);
                self.selected = pos;
            }
        }
        if matches!(self.load, Load::After(_))
            && let Some(previous) = self.posts.take()
        {
            self.selected += batch.posts.len();
            batch.posts.extend(previous.into_iter().take(PAGE));
        }
        self.load = if batch.more {
            Load::After(batch.posts[0].id)
        } else {
            Load::Latest
        };
        self.posts = Some(batch.posts);
    }
    fn jump(&mut self, load: Load) {
        self.load = load;
        self.posts = None;
        self.selected = 0;
        self.bottom = 0;
        self.scroll = 0;
    }
    fn rebuild_folders(&mut self, previous: Option<&[Chat]>) {
        let active = self.folders.get(self.folder).map_or(0, |f| f.id);
        let mut folders = folders::build(&self.chats, &self.filters);
        let old_chats = previous.unwrap_or(&self.chats);
        for folder in &mut folders {
            if let Some(old) = self.folders.iter().find(|f| f.id == folder.id)
                && let Some(&index) = old.rows.get(old.row)
            {
                folder.row = folder
                    .rows
                    .iter()
                    .position(|&i| self.chats[i].peer.id == old_chats[index].peer.id)
                    .unwrap_or(0);
            }
        }
        self.folder = folders.iter().position(|f| f.id == active).unwrap_or(0);
        self.folders = folders;
    }
    fn set_chats(&mut self, chats: Vec<Chat>) {
        let previous = std::mem::replace(&mut self.chats, chats);
        self.rebuild_folders(Some(&previous));
        let mut drafts: HashMap<_, _> = previous
            .into_iter()
            .filter(|c| !c.draft.text.is_empty())
            .map(|c| (c.peer.id, c.draft))
            .collect();
        for chat in &mut self.chats {
            if let Some(draft) = drafts.remove(&chat.peer.id) {
                chat.draft = draft
            }
        }
    }
    fn update_folders(&mut self) {
        let current = self.index();
        let selected_folder = if self.focus == Focus::Search && self.picker.folders {
            self.picker.current().map(|hit| self.folders[hit.index].id)
        } else {
            None
        };
        self.rebuild_folders(None);
        // A read filter may drop the open chat. Keep its history and draft paired with it.
        if let Some(i) = current
            && self.index() != current
        {
            self.folder = 0;
            self.folders[0].row = i;
            self.first = 0;
        }
        if self.focus == Focus::Search {
            let old = self.picker.current().map(|hit| hit.index);
            self.picker.update(&self.chats, &self.folders);
            self.picker.selected = self
                .picker
                .hits
                .iter()
                .position(|hit| match selected_folder {
                    Some(id) => self.folders[hit.index].id == id,
                    None => Some(hit.index) == old,
                })
                .unwrap_or(0);
        }
    }
    async fn dialogs(&mut self, client: &Client) -> Result<()> {
        let mut iter = client.iter_dialogs();
        let mut chats = Vec::new();
        let mut seen = std::collections::HashSet::new();
        let initial = self.folders.is_empty();
        // A refresh keeps the current list on screen and loads every dialog in the background.
        while initial && let Some(d) = iter.next().await? {
            if let Some(chat) = Chat::from_dialog(d)
                && seen.insert(chat.peer.id)
            {
                chats.push(chat)
            }
            if chats.len() == 100 {
                break;
            }
        }
        match timeout(
            Duration::from_secs(4),
            client.invoke(&tl::functions::messages::GetDialogFilters {}),
        )
        .await
        {
            Ok(Ok(tl::enums::messages::DialogFilters::Filters(data))) => {
                self.filters = data.filters
            }
            _ => self.status = "Папки Telegram недоступны · r повторить".into(),
        }
        if let Some(job) = self.more.take() {
            job.abort()
        }
        self.replace = !initial;
        if !initial || chats.len() == 100 {
            self.more = Some(tokio::spawn(async move {
                let mut more = Vec::new();
                while let Some(d) = iter.next().await? {
                    if let Some(chat) = Chat::from_dialog(d)
                        && seen.insert(chat.peer.id)
                    {
                        more.push(chat)
                    }
                }
                Ok(more)
            }));
        }
        if initial {
            self.set_chats(chats)
        } else {
            self.update_folders()
        }
        Ok(())
    }
    fn switch_folder(&mut self, index: usize) {
        self.folder = index;
        self.first = 0;
        self.focus = Focus::Chats;
    }
    fn navigate(&mut self, key: K) {
        let list = matches!(self.focus, Focus::Chats | Focus::Search);
        let (pos, len) = if list {
            let folder = &mut self.folders[self.folder];
            (&mut folder.row, folder.rows.len())
        } else {
            (&mut self.selected, self.posts.as_ref().map_or(0, Vec::len))
        };
        let last = len.saturating_sub(1);
        match (list, key) {
            (true, K::Home) | (false, K::End) => *pos = 0,
            (true, K::End) | (false, K::Home) => *pos = last,
            (true, K::Down) | (false, K::Up) => *pos = (*pos + 1).min(last),
            (true, K::Up) | (false, K::Down) => *pos = pos.saturating_sub(1),
            _ => return,
        }
        self.scroll = 0;
    }
    fn normal_key(&mut self, key: K) -> K {
        let pending = std::mem::take(&mut self.pending_g);
        if self.image.is_some() || matches!(self.focus, Focus::Write | Focus::Search) {
            return key;
        }
        match key {
            K::Char('j' | 'о') => K::Down,
            K::Char('k' | 'л') => K::Up,
            K::Char('h' | 'р') => K::Left,
            K::Char('l' | 'д') => K::Right,
            K::Char('g' | 'п') if pending => K::Home,
            K::Char('g' | 'п') => {
                self.pending_g = true;
                K::Null
            }
            K::Char('G' | 'П') => K::End,
            K::Char('ш') => K::Char('i'),
            K::Char('ф') => K::Char('a'),
            K::Char('к') => K::Char('r'),
            K::Char('й') => K::Char('q'),
            _ => key,
        }
    }
    async fn key(&mut self, client: &Client, key: K) -> Result<()> {
        self.status.clear();
        if self.image.is_some() {
            if matches!(key, K::Esc | K::Enter | K::Char('q')) {
                self.image = None
            }
            return Ok(());
        }
        let index = self.index();
        if matches!(self.focus, Focus::Chats | Focus::History) {
            match key {
                K::Char('/' | ' ' | 'f' | 'а') => {
                    self.picker.open(
                        self.focus,
                        matches!(key, K::Char('f' | 'а')),
                        &self.chats,
                        &self.folders,
                    );
                    if self.picker.folders {
                        self.picker.selected = self.folder;
                    }
                    self.focus = Focus::Search;
                    return Ok(());
                }
                K::Char('[' | ']' | 'х' | 'ъ') => {
                    let len = self.folders.len();
                    let step = if matches!(key, K::Char('[' | 'х')) {
                        len - 1
                    } else {
                        1
                    };
                    self.switch_folder((self.folder + step) % len);
                    return Ok(());
                }
                K::Char('i' | 'a') if let Some(i) = index => {
                    if key == K::Char('a') {
                        self.chats[i].draft.key(K::End)
                    }
                    self.focus = Focus::Write;
                    return Ok(());
                }
                _ => {}
            }
        }
        match self.focus {
            Focus::Write => {
                let chat = &mut self.chats[index.unwrap()];
                match key {
                    K::Esc => self.focus = Focus::History,
                    K::Tab => self.focus = Focus::Chats,
                    K::Enter if !chat.draft.text.trim().is_empty() => {
                        if chat.draft.text.chars().count() > 4096 {
                            return Err("Максимум 4096 символов".into());
                        }
                        let sent = client
                            .send_message(chat.peer, chat.draft.text.clone())
                            .await?;
                        chat.last = Some(sent.clone().into());
                        if matches!(self.load, Load::After(_)) {
                            self.posts = None
                        }
                        self.load = Load::Latest;
                        let posts = self.posts.get_or_insert_default();
                        posts.insert(0, sent.into());
                        posts.truncate(PAGE);
                        self.selected = 0;
                        self.scroll = 0;
                        chat.draft = Draft::default();
                        self.focus = Focus::History;
                    }
                    _ => chat.draft.key(key),
                }
            }
            Focus::Search => match key {
                K::Esc => self.focus = self.picker.previous,
                K::Enter if let Some(hit) = self.picker.current() => {
                    let i = hit.index;
                    if self.picker.folders {
                        self.switch_folder(i);
                    } else {
                        if let Some(pos) =
                            self.folders[self.folder].rows.iter().position(|&j| j == i)
                        {
                            self.folders[self.folder].row = pos;
                        } else {
                            self.switch_folder(0);
                            self.folders[0].row = i;
                        }
                        self.focus = Focus::History;
                    }
                }
                _ => self.picker.key(key, &self.chats, &self.folders),
            },
            Focus::Chats => match key {
                K::Enter | K::Right | K::Tab if index.is_some() => self.focus = Focus::History,
                K::Char('r') | K::F(5) => self.dialogs(client).await?,
                _ => self.navigate(key),
            },
            Focus::History => match key {
                K::Esc | K::Left | K::Tab => self.focus = Focus::Chats,
                K::PageDown if self.posts.as_ref().is_some_and(|p| !p.is_empty()) => {
                    self.scroll = self.scroll.saturating_add(1)
                }
                K::PageUp => self.scroll = self.scroll.saturating_sub(1),
                K::Enter if let Some(posts) = &self.posts => {
                    if let Some(media) = posts.get(self.selected).and_then(|p| p.photo.clone()) {
                        match photo::load(client, media).await {
                            Ok(image) => {
                                let post = &mut self.posts.as_mut().unwrap()[self.selected];
                                post.preview = Some(image.thumbnail(96, 96));
                                self.image = Some(image);
                            }
                            Err(e) => {
                                self.image = posts[self.selected].preview.clone();
                                self.status = if self.image.is_some() {
                                    format!("Только миниатюра · {e}")
                                } else {
                                    format!("Ошибка фото · {e}")
                                };
                            }
                        }
                    } else {
                        self.focus = Focus::Write
                    }
                }
                K::Char('r') | K::F(5) => self.jump(Load::Latest),
                K::End if self.load != Load::Latest => self.jump(Load::Latest),
                K::Char('u' | 'г') => {
                    if let Some(pos) = self
                        .posts
                        .as_ref()
                        .and_then(|posts| posts.iter().position(|p| Some(p.id) == self.unread_id))
                    {
                        self.selected = pos;
                        self.bottom = 0;
                        self.scroll = 0;
                    } else if self.chats[index.unwrap()].unread > 0 {
                        self.jump(Load::Open);
                    } else {
                        self.status = "Нет непрочитанных сообщений".into();
                    }
                }
                _ => self.navigate(key),
            },
        }
        Ok(())
    }
    async fn run(&mut self, terminal: &mut DefaultTerminal, client: Client) -> Result<()> {
        let mut task: Option<tokio::task::JoinHandle<Result<Batch>>> = None;
        let mut next = Instant::now();
        let mut native = false;
        let mut reading: Option<tokio::task::JoinHandle<Result<Receipt>>> = None;
        let mut retry = Instant::now();
        'draw: loop {
            if native {
                photo::clear_kitty()?;
            }
            let size = self.image.as_ref().and_then(|_| photo::kitty_size());
            native = size.is_some();
            terminal.draw(|f| self.draw_frame(f, native))?;
            if let (Some(image), Some(size)) = (&self.image, size) {
                photo::kitty(&mut io::stdout().lock(), image, size)?;
            }
            if reading.is_none()
                && Instant::now() >= retry
                && let Some(receipt) = self.receipt.take()
            {
                let client = client.clone();
                reading = Some(tokio::spawn(async move {
                    timeout(Duration::from_secs(30), receipt.send(client)).await?
                }));
            }
            while !event::poll(Duration::from_millis(50))? {
                if reading.as_ref().is_some_and(|job| job.is_finished()) {
                    match reading.take().unwrap().await? {
                        Ok(receipt) => self.confirm_read(receipt),
                        Err(e) => {
                            self.status = format!("Ошибка отметки прочтения · {e}");
                            retry = Instant::now() + Duration::from_secs(10);
                        }
                    }
                    continue 'draw;
                }
                if self.more.as_ref().is_some_and(|job| job.is_finished()) {
                    let replace = std::mem::take(&mut self.replace);
                    match self.more.take().unwrap().await? {
                        Ok(chats) if replace => {
                            let old = self.chat_position();
                            self.set_chats(chats);
                            if old != self.chat_position() {
                                if let Some(job) = task.take() {
                                    job.abort()
                                }
                                self.unread_id = None;
                                self.jump(Load::Open);
                            }
                        }
                        Ok(more) if !more.is_empty() => {
                            self.chats.extend(more);
                            self.update_folders();
                        }
                        Err(e) => self.status = format!("Не все чаты загружены · {e}"),
                        _ => {}
                    }
                    continue 'draw;
                }
                if let Some(job) = &task
                    && job.is_finished()
                {
                    let result = task.take().unwrap().await?;
                    if let Ok(batch) = &result {
                        self.emoji.clone_from(&batch.emoji)
                    }
                    if self.focus != Focus::Search
                        && self.selected == 0
                        && self.scroll == 0
                        && self.image.is_none()
                    {
                        match result {
                            Ok(batch) => self.apply_history(batch),
                            Err(e) => self.status = e.to_string(),
                        }
                    }
                    next = if self.focus == Focus::Search
                        || matches!(self.load, Load::After(_)) && self.status.is_empty()
                    {
                        Instant::now()
                    } else {
                        Instant::now() + Duration::from_secs(10)
                    };
                    continue 'draw;
                }
                if let Some(i) = self.index()
                    && self.focus != Focus::Search
                    && task.is_none()
                    && self.selected == 0
                    && self.scroll == 0
                    && self.image.is_none()
                    && Instant::now() >= next
                    && (terminal.size()?.width >= ui::SPLIT
                        || matches!(self.focus, Focus::History | Focus::Write))
                {
                    let known = self.emoji.clone();
                    let chat = &self.chats[i];
                    let request = history(
                        client.clone(),
                        chat.peer,
                        self.load,
                        chat.unread,
                        chat.read_until,
                        known,
                    );
                    task = Some(tokio::spawn(async move {
                        timeout(Duration::from_secs(30), request).await?
                    }));
                }
            }
            let old = self.chat_position();
            let key = match event::read()? {
                Event::Key(k) if k.kind != event::KeyEventKind::Release => {
                    let code = if k.modifiers.contains(Mod::CONTROL) && self.image.is_none() {
                        match (self.focus, k.code) {
                            (Focus::Search, K::Char('n' | 'j')) => K::Down,
                            (Focus::Search, K::Char('p' | 'k')) => K::Up,
                            (Focus::Chats | Focus::History, K::Char('p')) => K::Char('/'),
                            // Unbound Ctrl+letter must not type or trigger the plain letter.
                            (_, K::Char(_)) => K::Null,
                            (_, key) => key,
                        }
                    } else {
                        self.normal_key(k.code)
                    };
                    if k.modifiers.contains(Mod::CONTROL) && k.code == K::Char('c')
                        || matches!(self.focus, Focus::Chats | Focus::History)
                            && self.image.is_none()
                            && code == K::Char('q')
                    {
                        return Ok(());
                    }
                    code
                }
                Event::Paste(text) => {
                    let text: String = text.chars().filter(printable).collect();
                    match self.focus {
                        Focus::Write => {
                            let i = self.index().unwrap();
                            self.chats[i].draft.insert(&text);
                        }
                        Focus::Search => {
                            self.picker.query.insert(&clean(&text));
                            self.picker.update(&self.chats, &self.folders);
                        }
                        _ => {}
                    }
                    K::Null
                }
                _ => continue,
            };
            if matches!(key, K::Char('s' | 'ы'))
                && matches!(self.focus, Focus::History | Focus::Chats)
                && self.image.is_none()
                && let Some(i) = self.index()
            {
                self.status = "Открываю личную сводку…".into();
                terminal.draw(|f| self.draw(f))?;
                self.status =
                    match summary::open(terminal, &client, &self.summaries, &self.chats[i]).await {
                        Ok(()) => String::new(),
                        Err(e) => e.to_string(),
                    };
                continue;
            }
            let old_load = self.load;
            let sending = self.focus == Focus::Write && key == K::Enter;
            let refresh = self.image.is_none()
                && matches!(self.focus, Focus::History | Focus::Chats)
                && matches!(key, K::Char('r') | K::F(5));
            if self.image.is_none() {
                self.status = if sending {
                    "Отправка…"
                } else if refresh {
                    "Обновление…"
                } else if self.focus == Focus::History
                    && key == K::Enter
                    && self
                        .posts
                        .as_ref()
                        .and_then(|p| p.get(self.selected))
                        .is_some_and(|p| p.photo.is_some())
                {
                    "Загрузка фото…"
                } else {
                    ""
                }
                .into();
                if !self.status.is_empty() {
                    terminal.draw(|f| self.draw(f))?;
                }
            }
            match timeout(Duration::from_secs(30), self.key(&client, key)).await {
                Ok(Ok(())) => {}
                Ok(Err(e)) => self.status = e.to_string(),
                Err(_) => {
                    self.status = if sending {
                        "Проверьте историю перед повторной отправкой"
                    } else {
                        "Время ожидания истекло"
                    }
                    .into()
                }
            }
            let changed = old != self.chat_position();
            if changed || refresh || sending || old_load != self.load {
                if let Some(job) = task.take() {
                    job.abort()
                }
                next = Instant::now() + Duration::from_millis(180);
            }
            if changed {
                self.unread_id = None;
                self.jump(Load::Open);
            }
        }
    }
}
#[tokio::main]
async fn main() -> Result<()> {
    let client = login().await?;
    // Fetched once so saved summaries open offline.
    let summaries = data_dir()?
        .join("summaries")
        .join(client.get_me().await?.id().to_string());
    let mut app = App {
        summaries,
        ..App::default()
    };
    app.dialogs(&client).await?;
    let mut terminal = ratatui::try_init()?;
    if let Err(error) = execute!(io::stdout(), event::EnableBracketedPaste) {
        ratatui::restore();
        return Err(error.into());
    }
    let result = app.run(&mut terminal, client).await;
    if app.image.is_some() && photo::kitty_size().is_some() {
        let _ = photo::clear_kitty();
    }
    ratatui::restore();
    execute!(io::stdout(), event::DisableBracketedPaste)?;
    result
}
