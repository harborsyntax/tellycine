//! Channels' logos. They're fetched on threads of their own and the last ones used are kept in memory,
//! so that nothing on screen ever waits for them.

use crate::log;
use platform::device;
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};
use store::logos::{self, Logo, Wrong};
use ui::Picture;

/// How many logos are kept in memory. One takes up to 15 KB.
const KEPT: usize = 400;
/// How many are fetched at once.
const FETCHERS: usize = 3;
/// How long to leave one whose server couldn't manage it, and a server that's failed twice running.
const AGAIN: Duration = Duration::from_secs(5 * 60);
const FAILS: u32 = 2;
/// Darker than this, out of 255, and a logo that's partly clear needs something light behind it.
const DARK: u64 = 60;

/// A channel's logo, or what's shown in its place.
#[derive(Clone, Debug, PartialEq)]
pub struct Badge {
    pub letters: String,
    pub logo: Option<Shown>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Shown {
    pub picture: Picture,
    /// Whether it needs something light behind it.
    pub dark: bool,
}

type Address = Arc<str>;

#[derive(Default)]
struct Wishes {
    /// The next is first.
    wanted: Vec<Address>,
    /// Those that aren't among the ones kept on the TV, so have to be fetched.
    missing: HashSet<Address>,
    /// Being read or fetched now.
    busy: Vec<Address>,
    /// How many times running each server's failed, and when it last did.
    servers: HashMap<String, (u32, Instant)>,
    /// How many have been fetched, weren't there or couldn't be shown, and failed.
    counts: [u32; 3],
}

struct Held {
    logo: Option<Shown>,
    /// When to try again, if it didn't work.
    again: Option<Instant>,
    /// When it was last wanted.
    used: u64,
}

struct Answer {
    address: Address,
    logo: Option<Logo>,
    again: Option<Instant>,
}

type Shared = Arc<(Mutex<Wishes>, Condvar)>;

#[derive(Default)]
pub struct Logos {
    /// Whether they're shown.
    pub on: bool,
    held: HashMap<Address, Held>,
    wishes: Shared,
    answers: Option<Receiver<Answer>>,
    turn: u64,
    waiting: bool,
}

fn lock(wishes: &Mutex<Wishes>) -> MutexGuard<'_, Wishes> {
    wishes.lock().unwrap_or_else(|e| e.into_inner())
}

/// A channel's initials.
fn letters(name: &str) -> String {
    let words = name.split([' ', '-', '_', '|', ':']);
    let mut words = words.filter(|word| word.starts_with(char::is_alphanumeric));
    let first = |word: &str, count: usize| word.chars().take(count).collect::<String>();
    let letters = match (words.next(), words.next()) {
        (None, _) => return "•".into(),
        (Some(only), None) => first(only, 2),
        (Some(one), Some(two)) => first(one, 1) + &first(two, 1),
    };
    letters.to_uppercase()
}

/// Whether it's too dark to see on something dark, and what's behind it shows.
fn is_dark(logo: &Logo) -> bool {
    let (mut light, mut solid) = (0, 0);
    for pixel in logo.pixels.chunks_exact(4) {
        let [red, green, blue, opacity] = [pixel[0], pixel[1], pixel[2], pixel[3]].map(u64::from);
        light += (red * 3 + green * 6 + blue) / 10;
        solid += opacity;
    }
    let whole = u64::from(logo.width) * u64::from(logo.height) * 255;
    solid > 0 && light * 255 / solid < DARK && solid * 10 < whole * 9
}

fn shown(logo: Logo) -> Option<Shown> {
    let dark = is_dark(&logo);
    Some(Shown { picture: Picture::new(logo.width as usize, logo.height as usize, logo.pixels)?, dark })
}

