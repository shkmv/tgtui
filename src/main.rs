mod clipboard;
mod folders;
mod i18n;
mod photo;
mod picker;
mod settings;
mod summary;
mod theme;
mod ui;

use crossterm::{
    event::{self, Event, KeyCode as K, KeyModifiers as Mod},
    execute,
};
use grammers_client::{
    Client, SenderPool, SignInError,
    media::Media,
    message::{InputMessage, Message},
    peer::{Dialog, Peer},
    sender::{InvocationError, UpdatesConfiguration},
    tl,
    update::Update,
};
use grammers_session::{
    storages::SqliteSession,
    types::{PeerId, PeerKind, PeerRef},
    updates::UpdatesLike,
};
use i18n::t;
use picker::Search;
use ratatui::DefaultTerminal;
use std::{
    collections::{BTreeMap, HashMap, HashSet, VecDeque},
    env, fs, io,
    ops::Range,
    os::unix::fs::{DirBuilderExt, PermissionsExt},
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
use tokio::{
    sync::mpsc,
    time::{Instant, timeout},
};
use unicode_segmentation::UnicodeSegmentation;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;

fn data_dir() -> Result<PathBuf> {
    Ok(PathBuf::from(env::var("HOME")?).join(".local/share/tgtui"))
}

/// The api_id from `TG_ID`, else the one saved by an earlier login, else asked for.
fn api_id(
    var: Option<String>,
    saved: Option<String>,
    ask: impl FnOnce() -> io::Result<String>,
) -> Result<i32> {
    let parse = |s: String| s.trim().parse().ok().filter(|id| *id > 0);
    let id = match (var, saved.and_then(parse)) {
        (Some(var), _) => parse(var),
        (None, Some(id)) => Some(id),
        (None, None) => parse(ask()?),
    };
    Ok(id.ok_or(t().bad_tg_id)?)
}

async fn login() -> Result<(Client, mpsc::Receiver<UpdatesLike>)> {
    let dir = data_dir()?;
    let id_file = dir.join("api_id");
    let id = api_id(
        env::var("TG_ID").ok(),
        fs::read_to_string(&id_file).ok(),
        || {
            eprint!("{}", t().ask_id);
            let mut line = String::new();
            io::stdin().read_line(&mut line)?;
            Ok(line)
        },
    )?;
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&dir)?;
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o700))?;
    let session = Arc::new(SqliteSession::open(dir.join("telegram.session")).await?);
    let SenderPool {
        runner,
        handle,
        updates,
    } = SenderPool::new(session, id);
    let client = Client::new(handle);
    tokio::spawn(runner.run());
    if !client.is_authorized().await? {
        let hash = match env::var("TG_HASH") {
            Ok(hash) => hash,
            Err(_) => rpassword::prompt_password(t().ask_hash)?,
        };
        let phone = rpassword::prompt_password(t().ask_phone)?;
        let token = client.request_login_code(phone.trim(), hash.trim()).await?;
        let code = rpassword::prompt_password(t().ask_code)?;
        match client.sign_in(&token, code.trim()).await {
            Err(SignInError::PasswordRequired(token)) => {
                let password = rpassword::prompt_password(t().ask_password)?;
                client.check_password(token, password).await?;
            }
            result => {
                result?;
            }
        }
    }
    // Saved only once it has worked, so a mistyped id is asked for again.
    fs::write(id_file, id.to_string())?;
    Ok((client, updates))
}

/// Drops terminal control characters but keeps line breaks.
fn printable(c: &char) -> bool {
    !c.is_control() || *c == '\n'
}

/// Pasted text with every line break style turned into `\n`, tabs into spaces
/// and other controls dropped.
fn pasted(text: &str) -> String {
    let text = text
        .replace("\r\n", "\n")
        .replace('\r', "\n")
        .replace('\t', "    ");
    text.chars().filter(printable).collect()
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
    /// Paid stars, which the picker neither offers nor removes.
    paid: bool,
}

/// Free standard reactions offered by the picker.
const REACTIONS: [&str; 8] = ["👍", "❤", "🔥", "😁", "😢", "🎉", "🙏", "👎"];

/// Reaction picker bound to its message, so a history refresh cannot retarget it.
struct React {
    peer: PeerRef,
    msg: i32,
    /// Index in `REACTIONS`; `REACTIONS.len()` removes the own reaction.
    choice: usize,
}

/// Messages being forwarded, pinned to their source chat and ids and, once chosen, to the
/// destination, so list refreshes and history reloads cannot retarget it.
struct Forward {
    from: PeerRef,
    msgs: Vec<i32>,
    /// Short preview of the source messages for the confirmation.
    snippet: String,
    /// Destination and its title; `None` while the chat picker is open.
    to: Option<(PeerRef, String)>,
}

/// How long a sent message can be taken back with one key.
const UNDO: Duration = Duration::from_secs(10);

/// The last sent or forwarded messages, which Ctrl+Z deletes for everyone until `until`.
struct Undo {
    peer: PeerRef,
    ids: Vec<i32>,
    title: String,
    /// The sent draft, given back to its chat. A forward has none.
    draft: Option<Draft>,
    until: Instant,
}

/// Applies a confirmed own reaction: the previous one is replaced, `None` removes it.
fn set_own(reactions: &mut Vec<Reaction>, emoji: Option<&str>) {
    for r in reactions.iter_mut().filter(|r| r.mine && !r.paid) {
        r.mine = false;
        r.count -= 1;
    }
    reactions.retain(|r| r.count > 0);
    let Some(emoji) = emoji else { return };
    let same = |r: &&mut Reaction| !r.paid && r.custom.is_none() && r.emoji == emoji;
    if let Some(r) = reactions.iter_mut().find(same) {
        r.count += 1;
        r.mine = true;
    } else {
        reactions.push(Reaction {
            emoji: emoji.into(),
            custom: None,
            count: 1,
            mine: true,
            paid: false,
        })
    }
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
                paid: matches!(item.reaction, Kind::Paid),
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
        Some(s) if !s.trim().is_empty() => format!("{} · {}", t().forwarded, clean(&s)),
        _ => t().forwarded.into(),
    })
}

/// Target of a reply. `Some(None)` marks a reply to another chat, a story or a gone message.
fn reply_target(m: &Message) -> Option<Option<i32>> {
    let tl::enums::Message::Message(raw) = &m.raw else {
        return None;
    };
    Some(match raw.reply_to.as_ref()? {
        tl::enums::MessageReplyHeader::Header(h) => {
            // A forum topic message without its own reply points at the topic root.
            if h.forum_topic && h.reply_to_top_id.is_none() {
                return None;
            }
            let here = (h.reply_to_peer_id.clone()).is_none_or(|p| PeerId::from(p) == m.peer_id());
            h.reply_to_msg_id.filter(|_| here)
        }
        tl::enums::MessageReplyHeader::MessageReplyStoryHeader(_) => None,
    })
}

/// Short one-line preview of a message for reply contexts.
fn quote(post: &Post) -> String {
    let line = post.text.lines().map(str::trim).find(|l| !l.is_empty());
    let line = line.unwrap_or_default();
    let mut short: String = line.graphemes(true).take(40).collect();
    if short.len() < line.len() {
        short.push('…')
    }
    if post.sender.is_empty() {
        short
    } else {
        format!("{}: {short}", post.sender)
    }
}

#[derive(Clone)]
struct Post {
    id: i32,
    reply: Option<Option<i32>>,
    forward: Option<String>,
    reactions: Vec<Reaction>,
    sender: String,
    out: bool,
    date: jiff::Timestamp,
    text: String,
    /// Original text or caption for copying, without media labels.
    source: String,
    format: ui::markdown::Format,
    photo: Option<Media>,
    preview: Option<Arc<image::DynamicImage>>,
    /// Incoming message that mentions the user or replies to them.
    mentioned: bool,
    /// The mention is still unread in Telegram.
    unread_mention: bool,
    /// Reading the contents would also play it or start its self-destruct timer.
    fragile: bool,
}

/// Mention flags of an incoming message: mentioned, and the mention still unread.
fn mention(m: &Message) -> (bool, bool) {
    let (mentioned, unread) = match &m.raw {
        tl::enums::Message::Message(r) => (r.mentioned, r.media_unread),
        tl::enums::Message::Service(r) => (r.mentioned, r.media_unread),
        tl::enums::Message::Empty(_) => (false, false),
    };
    let mentioned = mentioned && !m.outgoing();
    (mentioned, mentioned && unread)
}

/// Voice and round messages, whose unread state is also their unplayed state, and
/// self-destructing media, whose timer starts once read.
fn fragile(m: &tl::enums::Message) -> bool {
    use tl::enums::{Document, DocumentAttribute as A, MessageMedia};
    let tl::enums::Message::Message(m) = m else {
        return false;
    };
    match &m.media {
        Some(MessageMedia::Photo(p)) => p.ttl_seconds.is_some(),
        Some(MessageMedia::Document(d)) => {
            d.voice
                || d.round
                || d.ttl_seconds.is_some()
                || matches!(&d.document, Some(Document::Document(doc))
                if doc.attributes.iter().any(|a| match a {
                    A::Audio(a) => a.voice,
                    A::Video(v) => v.round_message,
                    _ => false,
                }))
        }
        _ => false,
    }
}

impl From<Message> for Post {
    fn from(m: Message) -> Self {
        let media = m.media();
        let t = t();
        let format = ui::markdown::Format::new(m.fmt_entities(), m.rich_message());
        // A rich message leaves the plain text empty.
        let source = if m.rich_message().is_some() {
            let lines: Vec<_> = (format.lines("").iter().map(|l| l.to_string())).collect();
            lines.join("\n")
        } else {
            m.text().to_owned()
        };
        let mut text = match &media {
            Some(media) if photo::supported(media) => format!("{}  ", t.photo),
            Some(Media::WebPage(_)) | None if !source.is_empty() => String::new(),
            Some(Media::Sticker(s)) => format!("{}  {}  ", t.sticker, clean(s.emoji())),
            Some(Media::Document(d)) => clean(d.name().unwrap_or(t.file)),
            Some(Media::Poll(p)) => {
                let tl::enums::TextWithEntities::Entities(question) = p.question();
                format!("{}  {}", t.poll, clean(&question.text))
            }
            Some(_) => format!("{}  ", t.attachment),
            None if m.forward_header().is_some() => t.unavailable.to_owned(),
            None => t.event.to_owned(),
        };
        if !text.is_empty() && !text.ends_with(' ') && !source.is_empty() {
            text.push('\n');
        }
        text.extend(source.chars().filter(printable));
        let (mentioned, unread_mention) = mention(&m);
        Self {
            mentioned,
            unread_mention,
            fragile: fragile(&m.raw),
            id: m.id(),
            reply: reply_target(&m),
            sender: if m.outgoing() {
                t.you.into()
            } else {
                m.sender().map(name).unwrap_or_default()
            },
            out: m.outgoing(),
            date: m.date(),
            text,
            source,
            format,
            preview: media
                .as_ref()
                .filter(|m| photo::supported(m))
                .and_then(photo::preview)
                .map(Arc::new),
            photo: media.filter(photo::supported),
            reactions: reactions(&m),
            forward: forward_label(m),
        }
    }
}

