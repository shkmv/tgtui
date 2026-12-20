use crate::{Chat, Peer, PeerRef, clean, tl};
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
    pub muted: bool,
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
            muted: settings
                .mute_until
                .is_some_and(|t| i64::from(t) > jiff::Timestamp::now().as_second()),
            archived,
            marked,
            pinned,
        })
    }
}

pub struct Folder {
    pub id: i32,
    pub title: String,
    pub rows: Vec<usize>,
    pub row: usize,
    pub unread: usize,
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
}

pub fn build(chats: &[Chat], filters: &[DialogFilter]) -> Vec<Folder> {
    let mut folders = Vec::new();
    let mut add = |id, title: &str, rows: Vec<usize>| {
        let unread = rows.iter().filter(|&&i| chats[i].unread()).count();
        folders.push(Folder {
            id,
            title: title.into(),
            rows,
            row: 0,
            unread,
        });
    };
    add(0, "Все чаты", (0..chats.len()).collect());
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
        let mut rows: Vec<_> = chats
            .iter()
            .enumerate()
            .filter(|(_, c)| {
                !excluded.contains(&c.peer.id)
                    && (included.contains(&c.peer.id)
                        || matches!(filter,DialogFilter::Filter(f) if matches_filter(c,f)))
            })
            .map(|(i, _)| i)
            .collect();
        rows.sort_by_key(|&i| {
            pinned
                .iter()
                .position(|id| *id == chats[i].peer.id)
                .unwrap_or(usize::MAX)
        });
        add(id, &clean(&title.text), rows);
    }
    type Group = (&'static str, fn(&Chat) -> bool);
    let groups: [Group; 7] = [
        ("Непрочитанные", Chat::unread),
        ("Закреплённые", |c| c.info.pinned),
        ("Личные", |c| {
            matches!(c.info.kind, Kind::Contact | Kind::Private)
        }),
        ("Группы", |c| c.info.kind == Kind::Group),
        ("Каналы", |c| c.info.kind == Kind::Channel),
        ("Боты", |c| c.info.kind == Kind::Bot),
        ("Архив", |c| c.info.archived),
    ];
    for (n, (title, predicate)) in groups.into_iter().enumerate() {
        let rows: Vec<_> = chats
            .iter()
            .enumerate()
            .filter(|(_, c)| predicate(c))
            .map(|(i, _)| i)
            .collect();
        if !rows.is_empty() {
            add(-1 - n as i32, title, rows)
        }
    }
    folders
}
