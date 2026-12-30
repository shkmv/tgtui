use crate::{
    Chat, Draft, Focus, Found, K, Post,
    folders::{Folder, everyone},
};
use nucleo_matcher::{
    Matcher, Utf32Str,
    pattern::{AtomKind, CaseMatching, Normalization, Pattern},
};

pub struct Hit {
    pub index: usize,
    pub positions: Vec<u32>,
    /// Index in `Picker::found` when the chat was found by a message, not by its title.
    pub post: Option<usize>,
    score: u32,
}

/// State of the search in messages for the current query.
#[derive(Default, Clone, Copy, PartialEq, Eq)]
pub enum Search {
    #[default]
    Off,
    Running,
    Done,
    Failed,
}

#[derive(Default)]
pub struct Picker {
    pub previous: Focus,
    pub folders: bool,
    pub query: Draft,
    pub hits: Vec<Hit>,
    pub selected: usize,
    /// The newest found message of each chat, newest first.
    pub found: Vec<Found>,
    pub search: Search,
    matcher: Matcher,
}

impl Picker {
    pub fn open(&mut self, previous: Focus, folders: bool, chats: &[Chat], groups: &[Folder]) {
        self.previous = previous;
        self.folders = folders;
        self.query = Draft::default();
        self.forget();
        self.update(chats, groups);
    }

    /// Drops the found messages, which belong to the query before.
    pub fn forget(&mut self) {
        self.found.clear();
        self.search = Search::Off;
    }

    /// The message the selected hit was found by.
    pub fn post(&self) -> Option<&Post> {
        Some(&self.found[self.current()?.post?].1)
    }

    /// Selects the previously opened chat when the current one comes first, so Enter goes back.
    pub fn skip(&mut self, current: Option<usize>, chats: &[Chat]) {
        if let [first, second, ..] = &self.hits[..]
            && Some(first.index) == current
            && chats[second.index].opened > 0
        {
            self.selected = 1
        }
    }

    pub fn current(&self) -> Option<&Hit> {
        self.hits.get(self.selected)
    }

    pub fn update(&mut self, chats: &[Chat], groups: &[Folder]) {
        let pattern = Pattern::new(
            &self.query.text,
            CaseMatching::Ignore,
            Normalization::Smart,
            AtomKind::Fuzzy,
        );
        let mut buf = Vec::new();
        self.selected = 0;
        self.hits.clear();
        let order: Vec<_> = if self.folders {
            (0..groups.len()).collect()
        } else {
            everyone(chats, groups).collect()
        };
        for index in order {
            let name = if self.folders {
                &groups[index].title
            } else {
                &chats[index].title
            };
            let mut positions = Vec::new();
            let title = Utf32Str::new(name, &mut buf);
            if let Some(score) = pattern.indices(title, &mut self.matcher, &mut positions) {
                positions.sort_unstable();
                positions.dedup();
                self.hits.push(Hit {
                    index,
                    positions,
                    post: None,
                    score,
                });
            }
        }
        // Equal hits, as with an empty query: recently opened chats first, then the list order.
        self.hits.sort_by_key(|hit| {
            let opened = if self.folders {
                0
            } else {
                chats[hit.index].opened
            };
            std::cmp::Reverse((hit.score, opened))
        });
        // Chats missing from the list, such as ones left long ago, cannot be opened.
        for (n, (peer, _)) in self.found.iter().enumerate() {
            if let Some(index) = chats.iter().position(|c| c.peer.id == *peer) {
                self.hits.push(Hit {
                    index,
                    positions: Vec::new(),
                    post: Some(n),
                    score: 0,
                })
            }
        }
    }

    pub fn key(&mut self, key: K, chats: &[Chat], groups: &[Folder]) {
        let last = self.hits.len().saturating_sub(1);
        match key {
            K::Up | K::BackTab => self.selected = self.selected.checked_sub(1).unwrap_or(last),
            K::Down | K::Tab => {
                self.selected = if self.selected >= last {
                    0
                } else {
                    self.selected + 1
                }
            }
            K::PageUp => self.selected = self.selected.saturating_sub(10),
            K::PageDown => self.selected = (self.selected + 10).min(last),
            _ => {
                let len = self.query.text.len();
                self.query.key(key);
                if len != self.query.text.len() {
                    self.forget();
                    self.update(chats, groups)
                }
            }
        }
    }
}