impl Logos {
    /// Fetches logos once they're wanted, and keeps them in this file.
    pub fn open(file: &Path, on: bool) -> Logos {
        let wishes = Shared::default();
        let (answer, answers) = channel();
        // The public test streams' database is only in memory, so theirs is too.
        let kept = if file.is_absolute() { logos::Logos::open(file) } else { logos::Logos::in_memory() };
        match kept {
            Ok(kept) => {
                let kept = Arc::new(Mutex::new(kept));
                for fetches in std::iter::once(false).chain([true; FETCHERS]) {
                    let (wishes, kept, answer) = (wishes.clone(), kept.clone(), answer.clone());
                    std::thread::spawn(move || work(fetches, &kept, &wishes, &answer));
                }
            }
            Err(e) => log!("the logos couldn't be opened: {e}"),
        }
        Logos { on, wishes, answers: Some(answers), ..Logos::default() }
    }

    /// Takes what's been fetched, and has these fetched next, in this order.
    pub fn want<'a>(&mut self, addresses: impl Iterator<Item = &'a Address>) {
        for Answer { address, logo, again } in self.answers.iter().flat_map(Receiver::try_iter) {
            self.held.insert(address, Held { logo: logo.and_then(shown), again, used: self.turn });
        }
        self.turn += 1;
        let now = Instant::now();
        let mut wanted: Vec<Address> = Vec::new();
        for address in addresses.filter(|_| self.on) {
            match self.held.get_mut(address) {
                Some(held) if held.again.is_none_or(|again| now < again) => held.used = self.turn,
                _ if !wanted.contains(address) => wanted.push(address.clone()),
                _ => {}
            }
        }
        if self.held.len() > KEPT {
            let mut used: Vec<u64> = self.held.values().map(|held| held.used).collect();
            used.sort_unstable();
            let oldest = used[used.len() - KEPT * 3 / 4];
            self.held.retain(|_, held| held.used >= oldest);
        }
        self.waiting = !wanted.is_empty();
        let (wishes, wake) = &*self.wishes;
        let mut wishes = lock(wishes);
        if wishes.wanted != wanted {
            wishes.missing.retain(|address| wanted.contains(address));
            wishes.wanted = wanted;
            wake.notify_all();
        }
    }

    /// Whether any are still on their way.
    pub fn waiting(&self) -> bool {
        self.waiting && self.answers.is_some()
    }

    /// What to show for a channel. `None` if logos aren't shown.
    pub fn of(&self, name: &str, address: Option<&Address>) -> Option<Badge> {
        let logo = || self.held.get(address?)?.logo.clone();
        self.on.then(|| Badge { letters: letters(name), logo: logo() })
    }
}

/// "example.com" from an address, or nothing if it isn't one.
fn server(address: &str) -> &str {
    let rest = address.split_once("://").map_or("", |(_, rest)| rest);
    let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
    host.rsplit('@').next().unwrap_or_default()
}

/// Reads the logos kept on the TV, or fetches those that aren't, for as long as the app runs.
fn work(fetches: bool, kept: &Mutex<logos::Logos>, shared: &(Mutex<Wishes>, Condvar), answers: &Sender<Answer>) {
    // It mustn't hold the picture up.
    device::give_way();
    let kept = || kept.lock().unwrap_or_else(|e| e.into_inner());
    let (wishes, wake) = shared;
    loop {
        let address = {
            let mut wishes = lock(wishes);
            loop {
                let own =
                    |address: &&Address| wishes.missing.contains(*address) == fetches && !wishes.busy.contains(address);
                if let Some(address) = wishes.wanted.iter().find(own).cloned() {
                    wishes.busy.push(address.clone());
                    break address;
                }
                wishes = wake.wait(wishes).unwrap_or_else(|e| e.into_inner());
            }
        };
        let known = kept().get(&address, device::now()).ok().flatten();
        let answer = if fetches {
            let old = known.and_then(|known| known.logo);
            Some(get(&address, old, wishes, |logo| {
                let _ = kept().keep(&address, logo, device::now());
            }))
        } else {
            known.filter(|known| !known.old).map(|known| (known.logo, None))
        };
        let done = answer.is_some();
        if let Some((logo, again)) = answer
            && answers.send(Answer { address: address.clone(), logo, again }).is_err()
        {
            return;
        }
        let mut wishes = lock(wishes);
        wishes.busy.retain(|busy| *busy != address);
        if done {
            wishes.wanted.retain(|wanted| *wanted != address);
            wishes.missing.remove(&address);
        } else {
            wishes.missing.insert(address);
            wake.notify_all();
        }
    }
}

