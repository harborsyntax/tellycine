//! Works out which of a guide's channels each of a playlist's channels gets its programmes from.
//!
//! Each gets them from a single one: the one with exactly its id, or else the first with its name.
//! Without that, a channel matched by name ("BBC One") would pick up every region's version of it, and
//! show each programme several times.

use std::collections::HashMap;

#[derive(Clone, Copy)]
struct Owner {
    /// The guide's channel, by its place in `feeds`.
    source: usize,
    /// By its id, which a name can't take over.
    exact: bool,
}

pub struct Matcher {
    /// The playlist's guide ids, in lower case, and their places.
    wanted: HashMap<String, usize>,
    owners: Vec<Option<Owner>>,
    /// The guide's channels that feed any, by their ids in lower case.
    sources: HashMap<String, usize>,
    /// The playlist's channels each of those feeds.
    feeds: Vec<Vec<usize>>,
}

impl Matcher {
    /// `wanted` are the playlist's guide ids, in lower case. From here on they go by their places.
    pub fn new(wanted: &[String]) -> Matcher {
        Matcher {
            wanted: wanted.iter().enumerate().map(|(i, id)| (id.clone(), i)).collect(),
            owners: vec![None; wanted.len()],
            sources: HashMap::new(),
            feeds: Vec::new(),
        }
    }

    /// One of the guide's channels, which it lists before their programmes.
    pub fn channel(&mut self, id: &str, names: &[String]) {
        let id = id.trim().to_lowercase();
        if let Some(target) = self.wanted.get(&id).copied() {
            self.claim(target, &id, true);
        }
        for name in names {
            if let Some(target) = self.wanted.get(&name.trim().to_lowercase()).copied()
                && self.owners[target].is_none()
            {
                self.claim(target, &id, false);
            }
        }
    }

    /// Whose programmes the ones for this channel of the guide are.
    pub fn targets(&mut self, id: &str) -> &[usize] {
        let id = id.trim().to_lowercase();
        // Some guides have programmes for channels they don't list.
        if let Some(target) = self.wanted.get(&id).copied()
            && !self.owners[target].is_some_and(|owner| owner.exact)
        {
            self.claim(target, &id, true);
        }
        self.sources.get(&id).map_or(&[], |source| &self.feeds[*source])
    }

    fn claim(&mut self, target: usize, id: &str, exact: bool) {
        let old = self.owners[target];
        if old.is_some_and(|owner| owner.exact) {
            return;
        }
        let source = *self.sources.entry(id.to_owned()).or_insert_with(|| {
            self.feeds.push(Vec::new());
            self.feeds.len() - 1
        });
        if let Some(old) = old {
            self.feeds[old.source].retain(|fed| *fed != target);
        }
        self.feeds[source].push(target);
        self.owners[target] = Some(Owner { source, exact });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn matcher(wanted: &[&str]) -> Matcher {
        Matcher::new(&wanted.iter().map(|id| (*id).to_owned()).collect::<Vec<_>>())
    }

    fn channel(matcher: &mut Matcher, id: &str, names: &[&str]) {
        matcher.channel(id, &names.iter().map(|name| (*name).to_owned()).collect::<Vec<_>>());
    }

    #[test]
    fn only_the_first_channel_matched_by_name_feeds_a_playlist_channel() {
        let mut m = matcher(&["bbc one"]);
        channel(&mut m, "bbc1.london", &["BBC One"]);
        channel(&mut m, "bbc1.scotland", &["BBC One"]);
        channel(&mut m, "bbc1.hd", &["BBC One", "BBC One HD"]);
        assert_eq!(m.targets("BBC1.London"), [0]);
        assert!(m.targets("bbc1.scotland").is_empty());
        assert!(m.targets("bbc1.hd").is_empty());
    }

    #[test]
    fn an_exact_id_beats_a_name_whichever_comes_first() {
        let mut m = matcher(&["bbc1.uk"]);
        channel(&mut m, "bbc1.alt", &["bbc1.uk"]);
        channel(&mut m, "BBC1.UK", &["BBC One"]);
        assert_eq!(m.targets("bbc1.uk"), [0]);
        assert!(m.targets("bbc1.alt").is_empty());
        // A later name can't take it back.
        channel(&mut m, "bbc1.other", &["bbc1.uk"]);
        assert!(m.targets("bbc1.other").is_empty());
    }

    #[test]
    fn one_of_the_guides_channels_can_feed_several() {
        let mut m = matcher(&["news.uk", "news 24"]);
        channel(&mut m, "news.uk", &["News 24"]);
        assert_eq!(m.targets("news.uk"), [0, 1]);
    }

    #[test]
    fn channels_the_guide_doesnt_list_still_match_by_id() {
        let mut m = matcher(&["sport.1"]);
        assert_eq!(m.targets("Sport.1"), [0]);
        assert!(m.targets("unknown").is_empty());
    }
}