enum Attachment {
    File(PathBuf),
    Clipboard(Vec<u8>, &'static str),
}

impl Attachment {
    fn label(&self) -> &Path {
        match self {
            Self::File(path) => path,
            Self::Clipboard(_, name) => Path::new(name),
        }
    }
}

#[derive(Default)]
struct Draft {
    text: String,
    cursor: usize,
    /// Message id the draft answers and its short preview.
    reply: Option<(i32, String)>,
    /// Local photo sent with the draft. The text becomes its optional caption.
    photo: Option<Attachment>,
}
impl Draft {
    fn is_empty(&self) -> bool {
        self.text.is_empty() && self.photo.is_none() && self.reply.is_none()
    }
    /// Longest text Telegram takes with this draft, counted without Markdown markers.
    fn limit(&self) -> usize {
        if self.photo.is_some() {
            CAPTION
        } else {
            MESSAGE
        }
    }
    fn paste_content(&mut self, content: clipboard::Content) -> Result<()> {
        match content {
            clipboard::Content::Text(text) => self.insert(&pasted(&text)),
            clipboard::Content::Photo(bytes) => {
                let name = match validate_photo(&bytes)? {
                    image::ImageFormat::Png => "clipboard.png",
                    _ => "clipboard.jpg",
                };
                self.photo = Some(Attachment::Clipboard(bytes, name));
            }
        }
        Ok(())
    }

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
    /// Keys of the popup editor: arrows move by visual rows, Home and End stay on the line.
    fn edit_key(&mut self, key: K, width: u16) {
        match key {
            K::Up | K::Down => self.vertical(key == K::Down, width),
            K::Home => self.cursor = self.text[..self.cursor].rfind('\n').map_or(0, |i| i + 1),
            K::End => {
                let rest = &self.text[self.cursor..];
                self.cursor += rest.find('\n').unwrap_or(rest.len())
            }
            K::Enter => self.insert("\n"),
            _ => self.key(key),
        }
    }
    /// Visual rows of the text wrapped at `width` columns, as byte ranges without line breaks.
    /// A full last row gets an empty row after it for the cursor at the end.
    fn rows(&self, width: u16) -> Vec<Range<usize>> {
        let width = usize::from(width);
        let mut rows = Vec::new();
        let (mut start, mut x) = (0, 0);
        for (i, g) in self.text.grapheme_indices(true) {
            if g == "\n" {
                rows.push(start..i);
                (start, x) = (i + 1, 0);
                continue;
            }
            let w = ratatui::text::Span::raw(g).width();
            if x > 0 && x + w > width {
                rows.push(start..i);
                (start, x) = (i, 0);
            }
            x += w;
        }
        rows.push(start..self.text.len());
        if x > 0 && x >= width {
            rows.push(self.text.len()..self.text.len())
        }
        rows
    }
    /// Column and row of the cursor. At a soft wrap the cursor belongs to the next row.
    fn spot(&self, rows: &[Range<usize>]) -> (usize, usize) {
        let y = rows
            .iter()
            .rposition(|r| r.start <= self.cursor)
            .unwrap_or(0);
        let start = rows.get(y).map_or(0, |r| r.start);
        (
            ratatui::text::Span::raw(&self.text[start..self.cursor]).width(),
            y,
        )
    }
    /// Moves the cursor one visual row up or down, keeping its column where possible.
    fn vertical(&mut self, down: bool, width: u16) {
        let rows = self.rows(width);
        let (x, y) = self.spot(&rows);
        let Some(target) = (if down {
            y.checked_add(1)
        } else {
            y.checked_sub(1)
        }) else {
            return;
        };
        let Some(row) = rows.get(target) else { return };
        // The end of a soft-wrapped row is drawn at the start of the next one.
        let soft = rows
            .get(target + 1)
            .is_some_and(|next| next.start == row.end);
        let mut column = 0;
        self.cursor = row.start;
        for (i, g) in self.text[row.clone()].grapheme_indices(true) {
            column += ratatui::text::Span::raw(g).width();
            let end = row.start + i + g.len();
            if column > x || soft && end == row.end {
                break;
            }
            self.cursor = end;
        }
    }
}

struct Chat {
    info: folders::Info,
    peer: PeerRef,
    title: String,
    unread: i32,
    read_until: i32,
    /// Last outgoing message the peer has read.
    read_out: i32,
    /// Live order since the last full refresh, 0 keeps the server order.
    bumped: u64,
    /// Newest message id counted for this chat, so a second copy of it is not counted again.
    top: i32,
    last: Option<Post>,
    draft: Draft,
    /// Unread mentions and replies to the user: Telegram's count plus live ones.
    mentions: i32,
    /// Ids known to be unread mentions, so a copy is counted once and a read can find it.
    mention_ids: HashSet<i32>,
    /// Mentions read during this session, so a late live copy or an older poll
    /// cannot bring them back.
    read_ids: HashSet<i32>,
    /// `bumps` when mentions were last read here or elsewhere.
    mentions_at: u64,
    /// `bumps` when the chat was last moved to the archive or back.
    archived_at: u64,
    /// `bumps` when the user last pressed a key in this chat's history or input.
    opened: u64,
}
impl Chat {
    fn from_dialog(d: Dialog) -> Option<Self> {
        let title = name(d.peer());
        let info = folders::Info::new(d.peer(), &d.raw)?;
        let peer = d.peer_ref();
        let last = d.last_message.map(Post::from);
        let (unread, read_until, read_out, top, mentions) = match &d.raw {
            tl::enums::Dialog::Dialog(d) => (
                d.unread_count,
                d.read_inbox_max_id,
                d.read_outbox_max_id,
                d.top_message,
                d.unread_mentions_count.max(0),
            ),
            _ => (0, 0, 0, last.as_ref().map_or(0, |p| p.id), 0),
        };
        Some(Self {
            info,
            peer,
            title: if title.trim().is_empty() {
                t().unnamed.into()
            } else {
                title
            },
            unread,
            read_until,
            read_out,
            bumped: 0,
            top,
            last,
            draft: Draft::default(),
            mentions,
            mention_ids: HashSet::new(),
            read_ids: HashSet::new(),
            mentions_at: 0,
            archived_at: 0,
            opened: 0,
        })
    }
    /// Keeps what live sync learned after the dialog snapshot `self` was taken. Returns true
    /// when a live message is newer than the snapshot, which then may have missed other changes.
    fn keep_live(&mut self, old: Chat, since: u64) -> bool {
        // Mentions newer than the snapshot's top, which its count cannot include.
        let top = self.top;
        let (mut newer, known): (HashSet<i32>, HashSet<i32>) =
            old.mention_ids.into_iter().partition(|&id| id > top);
        // Counted in `old.mentions` either way, whether still newer or since deleted.
        let beyond = newer.len() as i32;
        self.draft = old.draft;
        self.opened = old.opened;
        self.read_out = self.read_out.max(old.read_out);
        if old.archived_at > since {
            self.info.archived = old.info.archived;
            self.archived_at = old.archived_at;
        }
        if old.bumped > since {
            self.bumped = old.bumped
        }
        // A top the snapshot already knew may have been deleted since, so the snapshot wins.
        let ahead = old.top > self.top && old.bumped > since;
        if ahead {
            self.top = old.top;
            self.last = old.last;
        } else {
            // Ids beyond a snapshot taken after them were deleted meanwhile.
            newer.clear()
        }
        if old.read_until > self.read_until || ahead && old.read_until == self.read_until {
            self.read_until = old.read_until;
            self.unread = old.unread;
        }
        // The snapshot's count is authoritative up to its top. A read after the snapshot
        // started may postdate it, so the lower count wins until another reload settles it.
        let read = old.mentions_at > since;
        let mut base = self.mentions;
        if read {
            base = base.min(old.mentions - beyond).max(0);
            self.mentions_at = old.mentions_at;
        }
        // Known ids beyond the authoritative count may have been read: none of them is
        // trusted then, and history brings the unread ones back.
        if known.len() as i32 <= base {
            self.mention_ids = known
        }
        self.mentions = base + newer.len() as i32;
        self.mention_ids.extend(newer);
        self.read_ids = old.read_ids;
        ahead || read
    }
    /// Counts a new unread mention once per message id.
    fn mention_arrived(&mut self, id: i32) {
        if !self.read_ids.contains(&id) && self.mention_ids.insert(id) {
            self.mentions += 1
        }
    }
    /// Takes the current mention state of an already known message, as seen in history
    /// or an edit. Telegram's count names no ids, so a newly seen unread mention only
    /// raises the count to the number of known ids. Returns true when a mention was read.
    fn mention_state(&mut self, id: i32, unread: bool) -> bool {
        if unread {
            if !self.read_ids.contains(&id) && self.mention_ids.insert(id) {
                self.mentions = self.mentions.max(self.mention_ids.len() as i32)
            }
            false
        } else if self.mention_ids.remove(&id) {
            self.read_ids.insert(id);
            self.mentions = (self.mentions - 1).max(0);
            true
        } else {
            false
        }
    }
    /// Drops known mentions among `ids`. Returns how many were dropped.
    fn mentions_read(&mut self, ids: &[i32]) -> usize {
        let before = self.mention_ids.len();
        for id in ids {
            if self.mention_ids.remove(id) {
                self.read_ids.insert(*id);
            }
        }
        let dropped = before - self.mention_ids.len();
        self.mentions = (self.mentions - dropped as i32).max(0);
        dropped
    }
}

struct Receipt {
    peer: PeerRef,
    max_id: i32,
    /// Unread count when the receipt was made: anything above it arrived later.
    unread: i32,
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
            mark_unread(&client, peer, false).await?;
        }
        Ok(self)
    }
}

/// Sets or clears the chat's manual unread mark.
async fn mark_unread(client: &Client, peer: PeerRef, unread: bool) -> Result<()> {
    client
        .invoke(&tl::functions::messages::MarkDialogUnread {
            unread,
            parent_peer: None,
            peer: tl::types::InputDialogPeer { peer: peer.into() }.into(),
        })
        .await?;
    Ok(())
}

/// Mutes the chat for good or unmutes it, and returns its new settings.
async fn mute(
    client: &Client,
    peer: PeerRef,
    muted: bool,
) -> Result<tl::enums::PeerNotifySettings> {
    let target: tl::enums::InputNotifyPeer =
        tl::types::InputNotifyPeer { peer: peer.into() }.into();
    // An omitted field returns to its default, so the chat's own sound and previews are resent.
    let tl::enums::PeerNotifySettings::Settings(mut own) = client
        .invoke(&tl::functions::account::GetNotifySettings {
            peer: target.clone(),
        })
        .await?;
    own.mute_until = Some(if muted { i32::MAX } else { 0 });
    let settings = tl::types::InputPeerNotifySettings {
        show_previews: own.show_previews,
        silent: own.silent,
        mute_until: own.mute_until,
        sound: own.other_sound.clone(),
        stories_muted: own.stories_muted,
        stories_hide_sender: own.stories_hide_sender,
        stories_sound: own.stories_other_sound.clone(),
    };
    client
        .invoke(&tl::functions::account::UpdateNotifySettings {
            peer: target,
            settings: settings.into(),
        })
        .await?;
    Ok(own.into())
}

/// Telegram drops a typing status that is not repeated within about six seconds.
const TYPING: Duration = Duration::from_secs(6);
/// Coalesces bursts of live events into one list rebuild and one history request.
const THROTTLE: Duration = Duration::from_millis(250);
/// Shortest pause between two bells, however many messages arrive.
const BELL_GAP: Duration = Duration::from_secs(2);
/// Ctrl+X drops the reply target and keeps the text.
const UNREPLY: K = K::Char('\u{18}');
/// Ctrl+E opens or collapses the popup editor in INSERT.
const EDITOR: K = K::Char('\u{5}');
/// Ctrl+O opens the photo path prompt in INSERT.
const ATTACH: K = K::Char('\u{f}');
const PASTE: K = K::Char('\u{16}');
/// Ctrl+Z deletes what was just sent. A plain letter could be typed right after sending.
const UNSEND: K = K::Char('\u{1a}');
/// Telegram limits for an uploaded photo and its caption.
const PHOTO_BYTES: u64 = 10 * 1000 * 1000;
const CAPTION: usize = 1024;
const MESSAGE: usize = 4096;
/// A photo upload gets its own wait, the message itself the usual 30 seconds.
const PHOTO_UPLOAD: Duration = Duration::from_secs(120);
const SEND_WAIT: Duration = Duration::from_secs(30);

/// Path typed or pasted into the prompt: trimmed, unquoted, `~/` expanded, made absolute.
fn photo_path(input: &str) -> Option<PathBuf> {
    let s = input.trim();
    let s = ['\'', '"']
        .into_iter()
        .find_map(|q| s.strip_prefix(q)?.strip_suffix(q))
        .unwrap_or(s);
    if s.is_empty() {
        return None;
    }
    let path = match (s.strip_prefix("~/"), env::var_os("HOME")) {
        (Some(rest), Some(home)) => Path::new(&home).join(rest),
        _ => PathBuf::from(s),
    };
    Some(std::path::absolute(&path).unwrap_or(path))
}

/// Reads a JPEG or PNG file that Telegram accepts as a photo.
fn photo_file(path: &Path) -> Result<Vec<u8>> {
    let unreadable = |e: io::Error| format!("{} · {e}", t().photo_unreadable);
    let meta = fs::metadata(path).map_err(unreadable)?;
    if !meta.is_file() {
        return Err(t().not_a_file.into());
    }
    if meta.len() > PHOTO_BYTES {
        return Err(t().photo_size.into());
    }
    let bytes = fs::read(path).map_err(unreadable)?;
    validate_photo(&bytes)?;
    Ok(bytes)
}

