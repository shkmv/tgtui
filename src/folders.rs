use crate::{Chat, Peer, PeerRef, clean, i18n::t, tl};
use grammers_session::types::PeerId;
use tl::enums::{DialogFilter, InputPeer, TextWithEntities};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Contact,
    Private,
    Group,
    Channel,
    Bot,
}

pub struct Info {
    pub kind: Kind,
    pub archived: bool,
    /// Muted by the chat's own notification settings. The bell and folder filters use only this.
    pub muted: bool,
    /// The chat has no own mute setting and follows the default of its notification scope.
    pub scoped: bool,
    pub marked: bool,
    pub pinned: bool,
    pub saved: bool,
}

impl Info {
    pub fn new(peer: &Peer, dialog: &tl::enums::Dialog) -> Option<Self> {
        let (notify, pinned, archived, marked) = match dialog {
            tl::enums::Dialog::Dialog(d) => (
                &d.notify_settings,
                d.pinned,
                d.folder_id == Some(1),
                d.unread_mark,
            ),
            tl::enums::Dialog::Community(d) => (&d.notify_settings, d.pinned, false, false),
            tl::enums::Dialog::Folder(_) => return None,
        };
        let tl::enums::PeerNotifySettings::Settings(settings) = notify;
        Some(Self {
            kind: match peer {
                Peer::User(u) if u.is_bot() => Kind::Bot,
                Peer::User(u) if u.contact() => Kind::Contact,
                Peer::User(_) => Kind::Private,
                Peer::Group(_) | Peer::Community(_) => Kind::Group,
                Peer::Channel(_) => Kind::Channel,
            },
            saved: matches!(peer,Peer::User(u) if u.is_self()),
            muted: muted(notify),
            scoped: settings.mute_until.is_none(),
            archived,
            marked,
            pinned,
        })
    }
    /// Takes the chat's own notification settings, as changed live.
    pub fn notify(&mut self, settings: &tl::enums::PeerNotifySettings) {
        let tl::enums::PeerNotifySettings::Settings(s) = settings;
        self.muted = muted(settings);
        self.scoped = s.mute_until.is_none();
    }
}

/// Whether each notification scope is muted by default, from the account settings.
#[derive(Default, Clone, Copy, PartialEq, Eq, Debug)]
pub struct Scopes {
    pub users: bool,
    pub chats: bool,
    pub broadcasts: bool,
}

/// How much an unread chat asks for. Every chat has at most one level.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Level {
    /// Unread mentions or replies to the user, even in a muted chat.
    Mention,
    /// Unread and not muted.
    Alert,
    /// Unread and muted.
    Quiet,
}

/// Id of the folder with the chats marked `@` or `!`.
pub const ATTENTION: i32 = -8;
pub const ARCHIVE: i32 = -7;

/// Folder ids behind the keys 1-9. The place of a folder does not depend on which folders are
/// empty right now, so a key always means the same folder.
pub fn numbered(filters: &[DialogFilter]) -> Vec<i32> {
    let own = filters.iter().filter_map(|filter| match filter {
        DialogFilter::Default => None,
        DialogFilter::Filter(f) => Some(f.id),
        DialogFilter::Chatlist(f) => Some(f.id),
    });
    // Private, groups, channels, bots and the archive.
    let mut ids: Vec<_> = [0, ATTENTION].into_iter().chain(own).collect();
    ids.extend([-3, -4, -5, -6, ARCHIVE]);
    ids.truncate(9);
    ids
}

/// Every chat once, the archive last. "All chats" leaves archived chats out.
pub fn everyone(chats: &[Chat], folders: &[Folder]) -> impl Iterator<Item = usize> {
    let rows = |id| {
        let folder = folders.iter().find(move |f| f.id == id);
        folder.into_iter().flat_map(|f| f.rows.iter().copied())
    };
    // An open chat may be kept in a folder it has left, so the flag decides.
    (rows(0).filter(|&i| !chats[i].info.archived))
        .chain(rows(ARCHIVE).filter(|&i| chats[i].info.archived))
}

/// A notification scope: private chats and bots, groups, or channels.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Scope {
    Users,
    Chats,
    Broadcasts,
}

impl Scopes {
    pub fn set(&mut self, scope: Scope, muted: bool) {
        *match scope {
            Scope::Users => &mut self.users,
            Scope::Chats => &mut self.chats,
            Scope::Broadcasts => &mut self.broadcasts,
        } = muted
    }
}

/// Settings mute while `mute_until` lies in the future.
pub fn muted(settings: &tl::enums::PeerNotifySettings) -> bool {
    let tl::enums::PeerNotifySettings::Settings(s) = settings;
    s.mute_until
        .is_some_and(|t| i64::from(t) > jiff::Timestamp::now().as_second())
}

pub struct Folder {
    pub id: i32,
    pub title: String,
    pub rows: Vec<usize>,
    pub row: usize,
}

fn peers(list: &[InputPeer], saved: Option<PeerId>) -> impl Iterator<Item = PeerId> {
    list.iter().filter_map(move |p| match p {
        InputPeer::Empty => None,
        InputPeer::PeerSelf => saved,
        _ => Some(PeerRef::from(p).id),
    })
}

fn matches_filter(c: &Chat, f: &tl::types::DialogFilter) -> bool {
    if (f.exclude_archived && c.info.archived)
        || (f.exclude_read && !c.unread())
        || (f.exclude_muted && c.info.muted)
    {
        return false;
    }
    match c.info.kind {
        Kind::Contact => f.contacts,
        Kind::Private => f.non_contacts,
        Kind::Bot => f.bots,
        Kind::Group => f.groups,
        Kind::Channel => f.broadcasts,
    }
}

