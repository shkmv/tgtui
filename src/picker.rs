use crate::{Chat, Draft, Focus, K, folders::Folder};
use nucleo_matcher::{
    Matcher, Utf32Str,
    pattern::{AtomKind, CaseMatching, Normalization, Pattern},
};

pub struct Hit {
    pub index: usize,
    pub positions: Vec<u32>,
    score: u32,
}

#[derive(Default)]
pub struct Picker {
    pub previous: Focus,
    pub folders: bool,
    pub query: Draft,
    pub hits: Vec<Hit>,
    pub selected: usize,
    matcher: Matcher,
}

impl Picker {
    pub fn open(&mut self, previous: Focus, folders: bool, chats: &[Chat], groups: &[Folder]) {
        self.previous = previous;
        self.folders = folders;
        self.query = Draft::default();
        self.update(chats, groups);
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
        let len = if self.folders {
            groups.len()
        } else {
            chats.len()
        };
        for index in 0..len {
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
                    score,
                });
            }
        }
        self.hits.sort_by_key(|hit| std::cmp::Reverse(hit.score));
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
                    self.update(chats, groups)
                }
            }
        }
    }
}