fn validate_photo(bytes: &[u8]) -> Result<image::ImageFormat> {
    if bytes.len() as u64 > PHOTO_BYTES {
        return Err(t().photo_size.into());
    }
    let format = image::guess_format(bytes).ok();
    if !matches!(
        format,
        Some(image::ImageFormat::Jpeg | image::ImageFormat::Png)
    ) {
        return Err(t().photo_format.into());
    }
    let format = format.unwrap();
    let reader = image::ImageReader::with_format(io::Cursor::new(bytes), format);
    let (w, h) = reader
        .into_dimensions()
        .map_err(|e| format!("{} · {e}", t().photo_format))?;
    if w.saturating_add(h) > 10_000 || w.max(h) > w.min(h) * 20 {
        return Err(t().photo_shape.into());
    }
    Ok(format)
}

/// F2, or Ctrl+Enter when the terminal reports it, sends the draft in INSERT.
/// Plain Enter always starts a new line.
const SEND: K = K::F(2);

/// Key code for Ctrl+`code` in `focus`.
fn ctrl_key(focus: Focus, code: K) -> K {
    match (focus, code) {
        (Focus::Search, K::Char('n' | 'j' | 'т' | 'о')) => K::Down,
        (Focus::Search, K::Char('p' | 'k' | 'з' | 'л')) => K::Up,
        (Focus::Folders | Focus::Chats | Focus::History, K::Char('p' | 'з')) => K::Char('/'),
        (Focus::Folders | Focus::Chats | Focus::History, K::Char('z' | 'я')) => UNSEND,
        (Focus::History | Focus::Write, K::Char('x' | 'ч')) => UNREPLY,
        (Focus::Write, K::Char('e' | 'у')) => EDITOR,
        (Focus::Write, K::Char('o' | 'щ')) => ATTACH,
        (Focus::Write, K::Char('v' | 'м')) => PASTE,
        (Focus::Write, K::Enter) => SEND,
        // Unbound Ctrl+letter must not type or trigger the plain letter.
        (_, K::Char(_)) => K::Null,
        (_, key) => key,
    }
}

/// Ctrl+C quits, also on the Russian layout.
fn ctrl_c(key: &event::KeyEvent) -> bool {
    key.modifiers.contains(Mod::CONTROL) && matches!(key.code, K::Char('c' | 'с'))
}

/// Waits for a key that stops a running send: Esc, or Ctrl+C, which returns true and quits.
/// Other input is kept in `queued` for after the send.
async fn interrupted(queued: &mut VecDeque<Event>) -> io::Result<bool> {
    loop {
        while event::poll(Duration::ZERO)? {
            match event::read()? {
                Event::Key(k) if ctrl_c(&k) => return Ok(true),
                Event::Key(k) if k.code == K::Esc && k.kind == event::KeyEventKind::Press => {
                    return Ok(false);
                }
                event => queued.push_back(event),
            }
        }
        tokio::time::sleep(Duration::from_millis(50)).await
    }
}

/// Live Telegram event, converted off the UI task.
enum Live {
    Message {
        peer: PeerId,
        post: Box<Post>,
        edited: bool,
        /// Sent without notification.
        silent: bool,
    },
    /// Only channel deletions name their chat, other ids are unique per account.
    Deleted {
        channel: Option<PeerId>,
        ids: Vec<i32>,
    },
    ReadInbox {
        peer: PeerId,
        max_id: i32,
        unread: i32,
    },
    ReadOutbox {
        peer: PeerId,
        max_id: i32,
    },
    /// Message contents read: mentions seen or media played, on any device. Ids outside
    /// channels are unique per account, so those updates name no chat.
    Contents {
        channel: Option<PeerId>,
        ids: Vec<i32>,
    },
    Typing {
        peer: PeerId,
        active: bool,
    },
    /// The manual unread mark of a chat changed on another device.
    Marked {
        peer: PeerId,
        unread: bool,
    },
    /// Notification settings of one chat changed on any device.
    Notify {
        peer: PeerId,
        settings: tl::enums::PeerNotifySettings,
    },
    /// The default notification settings of a whole scope changed.
    NotifyScope {
        scope: folders::Scope,
        settings: tl::enums::PeerNotifySettings,
    },
    /// Chats moved to the archive or back on any device.
    Archived(Vec<(PeerId, bool)>),
    Lost(String),
    /// The first update after `Lost`.
    Back,
}

impl Live {
    fn message(m: Message, edited: bool) -> Self {
        Self::Message {
            peer: m.peer_id(),
            silent: m.silent(),
            post: Box::new(m.into()),
            edited,
        }
    }
    fn from_update(update: Update) -> Option<Self> {
        use tl::enums::{SendMessageAction as Action, Update as Raw};
        Some(match update {
            Update::NewMessage(m) => Self::message(m.into_inner(), false),
            Update::MessageEdited(m) => Self::message(m.into_inner(), true),
            Update::MessageDeleted(d) => Self::Deleted {
                channel: d.channel_id().and_then(PeerId::channel),
                ids: d.into_messages(),
            },
            Update::Raw(raw) => match raw.raw {
                Raw::ReadHistoryInbox(u) if u.top_msg_id.is_none() => Self::ReadInbox {
                    peer: u.peer.into(),
                    max_id: u.max_id,
                    unread: u.still_unread_count,
                },
                Raw::ReadChannelInbox(u) => Self::ReadInbox {
                    peer: PeerId::channel(u.channel_id)?,
                    max_id: u.max_id,
                    unread: u.still_unread_count,
                },
                Raw::ReadHistoryOutbox(u) => Self::ReadOutbox {
                    peer: u.peer.into(),
                    max_id: u.max_id,
                },
                Raw::DialogUnreadMark(u) if u.saved_peer_id.is_none() => Self::Marked {
                    peer: match u.peer {
                        tl::enums::DialogPeer::Peer(p) => p.peer.into(),
                        _ => return None,
                    },
                    unread: u.unread,
                },
                Raw::ReadMessagesContents(u) => Self::Contents {
                    channel: None,
                    ids: u.messages,
                },
                Raw::ChannelReadMessagesContents(u) => Self::Contents {
                    channel: Some(PeerId::channel(u.channel_id)?),
                    ids: u.messages,
                },
                Raw::FolderPeers(u) => Self::Archived(
                    (u.folder_peers.into_iter())
                        .map(|tl::enums::FolderPeer::Peer(p)| (p.peer.into(), p.folder_id == 1))
                        .collect(),
                ),
                Raw::NotifySettings(u) => {
                    use folders::Scope;
                    use tl::enums::NotifyPeer as N;
                    let settings = u.notify_settings;
                    let scope = match u.peer {
                        N::Peer(p) => {
                            return Some(Self::Notify {
                                peer: p.peer.into(),
                                settings,
                            });
                        }
                        N::NotifyUsers => Scope::Users,
                        N::NotifyChats => Scope::Chats,
                        N::NotifyBroadcasts => Scope::Broadcasts,
                        // Topics have no marks of their own.
                        _ => return None,
                    };
                    Self::NotifyScope { scope, settings }
                }
                Raw::UserTyping(u) if u.top_msg_id.is_none() => Self::Typing {
                    peer: PeerId::user(u.user_id)?,
                    active: match u.action {
                        Action::SendMessageTypingAction => true,
                        Action::SendMessageCancelAction => false,
                        _ => return None,
                    },
                },
                _ => return None,
            },
            _ => return None,
        })
    }
}

fn listen(client: Client, updates: mpsc::Receiver<UpdatesLike>) -> mpsc::UnboundedReceiver<Live> {
    let (tx, rx) = mpsc::unbounded_channel();
    tokio::spawn(async move {
        let config = UpdatesConfiguration { catch_up: false };
        let mut stream = match client.stream_updates(updates, config).await {
            Ok(stream) => stream,
            Err(e) => return drop(tx.send(Live::Lost(e.to_string()))),
        };
        let mut lost = false;
        loop {
            match stream.next().await {
                Ok(update) => {
                    // Any update proves the stream works again, even one the client ignores.
                    if std::mem::take(&mut lost) && tx.send(Live::Back).is_err() {
                        break;
                    }
                    if let Some(event) = Live::from_update(update)
                        && tx.send(event).is_err()
                    {
                        break;
                    }
                }
                Err(e) => {
                    lost = true;
                    if tx.send(Live::Lost(e.to_string())).is_err() {
                        break;
                    }
                    tokio::time::sleep(Duration::from_secs(5)).await
                }
            }
        }
    });
    rx
}

/// The default notification settings of each scope, or None when any failed to load.
async fn scopes(client: &Client) -> Option<folders::Scopes> {
    use tl::enums::InputNotifyPeer as Scope;
    let scope = |peer| async move {
        (client.invoke(&tl::functions::account::GetNotifySettings { peer })).await
    };
    let all = async {
        tokio::join!(
            scope(Scope::InputNotifyUsers),
            scope(Scope::InputNotifyChats),
            scope(Scope::InputNotifyBroadcasts)
        )
    };
    let (users, chats, broadcasts) = timeout(Duration::from_secs(4), all).await.ok()?;
    Some(folders::Scopes {
        users: folders::muted(&users.ok()?),
        chats: folders::muted(&chats.ok()?),
        broadcasts: folders::muted(&broadcasts.ok()?),
    })
}

async fn rest_of_dialogs(
    mut iter: grammers_client::client::DialogIter,
    mut seen: HashSet<PeerId>,
) -> Result<Vec<Chat>> {
    let mut more = Vec::new();
    while let Some(d) = iter.next().await? {
        if let Some(chat) = Chat::from_dialog(d)
            && seen.insert(chat.peer.id)
        {
            more.push(chat)
        }
    }
    Ok(more)
}

const PAGE: usize = 50;
/// Telegram forwards at most this many messages in one request.
const MARKS: usize = 100;

#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum Load {
    #[default]
    Open,
    Latest,
    After(i32),
    /// The page around one message, opened from the search.
    Around(i32),
}

/// Pause in typing before the messages are searched, and the shortest query for it.
const SEARCH_PAUSE: Duration = Duration::from_millis(350);
const SEARCH_MIN: usize = 3;

/// A chat and its message that matches the search.
type Found = (PeerId, Post);