impl Chat {
    pub fn unread(&self) -> bool {
        self.unread > 0 || self.info.marked
    }
    /// Muted by its own settings or, without them, by the default of its scope.
    pub fn quiet(&self, scopes: &Scopes) -> bool {
        self.info.muted
            || self.info.scoped
                && match self.info.kind {
                    Kind::Contact | Kind::Private | Kind::Bot => scopes.users,
                    Kind::Group => scopes.chats,
                    Kind::Channel => scopes.broadcasts,
                }
    }
    /// Unread mentions or replies to the user, shown as `@` even in muted chats.
    pub fn mentioned(&self) -> bool {
        self.mentions > 0
    }
    /// Unread and not muted, shown as `!`.
    pub fn alert(&self, scopes: &Scopes) -> bool {
        self.unread() && !self.quiet(scopes)
    }
    pub fn level(&self, scopes: &Scopes) -> Option<Level> {
        if self.mentioned() {
            Some(Level::Mention)
        } else if self.alert(scopes) {
            Some(Level::Alert)
        } else {
            self.unread().then_some(Level::Quiet)
        }
    }
    /// One-to-one chat where Telegram reports read receipts and typing.
    pub fn private(&self) -> bool {
        matches!(self.info.kind, Kind::Contact | Kind::Private | Kind::Bot) && !self.info.saved
    }
}

/// `keep` names a folder id and the index of its open chat, which stays there even when it
/// no longer matches.
pub fn build(
    chats: &[Chat],
    filters: &[DialogFilter],
    scopes: &Scopes,
    keep: Option<(i32, usize)>,
) -> Vec<Folder> {
    let mut folders = Vec::new();
    let mut add = |id, title: &str, rows: Vec<usize>| {
        folders.push(Folder {
            id,
            title: title.into(),
            rows,
            row: 0,
        });
    };
    // Pinned chats stay on top, chats with live messages follow, the rest keep the server order.
    let mut order: Vec<usize> = (0..chats.len()).collect();
    order.sort_by_key(|&i| {
        let chat = &chats[i];
        let top = chat.info.pinned && !chat.info.archived;
        std::cmp::Reverse(if top { u64::MAX } else { chat.bumped })
    });
    let listed = |i: usize| !chats[i].info.archived;
    let all = order.iter().copied();
    add(
        0,
        t().all_chats,
        all.filter(|&i| keep == Some((0, i)) || listed(i)).collect(),
    );
    let waiting: Vec<_> = (order.iter().copied())
        .filter(|&i| keep == Some((ATTENTION, i)) || chats[i].mentioned() || chats[i].alert(scopes))
        .collect();
    // Shown even when empty, so the keys in the folder column have no gap.
    add(ATTENTION, t().attention, waiting);
    let mut own_unread = false;
    let saved = chats.iter().find(|c| c.info.saved).map(|c| c.peer.id);
    for filter in filters {
        let (id, TextWithEntities::Entities(title), pins, include, exclude) = match filter {
            DialogFilter::Default => continue,
            DialogFilter::Filter(f) => (
                f.id,
                &f.title,
                &f.pinned_peers,
                &f.include_peers,
                f.exclude_peers.as_slice(),
            ),
            DialogFilter::Chatlist(f) => {
                (f.id, &f.title, &f.pinned_peers, &f.include_peers, &[][..])
            }
        };
        let pinned: Vec<_> = peers(pins, saved).collect();
        let included: std::collections::HashSet<_> = peers(include, saved)
            .chain(pinned.iter().copied())
            .collect();
        let excluded: std::collections::HashSet<_> = peers(exclude, saved).collect();
        let mut rows: Vec<_> = order
            .iter()
            .copied()
            .filter(|&i| {
                let c = &chats[i];
                keep == Some((id, i))
                    || !excluded.contains(&c.peer.id)
                        && (included.contains(&c.peer.id)
                            || matches!(filter,DialogFilter::Filter(f) if matches_filter(c,f)))
            })
            .collect();
        rows.sort_by_key(|&i| {
            pinned
                .iter()
                .position(|id| *id == chats[i].peer.id)
                .unwrap_or(usize::MAX)
        });
        let title = clean(&title.text);
        own_unread |= title.trim().to_lowercase() == t().unread_folder.to_lowercase();
        add(id, &title, rows);
    }
    type Group = (&'static str, fn(&Chat) -> bool);
    let groups: [Group; 7] = [
        (t().unread_folder, Chat::unread),
        (t().pinned, |c| c.info.pinned),
        (t().private, |c| {
            matches!(c.info.kind, Kind::Contact | Kind::Private)
        }),
        (t().groups, |c| c.info.kind == Kind::Group),
        (t().channels, |c| c.info.kind == Kind::Channel),
        (t().bots, |c| c.info.kind == Kind::Bot),
        (t().archive, |c| c.info.archived),
    ];
    for (n, (title, predicate)) in groups.into_iter().enumerate() {
        let id = -1 - n as i32;
        let rows: Vec<_> = order
            .iter()
            .copied()
            .filter(|&i| {
                keep == Some((id, i)) || (id == ARCHIVE || listed(i)) && predicate(&chats[i])
            })
            .collect();
        // A Telegram folder with the same name replaces the built-in unread one.
        if !rows.is_empty() && !(id == -1 && own_unread) {
            add(id, title, rows)
        }
    }
    folders
}