/// Fetches a logo, or gives the old one if it can't. Also gives when to try again, if that's soon.
fn get(
    address: &Address,
    old: Option<Logo>,
    wishes: &Mutex<Wishes>,
    keep: impl FnOnce(Option<&Logo>),
) -> (Option<Logo>, Option<Instant>) {
    let server = server(address).to_owned();
    let failing = lock(wishes).servers.get(&server).copied();
    let down = failing.filter(|(fails, last)| *fails >= FAILS && last.elapsed() < AGAIN);
    if let Some((_, last)) = down {
        return (old, Some(last + AGAIN));
    }
    let fetched = if server.is_empty() { Err(Wrong::Nothing("not an address".into())) } else { logos::fetch(address) };
    let now = Instant::now();
    let (which, answer) = match fetched {
        Ok(logo) => {
            keep(Some(&logo));
            (0, (Some(logo), None))
        }
        Err(Wrong::Nothing(_)) => {
            keep(None);
            (1, (None, None))
        }
        Err(Wrong::Server(_)) => (2, (old, Some(now + AGAIN))),
    };
    let mut wishes = lock(wishes);
    if which == 2 {
        let failed = wishes.servers.entry(server).or_insert((0, now));
        *failed = (failed.0 + 1, now);
    } else {
        wishes.servers.remove(&server);
    }
    wishes.counts[which] += 1;
    let counts = wishes.counts;
    // Without saying which, as addresses can have logins in them.
    if counts.iter().sum::<u32>().is_multiple_of(50) {
        log!("logos: {} fetched, {} with nothing to show, {} failed", counts[0], counts[1], counts[2]);
    }
    answer
}

#[cfg(test)]
mod tests {
    use super::*;

    fn logo(pixel: [u8; 4], clear: usize) -> Logo {
        let pixels = (0..100).flat_map(|i| if i < clear { [0; 4] } else { pixel }).collect();
        Logo { width: 10, height: 10, pixels }
    }

    #[test]
    fn initials_are_the_first_two_words() {
        assert_eq!(letters("BBC One HD"), "BO");
        assert_eq!(letters("UK| sky news"), "US");
        assert_eq!(letters("Dave"), "DA");
        assert_eq!(letters("#### | ####"), "•");
        assert_eq!(letters(""), "•");
    }

    #[test]
    fn dark_logos_that_are_partly_clear_need_something_light_behind() {
        assert!(is_dark(&logo([10, 10, 30, 255], 50)));
        assert!(!is_dark(&logo([10, 10, 30, 255], 0)));
        assert!(!is_dark(&logo([200, 180, 30, 255], 50)));
        // Half clear and black, which isn't any lighter for that.
        assert!(is_dark(&logo([0, 0, 0, 128], 0)));
    }

    #[test]
    fn servers_are_told_apart_without_logins() {
        assert_eq!(server("https://me:secret@logos.example.com:8080/a.png?x=1"), "logos.example.com:8080");
        assert_eq!(server("http://example.com"), "example.com");
        assert_eq!(server("/images/a.png"), "");
    }

    #[test]
    fn whats_on_screen_is_asked_for_once_and_comes_back() {
        let address = |i: usize| -> Address { format!("nowhere{i}").into() };
        let mut logos = Logos::open(Path::new("in memory"), true);
        let all: Vec<Address> = (0..20).map(address).collect();
        let started = Instant::now();
        logos.want(all.iter().chain(&all));
        assert!(logos.waiting());
        while logos.waiting() {
            assert!(started.elapsed() < Duration::from_secs(10), "they never came");
            std::thread::sleep(Duration::from_millis(2));
            logos.want(all.iter());
        }
        assert_eq!(logos.held.len(), 20);
        assert_eq!(logos.of("BBC One", Some(&all[3])), Some(Badge { letters: "BO".into(), logo: None }));
        // Nothing's asked for while they're off.
        logos.on = false;
        logos.want([address(50)].iter());
        assert!(!logos.waiting() && logos.of("BBC One", None).is_none());
    }
}