/// Newest message of each chat that matches `query`, newest first.
// shortcut: only the first 100 matches are grouped, load more pages if frequent words need it.
async fn search_messages(client: Client, query: String) -> Result<Vec<Found>> {
    let mut iter = client.search_all_messages().query(&query).limit(100);
    let mut seen = HashSet::new();
    let mut found = Vec::new();
    while let Some(m) = iter.next().await? {
        if seen.insert(m.peer_id()) {
            found.push((m.peer_id(), m.into()))
        }
    }
    Ok(found)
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
        Load::After(id) | Load::Around(id) => Some(id),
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
    let page = if matches!(load, Load::Around(_)) {
        PAGE / 2
    } else {
        PAGE
    };
    if let Some(id) = after {
        let mut iter = client.iter_messages(peer).offset_id(id).reverse(true);
        posts.clear();
        while let Some(m) = iter.next().await? {
            if m.id() <= id || (load == Load::Open && posts.is_empty() && m.outgoing()) {
                continue;
            }
            if posts.len() == page {
                more = true;
                break;
            }
            posts.push(m.into());
        }
        posts.reverse();
        if posts.is_empty() && load == Load::Open {
            posts = latest(&client, peer).await?;
        }
        if let Load::Around(id) = load {
            let mut iter = client.iter_messages(peer).offset_id(id + 1).limit(page);
            while let Some(m) = iter.next().await? {
                posts.push(m.into())
            }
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

/// Marks the contents of message `id` read, which clears its mention. The chat's read
/// boundary stays where it is.
async fn read_contents(client: &Client, peer: PeerRef, id: i32) -> Result<()> {
    let request = async {
        if peer.id.kind() == PeerKind::Channel {
            let request = tl::functions::channels::ReadMessageContents {
                channel: peer.into(),
                id: vec![id],
            };
            client.invoke(&request).await.map(drop)
        } else {
            let request = tl::functions::messages::ReadMessageContents { id: vec![id] };
            client.invoke(&request).await.map(drop)
        }
    };
    Ok(timeout(Duration::from_secs(10), request).await??)
}

/// The terminal bell for live incoming messages.
#[derive(Default)]
struct Bell {
    enabled: bool,
    /// A message asked to ring since the last check.
    pending: bool,
    last: Option<Instant>,
}

impl Bell {
    /// Returns true when the bell should ring now. A request within `BELL_GAP` of the last
    /// bell is dropped, not delayed.
    fn take(&mut self, now: Instant) -> bool {
        if !std::mem::take(&mut self.pending)
            || !self.enabled
            || self.last.is_some_and(|at| now < at + BELL_GAP)
        {
            return false;
        }
        self.last = Some(now);
        true
    }
}

#[derive(Default, PartialEq, Eq, Clone, Copy)]
enum Focus {
    #[default]
    Chats,
    /// The folder column of a wide window.
    Folders,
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
    /// The refresh was started by live sync and must not reopen the current chat.
    silent: bool,
    /// A live event named a chat missing from the list.
    stale: bool,
    /// The live stream failed and has not delivered an update since.
    lost: bool,
    /// `bumps` when the running full refresh started; later bumps outlive its snapshot.
    since: u64,
    /// Live events changed unread counts or order since the last folder rebuild.
    dirty: bool,
    bumps: u64,
    lookup: HashMap<PeerId, usize>,
    /// Default mute of each notification scope, for `!` only; the bell ignores it.
    scopes: folders::Scopes,
    /// Reloads the scope defaults along with a background resync.
    scoping: Option<tokio::task::JoinHandle<Option<folders::Scopes>>>,
    /// Private chats with a typing peer and the moment the status expires.
    typing: HashMap<PeerId, Instant>,
    first: usize,
    /// The last frame had room for the folder column.
    column: bool,
    /// Id of the folder that was open when the folder column got the focus.
    came: i32,
    /// One line per chat in the list.
    dense: bool,
    /// Exists while `dense` is on, so the choice outlives a restart.
    dense_file: Option<PathBuf>,
    picker: picker::Picker,
    focus: Focus,
    posts: Option<Vec<Post>>,
    load: Load,
    unread_id: Option<i32>,
    /// Found message to open the next chat at.
    target: Option<i32>,
    /// The history was opened at a found message, so what is on screen is not read in order
    /// and nothing is marked read until the user reaches the end.
    peek: bool,
    /// The running search in messages with its query, and when to start the next one.
    search: Option<(String, tokio::task::JoinHandle<Result<Vec<Found>>>)>,
    search_at: Option<Instant>,
    selected: usize,
    /// Messages of the open chat marked for copying or forwarding, oldest first. Kept whole,
    /// so marks outlive the loaded page.
    marked: BTreeMap<i32, Post>,
    bottom: usize,
    receipt: Option<Receipt>,
    scroll: u16,
    image: Option<image::DynamicImage>,
    /// Sharp previews by photo id for native graphics, empty for a failed download.
    thumbs: HashMap<i64, Option<Arc<image::DynamicImage>>>,
    /// Posts on screen, kept by drawing.
    visible: Range<usize>,
    status: String,
    pending_g: bool,
    summaries: PathBuf,
    emoji: HashMap<i64, String>,
    bell: Bell,
    react: Option<React>,
    forward: Option<Forward>,
    undo: Option<Undo>,
    /// A confirmed reaction makes the in-flight history poll stale.
    repoll: bool,
    /// The draft is edited in the popup editor.
    editor: bool,
    /// Text width and first visible row of the popup editor, kept by drawing.
    editor_width: u16,
    editor_top: usize,
    /// The popup editor shows the draft read-only as it will be sent.
    markdown: bool,
    /// First visible row of the Markdown preview, clamped by drawing.
    markdown_top: usize,
    /// The photo path prompt of the open chat's draft, while it is being typed.
    path: Option<Draft>,
}

impl App {
    /// Reloaded history brings back the blurry previews.
    fn sharpen(&mut self) {
        for post in self.posts.iter_mut().flatten() {
            if post.preview.is_some()
                && let Some(id) = post.photo.as_ref().and_then(photo::id)
                && let Some(Some(image)) = self.thumbs.get(&id)
            {
                post.preview = Some(image.clone())
            }
        }
    }
    /// Next photo on screen that still has a blurry preview.
    fn blurry(&self) -> Option<(i64, Media)> {
        let posts = self.posts.as_ref()?;
        let mut posts = posts
            .iter()
            .skip(self.visible.start)
            .take(self.visible.len());
        posts.find_map(|post| {
            // Spoilers and self-destructing photos have no preview.
            let media = post.photo.as_ref().filter(|_| post.preview.is_some())?;
            let id = photo::id(media).filter(|id| !self.thumbs.contains_key(id))?;
            Some((id, media.clone()))
        })
    }
    fn index(&self) -> Option<usize> {
        let folder = self.folders.get(self.folder)?;
        folder.rows.get(folder.row).copied()
    }
    fn find(&mut self, peer: PeerId) -> Option<usize> {
        if let Some(&i) = self.lookup.get(&peer)
            && self.chats.get(i).is_some_and(|c| c.peer.id == peer)
        {
            return Some(i);
        }
        let i = self.chats.iter().position(|c| c.peer.id == peer)?;
        self.lookup.insert(peer, i);
        Some(i)
    }
    /// Applies one live event. Returns true when the open chat needs fresh history.
    fn live(&mut self, event: Live, now: Instant) -> bool {
        let open = self.index().map(|i| self.chats[i].peer.id);
        if !matches!(event, Live::Lost(_)) && std::mem::take(&mut self.lost) {
            if self.status.starts_with(t().live_lost) {
                self.status.clear()
            }
            // Events missed during the outage arrive with the next list reload.
            self.stale = true;
        }
        match event {
            Live::Message {
                peer,
                post,
                edited,
                silent,
            } => {
                let Some(i) = self.find(peer) else {
                    self.stale |= !edited;
                    return false;
                };
                if !edited {
                    let chat = &self.chats[i];
                    let ring =
                        !post.out && !silent && !chat.info.muted && post.id > chat.read_until;
                    // `arrived` is false for a copy already seen live, by a poll or a send.
                    self.bell.pending |= self.arrived(i, *post) && ring;
                } else {
                    if !post.out {
                        self.mention_state(i, post.id, post.unread_mention)
                    }
                    if let Some(last) = &mut self.chats[i].last
                        && last.id == post.id
                    {
                        *last = *post
                    }
                }
                open == Some(peer)
            }
            Live::Deleted { channel, ids } => {
                // The badge and the preview may cover a deleted message. A reload settles them.
                self.stale |= (self.chats.iter())
                    .filter(|c| match channel {
                        Some(channel) => c.peer.id == channel,
                        None => c.peer.id.kind() != PeerKind::Channel,
                    })
                    .any(|c| {
                        ids.iter()
                            .any(|&id| id == c.top || c.unread > 0 && id > c.read_until)
                    });
                channel.is_none() || channel == open
            }
            Live::ReadInbox {
                peer,
                max_id,
                unread,
            } => {
                if let Some(i) = self.find(peer)
                    && max_id >= self.chats[i].read_until
                {
                    let chat = &mut self.chats[i];
                    let was = chat.unread();
                    chat.read_until = max_id;
                    chat.unread = unread;
                    self.dirty |= was != chat.unread();
                }
                false
            }
            Live::ReadOutbox { peer, max_id } => {
                if let Some(i) = self.find(peer) {
                    let chat = &mut self.chats[i];
                    chat.read_out = chat.read_out.max(max_id)
                }
                false
            }
            Live::Contents { channel, ids } => {
                let here = |peer: PeerId| match channel {
                    Some(channel) => peer == channel,
                    None => peer.kind() != PeerKind::Channel,
                };
                let (mut found, mut unknown) = (0, false);
                for chat in self.chats.iter_mut().filter(|c| here(c.peer.id)) {
                    let dropped = chat.mentions_read(&ids);
                    if dropped > 0 {
                        self.bumps += 1;
                        chat.mentions_at = self.bumps;
                        self.dirty = true;
                    }
                    found += dropped;
                    unknown |= chat.mentions > chat.mention_ids.len() as i32;
                }
                // The ids may be mentions only Telegram's count knew about, or played media.
                // A reload settles the count.
                self.stale |= found < ids.len() && unknown;
                let open = open.filter(|&peer| here(peer));
                for post in self.posts.iter_mut().flatten().filter(|_| open.is_some()) {
                    if ids.contains(&post.id) {
                        post.unread_mention = false
                    }
                }
                open.is_some()
            }
            Live::Marked { peer, unread } => {
                self.set_marked(peer, unread);
                false
            }
            Live::Archived(peers) => {
                for (peer, archived) in peers {
                    let Some(i) = self.find(peer) else {
                        self.stale = true;
                        continue;
                    };
                    self.bumps += 1;
                    self.chats[i].archived_at = self.bumps;
                    self.chats[i].info.archived = archived;
                }
                // At once: a search or a jump must not look for the chat in its old folder.
                self.update_folders();
                false
            }
            Live::Notify { peer, settings } => {
                self.set_notify(peer, &settings);
                false
            }
            Live::NotifyScope { scope, settings } => {
                self.scopes.set(scope, folders::muted(&settings));
                // A fetch in flight may hold the old defaults and is dropped.
                if let Some(job) = self.scoping.take() {
                    job.abort()
                }
                self.dirty = true;
                false
            }
            Live::Typing { peer, active: true } => {
                self.typing.insert(peer, now + TYPING);
                false
            }
            Live::Typing { peer, .. } => {
                self.typing.remove(&peer);
                false
            }
            Live::Lost(e) => {
                if !self.lost {
                    self.status = format!("{} · {e}", t().live_lost);
                }
                self.lost = true;
                false
            }
            Live::Back => false,
        }
    }
    fn set_marked(&mut self, peer: PeerId, unread: bool) {
        if let Some(i) = self.find(peer) {
            self.chats[i].info.marked = unread;
            self.dirty = true;
        }
        // A reload in flight may hold the old mark: the next one settles it.
        self.stale |= self.more.is_some();
    }
    fn set_notify(&mut self, peer: PeerId, settings: &tl::enums::PeerNotifySettings) {
        if let Some(i) = self.find(peer) {
            self.chats[i].info.notify(settings);
            // Folders may exclude muted chats.
            self.dirty = true;
        }
        // A reload in flight may hold the old settings: the next one settles them.
        self.stale |= self.more.is_some();
    }
    /// Unwraps the answer to a change of a chat. A failed request may still have reached
    /// Telegram, so the list reloads.
    fn chat_changed<T>(&mut self, result: Result<T>) -> Result<T> {
        result.map_err(|e| {
            self.stale = true;
            format!("{} · {e}", t().chat_failed).into()
        })
    }
    /// What reads chat `i` whole, up to the newest message known here.
    fn whole_receipt(&self, i: usize) -> Receipt {
        let chat = &self.chats[i];
        Receipt {
            peer: chat.peer,
            max_id: if chat.unread > 0 { chat.top } else { 0 },
            unread: chat.unread,
            remaining: 0,
            marked: chat.info.marked,
        }
    }
    /// Marks an unread chat read without opening it, and a read one unread.
    async fn toggle_read(&mut self, client: &Client, i: usize) -> Result<()> {
        const LIMIT: Duration = Duration::from_secs(10);
        if self.chats[i].unread() {
            let request = timeout(LIMIT, self.whole_receipt(i).send(client.clone())).await;
            let receipt = self.chat_changed(request.unwrap_or_else(|e| Err(e.into())))?;
            self.stale |= receipt.marked && self.more.is_some();
            self.confirm_read(receipt);
            self.status = t().chat_read.into();
        } else {
            let peer = self.chats[i].peer;
            let request = timeout(LIMIT, mark_unread(client, peer, true)).await;
            self.chat_changed(request.unwrap_or_else(|e| Err(e.into())))?;
            self.set_marked(peer.id, true);
            self.status = t().chat_unread.into();
        }
        Ok(())
    }
    async fn toggle_mute(&mut self, client: &Client, i: usize) -> Result<()> {
        let peer = self.chats[i].peer;
        let muted = !self.chats[i].quiet(&self.scopes);
        let request = timeout(Duration::from_secs(10), mute(client, peer, muted)).await;
        let settings = self.chat_changed(request.unwrap_or_else(|e| Err(e.into())))?;
        self.set_notify(peer.id, &settings);
        self.status = if muted {
            t().chat_muted
        } else {
            t().chat_unmuted
        }
        .into();
        Ok(())
    }
    /// Counts and lifts a message newer than any seen in chat `i`, whichever source saw it
    /// first. Returns false for a copy of a message already counted.
    fn arrived(&mut self, i: usize, post: Post) -> bool {
        let chat = &mut self.chats[i];
        if post.id <= chat.top {
            return false;
        }
        if !post.out {
            self.typing.remove(&chat.peer.id);
            if post.id > chat.read_until {
                chat.unread += 1
            }
            if post.unread_mention {
                chat.mention_arrived(post.id)
            }
        }
        chat.top = post.id;
        chat.last = Some(post);
        self.bumps += 1;
        chat.bumped = self.bumps;
        self.dirty = true;
        true
    }
    /// Applies the current mention state of message `id` in chat `i`.
    fn mention_state(&mut self, i: usize, id: i32, unread: bool) {
        let chat = &mut self.chats[i];
        let was = chat.mentioned();
        if chat.mention_state(id, unread) {
            self.bumps += 1;
            chat.mentions_at = self.bumps;
        }
        self.dirty |= was != chat.mentioned();
    }
    /// Applies the answer to the acknowledgement of the mention in message `id`.
    fn acked(&mut self, peer: PeerId, id: i32, result: Result<()>) -> Result<()> {
        // A poll started before would bring the mark back, and a failed request may still
        // have reached Telegram.
        self.repoll = true;
        if let Err(e) = result {
            self.stale = true;
            return Err(format!("{} · {e}", t().mention_failed).into());
        }
        let open = self.index().is_some_and(|i| self.chats[i].peer.id == peer);
        if let Some(i) = self.find(peer) {
            let chat = &mut self.chats[i];
            if chat.mentions_read(&[id]) == 0 {
                // Only Telegram's count knew it, so a reload settles the count.
                chat.read_ids.insert(id);
                self.stale = true;
            }
            self.bumps += 1;
            chat.mentions_at = self.bumps;
            self.dirty = true;
        }
        for post in self
            .posts
            .iter_mut()
            .flatten()
            .filter(|p| open && p.id == id)
        {
            post.unread_mention = false
        }
        self.status = t().mention_done.into();
        Ok(())
    }
    /// The selected message holds an unread mention that `m` may acknowledge.
    fn ackable(&self) -> Option<(PeerRef, &Post)> {
        let peer = self.chats[self.index()?].peer;
        let post = self.posts.as_ref()?.get(self.selected)?;
        Some((peer, post)).filter(|(_, p)| p.unread_mention && p.id > 0)
    }
    /// Drops expired typing statuses. Returns true when the screen changed.
    fn expire_typing(&mut self, now: Instant) -> bool {
        let len = self.typing.len();
        self.typing.retain(|_, until| *until > now);
        len != self.typing.len()
    }
    fn chat_position(&self) -> Option<(grammers_session::types::PeerId, i32, i32)> {
        let chat = &self.chats[self.index()?];
        Some((chat.peer.id, chat.read_until, chat.unread))
    }
    fn visible_receipt(&self, end: usize) -> Option<Receipt> {
        if self.peek {
            return None;
        }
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
            unread: chat.unread,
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
            chat.unread = receipt.remaining + (chat.unread - receipt.unread).max(0);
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
        if !batch.more {
            // The poll may see new messages before their live copies do.
            for post in batch.posts.iter().rev() {
                self.arrived(i, post.clone());
            }
            if let Some(post) = batch.posts.first() {
                self.chats[i].last = Some(post.clone());
            }
        }
        // Marked messages follow edits and drop out when deleted.
        if let (Some(newest), Some(oldest)) = (batch.posts.first(), batch.posts.last()) {
            self.marked.retain(|&id, marked| {
                let post = batch.posts.iter().find(|p| p.id == id);
                if let Some(post) = post {
                    marked.clone_from(post)
                }
                post.is_some() || id < oldest.id || batch.more && id > newest.id
            });
        }
        // History shows Telegram's current mention marks, including ones read elsewhere.
        for post in batch.posts.iter().filter(|p| !p.out) {
            self.mention_state(i, post.id, post.unread_mention);
        }
        let chat = &mut self.chats[i];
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
        if let Load::Around(id) = self.load {
            // The found message may be deleted by now, then the one before it stands in.
            let last = batch.posts.len().saturating_sub(1);
            self.selected = (batch.posts.iter().position(|p| p.id <= id)).unwrap_or(last);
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
        // The reaction picker keeps marking its message when new ones arrive
        // and closes when the message is gone.
        let peer = chat.peer.id;
        if let Some(react) = &self.react {
            match (batch.posts.iter()).position(|p| react.peer.id == peer && p.id == react.msg) {
                Some(pos) => self.selected = pos,
                None => self.react = None,
            }
        }
        self.posts = Some(batch.posts);
    }
    async fn react_key(&mut self, client: &Client, key: K) -> Result<()> {
        let Some(react) = &mut self.react else {
            return Ok(());
        };
        match key {
            K::Esc => self.react = None,
            K::Left | K::Up => react.choice = react.choice.saturating_sub(1),
            K::Right | K::Down => react.choice = (react.choice + 1).min(REACTIONS.len()),
            K::Enter => {
                let (peer, msg) = (react.peer, react.msg);
                let emoji = REACTIONS.get(react.choice).copied();
                let request = tl::functions::messages::SendReaction {
                    big: false,
                    add_to_recent: emoji.is_some(),
                    peer: peer.into(),
                    msg_id: msg,
                    reaction: emoji
                        .map(|e| vec![tl::types::ReactionEmoji { emoticon: e.into() }.into()]),
                };
                // On failure the picker stays open for another try.
                (client.invoke(&request).await)
                    .map_err(|e| format!("{} · {e}", t().reaction_failed))?;
                self.reacted(peer.id, msg, emoji);
            }
            _ => {}
        }
        Ok(())
    }
    /// Shows a confirmed own reaction and closes the picker.
    fn reacted(&mut self, peer: PeerId, msg: i32, emoji: Option<&str>) {
        self.react = None;
        // A poll started before the reaction would bring back the old chips.
        self.repoll = true;
        let open = self.index().is_some_and(|i| self.chats[i].peer.id == peer);
        let last = self.find(peer).and_then(|i| self.chats[i].last.as_mut());
        let posts = self.posts.iter_mut().flatten().filter(|_| open);
        for post in posts.chain(last).filter(|p| p.id == msg) {
            set_own(&mut post.reactions, emoji)
        }
    }
    /// A photo, the reaction picker or a forward owns the keys, so `q`, `s` and `r` stay inert.
    fn overlay(&self) -> bool {
        self.image.is_some() || self.react.is_some() || self.forward.is_some()
    }
    /// The forward confirmation is open: only F2 and Esc act.
    fn confirming(&self) -> bool {
        self.forward.as_ref().is_some_and(|f| f.to.is_some())
    }
    /// What Ctrl+Z takes back right now.
    fn undoable(&self) -> Option<&Undo> {
        let normal = !matches!(self.focus, Focus::Search | Focus::Write) && !self.overlay();
        (self.undo.as_ref()).filter(|u| normal && Instant::now() < u.until)
    }
    /// Applies the answer to the deletion. A failed one can be repeated, deleting twice is safe.
    fn undone(&mut self, result: std::result::Result<usize, InvocationError>) -> Result<()> {
        let open = self.index().map(|i| self.chats[i].peer.id);
        let Some(undo) = &mut self.undo else {
            return Ok(());
        };
        let open = open == Some(undo.peer.id);
        self.repoll |= open;
        // The list preview may still show the message. A reload settles it.
        self.stale = true;
        if let Err(e) = result {
            undo.until = Instant::now() + UNDO;
            return Err(format!("{} · {e}", t().undo_failed).into());
        }
        let undo = self.undo.take().unwrap();
        if open {
            self.marked.retain(|id, _| !undo.ids.contains(id));
            if let Some(posts) = &mut self.posts {
                let selected = posts.get(self.selected).map(|p| p.id);
                posts.retain(|p| !undo.ids.contains(&p.id));
                self.selected = (posts.iter().position(|p| Some(p.id) == selected)).unwrap_or(0);
            }
        }
        if let Some(draft) = undo.draft
            && let Some(i) = self.find(undo.peer.id)
            && self.chats[i].draft.text.is_empty()
            && self.chats[i].draft.photo.is_none()
        {
            self.chats[i].draft = draft
        }
        self.status = format!("{} · {}", t().undone, undo.title);
        Ok(())
    }
    async fn forward_key(&mut self, client: &Client, key: K) -> Result<()> {
        match key {
            K::Esc => self.forward = None,
            SEND => {
                let Some(Forward {
                    from,
                    msgs,
                    to: Some((to, title)),
                    ..
                }) = &self.forward
                else {
                    return Ok(());
                };
                let (to, title) = (*to, title.clone());
                let mut ids = Vec::new();
                let result = client.forward_messages(to, msgs, *from).await;
                // The newest copy stands for all of them, a missing one leaves the forward
                // unconfirmed.
                let post = result.map(|sent| {
                    ids.extend(sent.iter().flatten().map(|m| m.id()));
                    let sent: Option<Vec<_>> = sent.into_iter().collect();
                    sent?.into_iter().max_by_key(|m| m.id()).map(Post::from)
                });
                self.forwarded(post)?;
                if !ids.is_empty() {
                    self.undo = Some(Undo {
                        peer: to,
                        ids,
                        title,
                        draft: None,
                        until: Instant::now() + UNDO,
                    })
                }
            }
            _ => {}
        }
        Ok(())
    }
    /// Applies the answer to the confirmed forward. Only a definite Telegram rejection that
    /// a retry may fix keeps it open; a lost answer closes it like a timeout.
    fn forwarded(
        &mut self,
        result: std::result::Result<Option<Post>, InvocationError>,
    ) -> Result<()> {
        let Some((to, title)) = self.forward.as_ref().and_then(|f| f.to.clone()) else {
            return Ok(());
        };
        let open = self.index().is_some_and(|i| self.chats[i].peer.id == to.id);
        if let Err(e) = &result {
            let unknown = match e {
                InvocationError::Rpc(rpc) => {
                    rpc.code >= 500 || rpc.code < 0 || e.is("RANDOM_ID_DUPLICATE")
                }
                _ => true,
            };
            if unknown {
                return Err(self.forward_lost().into());
            }
            const REFUSED: [&str; 5] = [
                "*_FORBIDDEN",
                "CHAT_ADMIN_REQUIRED",
                "USER_BANNED_IN_CHANNEL",
                "USER_IS_BLOCKED",
                "YOU_BLOCKED_USER",
            ];
            let refused = REFUSED.iter().any(|name| e.is(name));
            return Err(if e.is("CHAT_FORWARDS_RESTRICTED") {
                self.forward = None;
                t().forward_protected.into()
            } else if refused {
                self.forward = None;
                format!("{} · {title}", t().forward_forbidden).into()
            } else {
                format!("{} · {e}", t().forward_failed).into()
            });
        }
        let count = self.forward.take().map_or(0, |f| f.msgs.len());
        self.marked.clear();
        // A history poll started before the forward would miss the copy in the open chat.
        self.repoll |= open;
        if let Ok(Some(mut post)) = result {
            // Our copy, even where Telegram marks it incoming like in Saved Messages.
            post.out = true;
            if let Some(i) = self.find(to.id) {
                self.arrived(i, post);
            }
            self.status = if count > 1 {
                format!("{}: {count} · {title}", t().forward_done_many)
            } else {
                format!("{} · {title}", t().forward_done)
            };
        } else {
            // The request went through, so the destination may have the copy anyway.
            self.stale = true;
            self.status = format!("{} · {title}", t().forward_unconfirmed);
        }
        Ok(())
    }
    /// The forward may have reached Telegram: a blind retry could send it twice, so the
    /// confirmation closes and the lists reload.
    fn forward_lost(&mut self) -> &'static str {
        let to = self.forward.take().and_then(|f| f.to).map(|(to, _)| to.id);
        self.stale = true;
        self.repoll |= to.is_some() && self.index().map(|i| self.chats[i].peer.id) == to;
        t().check_history
    }
    /// What `y` and `F` act on: the marked messages, oldest first, or else the selected one.
    fn targets(&self) -> Vec<&Post> {
        if self.marked.is_empty() {
            let selected = self.posts.as_ref().and_then(|p| p.get(self.selected));
            selected.into_iter().collect()
        } else {
            self.marked.values().collect()
        }
    }
    /// Opens the history after the chat position moved from `old`. Marks belong to one chat.
    fn reopen(&mut self, old: Option<(PeerId, i32, i32)>) {
        if old.map(|p| p.0) != self.chat_position().map(|p| p.0) {
            self.marked.clear()
        }
        // The folder may still hold the previous chat only because it was open.
        self.dirty = true;
        self.unread_id = None;
        let load = self.target.take().map_or(Load::Open, Load::Around);
        self.jump(load);
    }
    fn jump(&mut self, load: Load) {
        // The picker's message leaves the screen with the history.
        self.react = None;
        self.load = load;
        self.peek = matches!(load, Load::Around(_));
        self.posts = None;
        self.selected = 0;
        self.bottom = 0;
        self.scroll = 0;
    }
    /// `previous` names the peers at the old chat indexes when `chats` was replaced.
    fn rebuild_folders(&mut self, previous: Option<&[PeerId]>) {
        let active = self.folders.get(self.folder).map_or(0, |f| f.id);
        let old_peer =
            |index: usize| previous.map_or_else(|| self.chats[index].peer.id, |p| p[index]);
        // Reading the open chat must not drop it from a folder of unread chats.
        let open = self.index().map(old_peer);
        let keep = (self.chats.iter())
            .position(|c| Some(c.peer.id) == open)
            .map(|i| (active, i));
        let mut folders = folders::build(&self.chats, &self.filters, &self.scopes, keep);
        for folder in &mut folders {
            if let Some(old) = self.folders.iter().find(|f| f.id == folder.id)
                && let Some(&index) = old.rows.get(old.row)
            {
                folder.row = folder
                    .rows
                    .iter()
                    .position(|&i| self.chats[i].peer.id == old_peer(index))
                    .unwrap_or(0);
            }
        }
        self.folder = folders.iter().position(|f| f.id == active).unwrap_or(0);
        self.folders = folders;
        self.dirty = false;
    }
    /// The search hit as a peer or folder id, which survive a rebuild of the lists.
    fn picked(&self) -> (Option<PeerId>, Option<i32>, bool) {
        let hit = self
            .picker
            .current()
            .filter(|_| self.focus == Focus::Search);
        if self.picker.folders {
            (None, hit.map(|h| self.folders[h.index].id), false)
        } else {
            (
                hit.map(|h| self.chats[h.index].peer.id),
                None,
                hit.is_some_and(|h| h.post.is_some()),
            )
        }
    }
    fn refresh_picker(&mut self, (peer, folder, message): (Option<PeerId>, Option<i32>, bool)) {
        if self.focus != Focus::Search {
            return;
        }
        self.picker.update(&self.chats, &self.folders);
        self.picker.selected = (self.picker.hits.iter())
            .position(|hit| {
                if self.picker.folders {
                    Some(self.folders[hit.index].id) == folder
                } else {
                    Some(self.chats[hit.index].peer.id) == peer && hit.post.is_some() == message
                }
            })
            .unwrap_or(0);
    }
    /// What to look for in messages right now. A forward picks its destination by title only.
    fn wanted(&self) -> Option<String> {
        let query = self.picker.query.text.trim();
        let on = self.focus == Focus::Search && !self.picker.folders && self.forward.is_none();
        (on && query.chars().count() >= SEARCH_MIN).then(|| query.to_owned())
    }
    /// The query changed: its messages are searched after a pause in typing.
    fn search_later(&mut self) {
        if let Some((_, job)) = self.search.take() {
            job.abort()
        }
        let wanted = self.wanted().is_some();
        self.search_at = wanted.then(|| Instant::now() + SEARCH_PAUSE);
        if wanted {
            self.picker.search = Search::Running
        }
    }
    /// Shows the answer for `query` unless the user typed on or left the search.
    fn searched(&mut self, query: &str, result: Result<Vec<Found>>) {
        if self.wanted().as_deref() != Some(query) {
            return;
        }
        let picked = self.picked();
        self.picker.search = match result {
            Ok(found) => {
                self.picker.found = found;
                Search::Done
            }
            Err(_) => Search::Failed,
        };
        self.refresh_picker(picked);
    }
    fn set_chats(&mut self, chats: Vec<Chat>) {
        let open = self.index().map(|i| self.chats[i].peer.id);
        let picked = self.picked();
        let previous = std::mem::replace(&mut self.chats, chats);
        let old_peers: Vec<_> = previous.iter().map(|c| c.peer.id).collect();
        let mut old: HashMap<_, _> = previous.into_iter().map(|c| (c.peer.id, c)).collect();
        for chat in &mut self.chats {
            if let Some(old) = old.remove(&chat.peer.id) {
                // Another reload, throttled by the resync timer, catches what this one missed.
                self.stale |= chat.keep_live(old, self.since)
            }
        }
        // The open chat keeps its history even when the new list lacks it, and no draft is lost.
        let mut kept: Vec<_> = (old.into_values())
            .filter(|c| Some(c.peer.id) == open || !c.draft.is_empty())
            .collect();
        kept.sort_by_key(|c| std::cmp::Reverse(c.last.as_ref().map(|p| p.date)));
        for chat in &mut kept {
            if Some(chat.peer.id) == open {
                continue;
            }
            if chat.bumped > self.since {
                // Newer than the list: another reload brings its true state.
                self.stale = true
            } else {
                // Deleted elsewhere: only the draft is still true.
                chat.last = None;
                chat.unread = 0;
                chat.info.marked = false;
                chat.mentions = 0;
                chat.mention_ids.clear();
            }
        }
        self.chats.extend(kept);
        self.lookup = (self.chats.iter().enumerate())
            .map(|(i, c)| (c.peer.id, i))
            .collect();
        self.rebuild_folders(Some(&old_peers));
        if let Some(i) = open.and_then(|peer| self.lookup.get(&peer).copied())
            && self.index() != Some(i)
        {
            self.reveal(i);
        }
        self.refresh_picker(picked);
    }
    fn update_folders(&mut self) {
        let current = self.index();
        let picked = self.picked();
        self.rebuild_folders(None);
        // The folder itself may be gone. Keep the open chat's history and draft paired with it.
        if let Some(i) = current
            && self.index() != current
        {
            self.reveal(i);
        }
        self.refresh_picker(picked);
    }
    async fn dialogs(&mut self, client: &Client) -> Result<()> {
        let mut iter = client.iter_dialogs();
        let mut chats = Vec::new();
        let mut seen = HashSet::new();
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
        let (filters, scopes) = tokio::join!(
            timeout(
                Duration::from_secs(4),
                client.invoke(&tl::functions::messages::GetDialogFilters {})
            ),
            scopes(client),
        );
        match filters {
            Ok(Ok(tl::enums::messages::DialogFilters::Filters(data))) => {
                self.filters = data.filters
            }
            _ => self.status = t().folders_unavailable.into(),
        }
        // Without the defaults `!` keeps the last known ones, at first unmuted.
        if let Some(scopes) = scopes {
            self.scopes = scopes
        }
        if let Some(job) = self.more.take() {
            job.abort()
        }
        self.replace = !initial;
        self.silent = false;
        self.since = self.bumps;
        if !initial || chats.len() == 100 {
            self.more = Some(tokio::spawn(rest_of_dialogs(iter, seen)));
        }
        if initial {
            self.set_chats(chats)
        } else {
            self.update_folders()
        }
        Ok(())
    }
    /// Opens chat `i` in the all chats folder or, for an archived one, in the archive.
    fn reveal(&mut self, i: usize) {
        let archived = self.chats[i].info.archived;
        self.folder = (self.folders.iter())
            .position(|f| archived && f.id == folders::ARCHIVE)
            .unwrap_or(0);
        self.first = 0;
        let folder = &mut self.folders[self.folder];
        folder.row = folder.rows.iter().position(|&j| j == i).unwrap_or(0);
    }
    /// Reloads every dialog in the background after live sync lost track of the list.
    fn resync(&mut self, client: &Client) {
        if let Some(job) = self.more.take() {
            job.abort()
        }
        self.replace = true;
        self.silent = true;
        self.stale = false;
        self.since = self.bumps;
        self.more = Some(tokio::spawn(rest_of_dialogs(
            client.iter_dialogs(),
            HashSet::new(),
        )));
        // Scope changes missed with the stream come back too.
        if let Some(job) = self.scoping.take() {
            job.abort()
        }
        let client = client.clone();
        self.scoping = Some(tokio::spawn(async move { scopes(&client).await }));
    }
    fn switch_folder(&mut self, index: usize) {
        self.folder = index;
        self.first = 0;
        self.focus = Focus::Chats;
        self.dirty = true;
    }
    fn toggle_dense(&mut self) -> Result<()> {
        match &self.dense_file {
            Some(file) if !self.dense => fs::write(file, "")?,
            Some(file) if file.try_exists()? => fs::remove_file(file)?,
            _ => {}
        }
        self.dense = !self.dense;
        Ok(())
    }
    /// Opens chat `i` in the current folder or, when it is not there, in all chats or the archive.
    fn open_chat(&mut self, i: usize) {
        let folder = &mut self.folders[self.folder];
        if let Some(pos) = folder.rows.iter().position(|&j| j == i) {
            folder.row = pos;
        } else {
            self.reveal(i);
        }
        self.focus = Focus::History;
    }
    /// The next chat marked `@` or `!`, mentions first. Chats left without new messages since
    /// come last, the longest left first, so a mention that stays unread does not block the rest.
    fn next_waiting(&self) -> Option<usize> {
        let open = self.index().filter(|_| self.focus == Focus::History);
        folders::everyone(&self.chats, &self.folders)
            .filter(|&i| Some(i) != open)
            .filter(|&i| self.chats[i].mentioned() || self.chats[i].alert(&self.scopes))
            .min_by_key(|&i| {
                let chat = &self.chats[i];
                let left = if chat.opened > chat.bumped {
                    chat.opened
                } else {
                    0
                };
                (left, !chat.mentioned())
            })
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
        if !list && self.selected == 0 && self.load == Load::Latest {
            self.peek = false
        }
        self.scroll = 0;
    }
    fn normal_key(&mut self, key: K) -> K {
        let pending = std::mem::take(&mut self.pending_g);
        if self.image.is_some()
            || self.forward.is_some()
            || matches!(self.focus, Focus::Write | Focus::Search)
        {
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
            K::Char('К') => K::Char('R'),
            K::Char('А') => K::Char('F'),
            K::Char('у') => K::Char('e'),
            K::Char('н') => K::Char('y'),
            K::Char('м') => K::Char('v'),
            K::Char('ь') => K::Char('m'),
            K::Char('й') => K::Char('q'),
            K::Char('т') => K::Char('n'),
            K::Char('е') => K::Char('t'),
            K::Char('Г') => K::Char('U'),
            K::Char('Ь') => K::Char('M'),
            _ => key,
        }
    }
    async fn key(&mut self, client: &Client, key: K) -> Result<()> {
        self.status.clear();
        if matches!(self.focus, Focus::History | Focus::Write)
            && let Some(i) = self.index()
        {
            self.bumps += 1;
            self.chats[i].opened = self.bumps;
        }
        // The prompt belongs to the INSERT it was opened in.
        if self.focus != Focus::Write {
            self.path = None
        }
        if self.image.is_some() {
            if matches!(key, K::Esc | K::Enter | K::Char('q')) {
                self.image = None
            }
            return Ok(());
        }
        if self.react.is_some() {
            return self.react_key(client, key).await;
        }
        if self.confirming() {
            return self.forward_key(client, key).await;
        }
        if key == UNSEND
            && let Some(undo) = self.undoable()
        {
            let result = client.delete_messages(undo.peer, &undo.ids).await;
            return self.undone(result);
        }
        let index = self.index();
        // Without the folder column its place is taken by the folder window.
        let key = if key == K::Left && self.focus == Focus::Chats && !self.column {
            K::Char('f')
        } else {
            key
        };
        if matches!(self.focus, Focus::Folders | Focus::Chats | Focus::History) {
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
                    } else {
                        self.picker.skip(index, &self.chats);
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
                K::Char(digit @ '1'..='9') => {
                    let ids = folders::numbered(&self.filters);
                    let id = ids.get(digit as usize - '1' as usize);
                    match self.folders.iter().position(|f| Some(&f.id) == id) {
                        Some(folder) => self.switch_folder(folder),
                        None => self.status = format!("{digit}: {}", t().no_section),
                    }
                    return Ok(());
                }
                K::Char('n') => {
                    match self.next_waiting() {
                        Some(i) => self.open_chat(i),
                        // The first load is still adding chats, a refresh already has them.
                        None if self.more.is_some() && !self.replace => {
                            self.status = t().no_waiting_yet.into()
                        }
                        None => self.status = t().no_waiting.into(),
                    }
                    return Ok(());
                }
                K::Char('i' | 'a')
                    if self.focus != Focus::Folders
                        && let Some(i) = index =>
                {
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
            Focus::Write if let Some(path) = &mut self.path => match key {
                K::Esc => self.path = None,
                PASTE => {
                    if let clipboard::Content::Text(text) = clipboard::paste()? {
                        path.insert(&clean(&pasted(&text)))
                    }
                }
                K::Enter => {
                    let photo = photo_path(&path.text);
                    if let Some(photo) = &photo {
                        photo_file(photo)?;
                    }
                    self.chats[index.unwrap()].draft.photo = photo.map(Attachment::File);
                    self.path = None
                }
                _ => path.key(key),
            },
            Focus::Write => {
                let i = index.unwrap();
                let draft = &mut self.chats[i].draft;
                match key {
                    EDITOR => {
                        self.editor = !self.editor;
                        self.markdown = false
                    }
                    K::F(3) if self.editor => {
                        self.markdown = !self.markdown;
                        self.markdown_top = 0
                    }
                    // The preview only scrolls: no editing, reply changes or sending.
                    K::Esc if self.markdown => self.markdown = false,
                    K::Up if self.markdown => {
                        self.markdown_top = self.markdown_top.saturating_sub(1)
                    }
                    K::Down if self.markdown => {
                        self.markdown_top = self.markdown_top.saturating_add(1)
                    }
                    K::PageUp if self.markdown => {
                        self.markdown_top = self.markdown_top.saturating_sub(10)
                    }
                    K::PageDown if self.markdown => {
                        self.markdown_top = self.markdown_top.saturating_add(10)
                    }
                    K::Home if self.markdown => self.markdown_top = 0,
                    K::End if self.markdown => self.markdown_top = usize::MAX,
                    _ if self.markdown => {}
                    K::Esc if self.editor => self.editor = false,
                    K::Esc => self.focus = Focus::History,
                    K::Tab if self.editor => {}
                    K::Tab => self.focus = Focus::Chats,
                    UNREPLY => draft.reply = None,
                    PASTE => draft.paste_content(clipboard::paste()?)?,
                    ATTACH if !self.editor => {
                        let mut path = Draft::default();
                        if let Some(Attachment::File(photo)) = &draft.photo {
                            path.insert(&photo.to_string_lossy())
                        }
                        self.path = Some(path)
                    }
                    K::F(3) => {}
                    SEND => self.send(client, i).await?,
                    K::Enter => draft.insert("\n"),
                    _ if self.editor => draft.edit_key(key, self.editor_width),
                    _ => draft.key(key),
                }
            }
            Focus::Search => match key {
                K::Esc => {
                    self.forward = None;
                    self.focus = self.picker.previous
                }
                K::Enter if let Some(hit) = self.picker.current() => {
                    let i = hit.index;
                    if let Some(forward) = &mut self.forward {
                        // Only the destination is chosen: the open chat, folder and drafts stay.
                        let chat = &self.chats[i];
                        forward.to = Some((chat.peer, chat.title.clone()));
                        self.focus = self.picker.previous;
                    } else if self.picker.folders {
                        self.switch_folder(i);
                    } else {
                        let post = self.picker.post().map(|p| p.id);
                        self.open_chat(i);
                        match post {
                            Some(id) if index == Some(i) => self.jump(Load::Around(id)),
                            // The run loop reopens the history once it sees the new chat.
                            _ => self.target = post,
                        }
                    }
                }
                _ => {
                    let len = self.picker.query.text.len();
                    self.picker.key(key, &self.chats, &self.folders);
                    if len != self.picker.query.text.len() {
                        self.search_later()
                    }
                }
            },
            Focus::Folders => {
                let last = self.folders.len() - 1;
                let to = match key {
                    K::Up => self.folder.checked_sub(1).unwrap_or(last),
                    K::Down if self.folder == last => 0,
                    K::Down => self.folder + 1,
                    K::Home => 0,
                    K::End => last,
                    K::Esc => (self.folders.iter())
                        .position(|f| f.id == self.came)
                        .unwrap_or(self.folder),
                    _ => self.folder,
                };
                if to != self.folder {
                    self.switch_folder(to);
                    self.focus = Focus::Folders;
                }
                if matches!(key, K::Enter | K::Right | K::Tab | K::Esc) {
                    self.focus = Focus::Chats
                }
            }
            Focus::Chats => match key {
                K::Left => {
                    self.came = self.folders[self.folder].id;
                    self.focus = Focus::Folders
                }
                K::Enter | K::Right | K::Tab if index.is_some() => self.focus = Focus::History,
                K::Char('r') | K::F(5) => self.dialogs(client).await?,
                K::Char('t') => self.toggle_dense()?,
                K::Char('U') if let Some(i) = index => self.toggle_read(client, i).await?,
                K::Char('M') if let Some(i) = index => self.toggle_mute(client, i).await?,
                _ => self.navigate(key),
            },
            Focus::History => match key {
                K::Esc if !self.marked.is_empty() => self.marked.clear(),
                K::Char('v')
                    if let Some(post) = (self.posts.as_ref())
                        .and_then(|p| p.get(self.selected))
                        .filter(|p| p.id > 0) =>
                {
                    if self.marked.remove(&post.id).is_some() {
                    } else if self.marked.len() < MARKS {
                        self.marked.insert(post.id, post.clone());
                    } else {
                        self.status = format!("{}: {MARKS}", t().mark_limit)
                    }
                }
                K::Esc | K::Left | K::Tab => self.focus = Focus::Chats,
                K::PageDown if self.posts.as_ref().is_some_and(|p| !p.is_empty()) => {
                    self.scroll = self.scroll.saturating_add(1)
                }
                K::PageUp => self.scroll = self.scroll.saturating_sub(1),
                K::Enter if let Some(posts) = &self.posts => {
                    if let Some(media) = posts.get(self.selected).and_then(|p| p.photo.clone()) {
                        match photo::load(client, &media).await {
                            Ok(image) => {
                                let post = &mut self.posts.as_mut().unwrap()[self.selected];
                                post.preview = Some(Arc::new(photo::shrink(&image)));
                                self.image = Some(image);
                            }
                            Err(e) => {
                                self.image = posts[self.selected].preview.as_deref().cloned();
                                self.status = if self.image.is_some() {
                                    format!("{} · {e}", t().thumbnail_only)
                                } else {
                                    format!("{} · {e}", t().photo_failed)
                                };
                            }
                        }
                    } else {
                        self.focus = Focus::Write
                    }
                }
                K::Char('R')
                    if let Some(post) = (self.posts.as_ref())
                        .and_then(|p| p.get(self.selected))
                        .filter(|p| p.id > 0) =>
                {
                    self.chats[index.unwrap()].draft.reply = Some((post.id, quote(post)));
                    self.focus = Focus::Write;
                }
                UNREPLY if let Some(i) = index => self.chats[i].draft.reply = None,
                K::Char('F')
                    if let posts = self.targets()
                        && let Some(post) = posts.first().filter(|p| p.id > 0) =>
                {
                    let snippet = if posts.len() > 1 {
                        format!("{}: {} · {}", t().marked, posts.len(), quote(post))
                    } else {
                        quote(post)
                    };
                    self.forward = Some(Forward {
                        from: self.chats[index.unwrap()].peer,
                        msgs: posts.iter().map(|p| p.id).collect(),
                        snippet,
                        to: None,
                    });
                    self.picker
                        .open(Focus::History, false, &self.chats, &self.folders);
                    self.picker.skip(index, &self.chats);
                    self.focus = Focus::Search;
                }
                K::Char('e')
                    if let Some(post) = (self.posts.as_ref())
                        .and_then(|p| p.get(self.selected))
                        .filter(|p| p.id > 0) =>
                {
                    let own = (post.reactions.iter()).find(|r| r.mine && !r.paid);
                    let choice = own.and_then(|r| REACTIONS.iter().position(|e| *e == r.emoji));
                    self.react = Some(React {
                        peer: self.chats[index.unwrap()].peer,
                        msg: post.id,
                        choice: choice.unwrap_or(0),
                    });
                }
                K::Char('y')
                    if let posts = self.targets()
                        && !posts.is_empty() =>
                {
                    let texts: Vec<_> = (posts.iter().map(|p| p.source.as_str()))
                        .filter(|s| !s.trim().is_empty())
                        .collect();
                    self.status = if texts.is_empty() {
                        t().nothing_to_copy.into()
                    } else {
                        match clipboard::copy(&texts.join("\n\n")) {
                            Ok(()) => {
                                self.marked.clear();
                                t().copied.into()
                            }
                            Err(e) => format!("{} · {e}", t().copy_failed),
                        }
                    }
                }
                K::Char('m') => match self.ackable() {
                    None => self.status = t().no_mention.into(),
                    Some((_, post)) if post.fragile => self.status = t().mention_fragile.into(),
                    Some((peer, post)) => {
                        let id = post.id;
                        let result = read_contents(client, peer, id).await;
                        self.acked(peer.id, id, result)?
                    }
                },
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
                        self.status = t().no_unread.into();
                    }
                }
                _ => self.navigate(key),
            },
        }
        Ok(())
    }
    /// Bracketed paste only inserts text, line breaks never send. The preview is read-only.
    fn paste(&mut self, text: &str) {
        let text = pasted(text);
        match self.focus {
            Focus::Write if self.markdown => {}
            Focus::Write if let Some(path) = &mut self.path => path.insert(&clean(&text)),
            Focus::Write => {
                let i = self.index().unwrap();
                self.chats[i].draft.insert(&text);
            }
            Focus::Search => {
                self.picker.query.insert(&clean(&text));
                self.picker.forget();
                self.picker.update(&self.chats, &self.folders);
                self.search_later();
            }
            _ => {}
        }
    }
    /// Sends the draft of chat `i`, with its photo if attached.
    /// On failure the text, photo and reply target stay for another try.
    async fn send(&mut self, client: &Client, i: usize) -> Result<()> {
        let chat = &mut self.chats[i];
        let draft = &chat.draft;
        if draft.text.trim().is_empty() && draft.photo.is_none() {
            return Ok(());
        }
        let (text, entities) = ui::markdown::outgoing(&draft.text);
        if text.chars().count() > draft.limit() {
            return Err(if draft.photo.is_some() {
                t().caption_too_long
            } else {
                t().too_long
            }
            .into());
        }
        let mut message = InputMessage::new()
            .text(text)
            .fmt_entities(entities)
            .reply_to(draft.reply.as_ref().map(|r| r.0));
        if let Some(photo) = &draft.photo {
            let file;
            let bytes = match photo {
                Attachment::File(path) => {
                    file = photo_file(path)?;
                    &file
                }
                Attachment::Clipboard(bytes, _) => bytes,
            };
            let name = photo
                .label()
                .file_name()
                .map(|n| n.to_string_lossy().into_owned());
            let size = bytes.len();
            let mut stream = io::Cursor::new(bytes);
            let upload = client.upload_stream(&mut stream, size, name.unwrap_or_default());
            // Nothing reaches the chat before the upload ends, so a retry is safe.
            let uploaded = timeout(PHOTO_UPLOAD, upload)
                .await
                .map_err(|_| t().photo_upload_timeout)??;
            message = message.photo(uploaded);
        }
        let sent = timeout(SEND_WAIT, client.send_message(chat.peer, message))
            .await
            .map_err(|_| t().check_history)??;
        self.undo = Some(Undo {
            peer: chat.peer,
            ids: vec![sent.id()],
            title: chat.title.clone(),
            draft: Some(std::mem::take(&mut chat.draft)),
            until: Instant::now() + UNDO,
        });
        self.arrived(i, sent.clone().into());
        if matches!(self.load, Load::After(_)) {
            self.posts = None
        }
        self.load = Load::Latest;
        self.peek = false;
        let posts = self.posts.get_or_insert_default();
        posts.insert(0, sent.into());
        posts.truncate(PAGE);
        self.selected = 0;
        self.scroll = 0;
        self.editor = false;
        self.focus = Focus::History;
        Ok(())
    }
    async fn run(
        &mut self,
        terminal: &mut DefaultTerminal,
        client: Client,
        mut live: mpsc::UnboundedReceiver<Live>,
    ) -> Result<()> {
        let mut task: Option<tokio::task::JoinHandle<Result<Batch>>> = None;
        let mut next = Instant::now();
        // An event for the open chat arrived while its history was loading.
        let mut again = false;
        let mut flush: Option<Instant> = None;
        let mut resync = Instant::now();
        // Window size the photo on screen was sent to Kitty for.
        let mut shown = None;
        // Keys pressed while a message was being sent.
        let mut queued = VecDeque::new();
        let mut reading: Option<tokio::task::JoinHandle<Result<Receipt>>> = None;
        let mut retry = Instant::now();
        let mut thumb: Option<(i64, tokio::task::JoinHandle<Result<_>>)> = None;
        let mut watch = theme::Watch::from_env();
        watch.tick(Instant::now());
        'draw: loop {
            let size = photo::kitty_size();
            let native = size.is_some();
            photo::begin(size.as_ref());
            self.sharpen();
            let size = size.filter(|_| self.image.is_some());
            let fit = (size.as_ref()).map(|s| (s.columns, s.rows, s.width, s.height));
            // Kitty keeps the photo, so a redraw for a live event does not send it again.
            let resend = fit != shown;
            if resend && shown.is_some() {
                photo::clear_kitty()?;
            }
            shown = fit;
            terminal.draw(|f| self.draw_frame(f, fit.is_some()))?;
            photo::sweep()?;
            if resend && let (Some(image), Some(size)) = (&self.image, size) {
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
            while queued.is_empty() && !event::poll(Duration::from_millis(50))? {
                let now = Instant::now();
                if watch.tick(now) {
                    continue 'draw;
                }
                let mut touched = false;
                while let Ok(event) = live.try_recv() {
                    if matches!(event, Live::Archived(_)) {
                        // It changes the lists at once, so the next key must act on a new screen.
                        flush = Some(now)
                    }
                    touched |= self.live(event, now);
                    flush.get_or_insert(now + THROTTLE);
                }
                if self.bell.take(now) {
                    let mut out = io::stdout().lock();
                    // The sound is optional, so a failed write is not an error.
                    let _ = io::Write::write_all(&mut out, b"\x07")
                        .and_then(|_| io::Write::flush(&mut out));
                }
                // Sends and history polls move chats too.
                if self.dirty {
                    flush.get_or_insert(now + THROTTLE);
                }
                if touched {
                    if task.is_some() {
                        again = true
                    } else {
                        next = next.min(now + THROTTLE)
                    }
                }
                if flush.is_some_and(|at| now >= at) {
                    flush = None;
                    if std::mem::take(&mut self.dirty) {
                        self.update_folders()
                    }
                    continue 'draw;
                }
                if self.undo.as_ref().is_some_and(|u| now >= u.until) {
                    self.undo = None;
                    continue 'draw;
                }
                if self.search_at.is_some_and(|at| now >= at) {
                    self.search_at = None;
                    if let Some(query) = self.wanted() {
                        let request = search_messages(client.clone(), query.clone());
                        let job = tokio::spawn(async move {
                            timeout(Duration::from_secs(20), request).await?
                        });
                        self.search = Some((query, job));
                    }
                }
                if self
                    .search
                    .as_ref()
                    .is_some_and(|(_, job)| job.is_finished())
                {
                    let (query, job) = self.search.take().unwrap();
                    self.searched(&query, job.await?);
                    continue 'draw;
                }
                if thumb.as_ref().is_some_and(|(_, job)| job.is_finished()) {
                    let (id, job) = thumb.take().unwrap();
                    // shortcut: a cleared cache downloads again, evict by age if that is noticeable.
                    if self.thumbs.len() >= 200 {
                        self.thumbs.clear()
                    }
                    // The blurry preview stays after a failure, Enter still opens the photo.
                    self.thumbs.insert(id, job.await?.ok().map(Arc::new));
                    continue 'draw;
                }
                if native
                    && thumb.is_none()
                    && let Some((id, media)) = self.blurry()
                {
                    let request = photo::sharp(client.clone(), media);
                    let job =
                        tokio::spawn(
                            async move { timeout(Duration::from_secs(20), request).await? },
                        );
                    thumb = Some((id, job));
                }
                if self.expire_typing(now) {
                    continue 'draw;
                }
                // Without live updates the list falls back to a slow background reload.
                if (self.stale || self.lost) && self.more.is_none() && now >= resync {
                    resync = now + Duration::from_secs(30);
                    self.resync(&client);
                    continue 'draw;
                }
                if reading.as_ref().is_some_and(|job| job.is_finished()) {
                    match reading.take().unwrap().await? {
                        Ok(receipt) => self.confirm_read(receipt),
                        Err(e) => {
                            self.status = format!("{} · {e}", t().read_failed);
                            retry = Instant::now() + Duration::from_secs(10);
                        }
                    }
                    continue 'draw;
                }
                if self.scoping.as_ref().is_some_and(|job| job.is_finished()) {
                    if let Ok(Some(scopes)) = self.scoping.take().unwrap().await {
                        self.scopes = scopes;
                        self.dirty = true;
                    }
                    continue 'draw;
                }
                if self.more.as_ref().is_some_and(|job| job.is_finished()) {
                    let replace = std::mem::take(&mut self.replace);
                    let silent = std::mem::take(&mut self.silent);
                    match self.more.take().unwrap().await? {
                        Ok(chats) if replace => {
                            let old = self.chat_position();
                            self.set_chats(chats);
                            let new = self.chat_position();
                            if old.map(|p| p.0) != new.map(|p| p.0) || !silent && old != new {
                                if let Some(job) = task.take() {
                                    job.abort()
                                }
                                self.reopen(old);
                            }
                        }
                        Ok(more) if !more.is_empty() => {
                            self.chats.extend(more);
                            self.update_folders();
                        }
                        Err(e) => {
                            self.stale |= silent;
                            self.status = format!("{} · {e}", t().chats_incomplete)
                        }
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
                    next = if std::mem::take(&mut again) {
                        Instant::now() + THROTTLE
                    } else if self.focus == Focus::Search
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
            let input = match queued.pop_front() {
                Some(event) => event,
                None => event::read()?,
            };
            let key = match input {
                Event::Key(k) if k.kind != event::KeyEventKind::Release => {
                    let code = if k.modifiers.contains(Mod::CONTROL) && self.image.is_none() {
                        ctrl_key(self.focus, k.code)
                    } else {
                        self.normal_key(k.code)
                    };
                    if ctrl_c(&k)
                        || !matches!(self.focus, Focus::Search | Focus::Write)
                            && !self.overlay()
                            && code == K::Char('q')
                    {
                        return Ok(());
                    }
                    code
                }
                Event::Paste(text) => {
                    self.paste(&text);
                    K::Null
                }
                _ => continue,
            };
            if matches!(key, K::Char('s' | 'ы'))
                && matches!(self.focus, Focus::History | Focus::Chats)
                && !self.overlay()
                && let Some(i) = self.index()
            {
                self.status = t().opening_summary.into();
                terminal.draw(|f| self.draw(f))?;
                self.status = match summary::open(
                    terminal,
                    &client,
                    &self.summaries,
                    &self.chats[i],
                    &mut watch,
                )
                .await
                {
                    Ok(()) => String::new(),
                    Err(e) => e.to_string(),
                };
                continue;
            }
            if matches!(key, K::Char(',' | 'б'))
                && matches!(self.focus, Focus::Folders | Focus::History | Focus::Chats)
                && !self.overlay()
            {
                self.status = match settings::open(terminal, self, &mut watch) {
                    Ok(()) => String::new(),
                    Err(e) => e.to_string(),
                };
                // The open chat may need its labels in another language.
                next = Instant::now();
                continue;
            }
            let old_load = self.load;
            let sending =
                self.focus == Focus::Write && !self.markdown && self.path.is_none() && key == SEND;
            let undoing = key == UNSEND && self.undoable().is_some();
            let forwarding = self.image.is_none() && self.confirming() && key == SEND;
            let refresh = !self.overlay()
                && matches!(self.focus, Focus::History | Focus::Chats)
                && matches!(key, K::Char('r') | K::F(5));
            if self.image.is_none() {
                self.status = if sending {
                    t().sending
                } else if forwarding {
                    t().forwarding
                } else if undoing {
                    t().undoing
                } else if refresh {
                    t().refreshing
                } else if self.react.is_some() && key == K::Enter {
                    t().sending_reaction
                } else if self.focus == Focus::Chats
                    && matches!(key, K::Char('U' | 'M'))
                    && !self.overlay()
                {
                    t().changing_chat
                } else if self.focus == Focus::History
                    && key == K::Char('m')
                    && self.ackable().is_some_and(|(_, p)| !p.fragile)
                {
                    t().reading_mention
                } else if self.focus == Focus::History
                    && key == K::Enter
                    && self
                        .posts
                        .as_ref()
                        .and_then(|p| p.get(self.selected))
                        .is_some_and(|p| p.photo.is_some())
                {
                    t().loading_photo
                } else {
                    ""
                }
                .into();
                if !self.status.is_empty() {
                    terminal.draw(|f| self.draw(f))?;
                }
            }
            // A photo send bounds its upload and message itself.
            let photo = sending
                && self
                    .index()
                    .is_some_and(|i| self.chats[i].draft.photo.is_some());
            let request = async {
                if photo {
                    Ok(self.key(&client, key).await)
                } else {
                    timeout(Duration::from_secs(30), self.key(&client, key)).await
                }
            };
            let done = if sending {
                tokio::select! {
                    done = request => Some(done),
                    quit = interrupted(&mut queued) => {
                        if quit? {
                            return Ok(());
                        }
                        None
                    }
                }
            } else {
                Some(request.await)
            };
            let Some(done) = done else {
                // The message may have left already. Keys meant for after it do not apply.
                queued.clear();
                self.status = t().check_history.into();
                if let Some(job) = task.take() {
                    job.abort()
                }
                next = Instant::now() + Duration::from_millis(180);
                continue;
            };
            match done {
                Ok(Ok(())) => {}
                Ok(Err(e)) => self.status = e.to_string(),
                Err(_) => {
                    self.status = if forwarding {
                        self.forward_lost()
                    } else if sending {
                        t().check_history
                    } else if undoing {
                        // Deleting twice is safe, so the key gets another try.
                        if let Some(undo) = &mut self.undo {
                            undo.until = Instant::now() + UNDO
                        }
                        self.stale = true;
                        self.repoll = true;
                        t().undo_failed
                    } else {
                        t().timed_out
                    }
                    .into()
                }
            }
            let changed = old != self.chat_position();
            let reacted = std::mem::take(&mut self.repoll);
            if changed || refresh || sending || reacted || old_load != self.load {
                if let Some(job) = task.take() {
                    job.abort()
                }
                next = Instant::now() + Duration::from_millis(180);
            }
            if changed {
                self.reopen(old);
            }
        }
    }
}
#[tokio::main]
async fn main() -> Result<()> {
    if env::args().nth(1).as_deref() == Some("--version") {
        println!("tgtui {}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }
    // A broken file must not keep the client from starting: the settings screen reports it.
    let config = settings::path()
        .and_then(|path| settings::read(&path))
        .unwrap_or_default();
    i18n::init(settings::lang(&config));
    let (client, updates) = login().await?;
    // Fetched once so saved summaries open offline.
    let summaries = data_dir()?
        .join("summaries")
        .join(client.get_me().await?.id().to_string());
    let dense_file = data_dir()?.join("one-line-list");
    let mut app = App {
        summaries,
        dense: dense_file.exists(),
        dense_file: Some(dense_file),
        bell: Bell {
            enabled: settings::sound(settings::var("TGTUI_SOUND"), &config),
            ..Bell::default()
        },
        ..App::default()
    };
    app.dialogs(&client).await?;
    // Started after the first dialogs so the session knows the peers needed to fill gaps.
    let live = listen(client.clone(), updates);
    let mut terminal = ratatui::try_init()?;
    if let Err(error) = execute!(io::stdout(), event::EnableBracketedPaste) {
        ratatui::restore();
        return Err(error.into());
    }
    // Lets terminals with the kitty keyboard protocol report Ctrl+Enter apart from Enter.
    let enhanced = crossterm::terminal::supports_keyboard_enhancement().unwrap_or(false)
        && execute!(
            io::stdout(),
            event::PushKeyboardEnhancementFlags(
                event::KeyboardEnhancementFlags::DISAMBIGUATE_ESCAPE_CODES
            )
        )
        .is_ok();
    if enhanced {
        let hook = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            let _ = execute!(io::stdout(), event::PopKeyboardEnhancementFlags);
            hook(info)
        }));
    }
    let result = app.run(&mut terminal, client, live).await;
    photo::begin(None);
    let _ = photo::sweep();
    if app.image.is_some() && photo::kitty_size().is_some() {
        let _ = photo::clear_kitty();
    }
    if enhanced {
        let _ = execute!(io::stdout(), event::PopKeyboardEnhancementFlags);
    }
    ratatui::restore();
    execute!(io::stdout(), event::DisableBracketedPaste)?;
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn api_id_is_asked_for_only_when_unknown() {
        let some = |s: &str| Some(s.to_string());
        let never = || -> io::Result<String> { panic!("asked") };
        assert_eq!(api_id(some("1"), some("2"), never).unwrap(), 1);
        assert_eq!(api_id(None, some("2\n"), never).unwrap(), 2);
        assert_eq!(api_id(None, some("junk"), || Ok("3\n".into())).unwrap(), 3);
        assert!(api_id(some("junk"), some("2"), never).is_err());
        assert!(api_id(None, None, || Ok(String::new())).is_err());
    }
}
