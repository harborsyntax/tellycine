//! What's on. Channels' programmes are read from the database on a thread of their own and kept in
//! memory, so that nothing on screen ever waits for them.

use crate::channels::Known;
use crate::log;
use platform::device;
use std::collections::HashMap;
use std::path::Path;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Condvar, Mutex};
use store::Channel;
pub use store::guide::Programme;
use store::guide::Schedules;

/// How many channels' programmes are kept.
const KEPT: usize = 400;

pub type Schedule = Arc<[Programme]>;
/// A playlist, and a channel's name in its guide.
type Key = (i64, String);

#[derive(Default)]
struct Wishes {
    /// The next is at the end.
    wanted: Vec<Key>,
    reading: Option<Key>,
    /// Goes up when there's a new guide.
    round: u32,
}

struct Held {
    schedule: Schedule,
    round: u32,
    /// When it was last wanted.
    used: u64,
}

enum Answer {
    Schedule(Key, u32, Schedule),
    Known(Known),
}

#[derive(Default)]
pub struct Guide {
    held: HashMap<Key, Held>,
    wishes: Arc<(Mutex<Wishes>, Condvar)>,
    answers: Option<Receiver<Answer>>,
    /// Which channels have programmes, until that's been taken.
    known: Option<Known>,
    round: u32,
    turn: u64,
    waiting: bool,
}

impl Guide {
    /// Reads guides from those kept with this database, once they're wanted.
    pub fn open(database: &Path) -> Guide {
        let wishes = Arc::<(Mutex<Wishes>, Condvar)>::default();
        let (answer, answers) = channel();
        let (theirs, database) = (wishes.clone(), database.to_owned());
        std::thread::spawn(move || read(&database, &theirs, &answer));
        Guide { wishes, answers: Some(answers), ..Guide::default() }
    }

    /// There are new programmes. The old ones stay until they've been read.
    pub fn renew(&mut self) {
        self.round += 1;
    }

    /// Takes what's been read, and has these channels' programmes read next, in this order.
    pub fn want<'a>(&mut self, channels: impl Iterator<Item = &'a Channel>) {
        for answer in self.answers.iter().flat_map(Receiver::try_iter) {
            match answer {
                Answer::Schedule(key, round, schedule) => {
                    self.held.insert(key, Held { schedule, round, used: self.turn });
                }
                Answer::Known(known) => self.known = Some(known),
            }
        }
        self.turn += 1;
        let mut wanted = Vec::new();
        for key in channels.filter_map(key) {
            match self.held.get_mut(&key) {
                Some(held) => {
                    held.used = self.turn;
                    if held.round != self.round {
                        wanted.push(key);
                    }
                }
                None => wanted.push(key),
            }
        }
        if self.held.len() > KEPT {
            let mut used: Vec<u64> = self.held.values().map(|held| held.used).collect();
            used.sort_unstable();
            let oldest = used[used.len() - KEPT * 3 / 4];
            self.held.retain(|_, held| held.used >= oldest);
        }
        wanted.reverse();
        let (wishes, wake) = &*self.wishes;
        let mut wishes = wishes.lock().unwrap_or_else(|e| e.into_inner());
        wanted.retain(|key| wishes.reading.as_ref() != Some(key));
        self.waiting = !wanted.is_empty() || wishes.reading.is_some();
        if wishes.wanted != wanted || wishes.round != self.round {
            (wishes.wanted, wishes.round) = (wanted, self.round);
            wake.notify_one();
        }
    }

    /// Which channels have programmes, if that's been read since last time.
    pub fn take_known(&mut self) -> Option<Known> {
        self.known.take()
    }

    /// Whether anything's still being read.
    pub fn waiting(&self) -> bool {
        self.waiting && self.answers.is_some()
    }

    /// A channel's programmes, if they've been read. Empty if there are none.
    pub fn of(&self, channel: &Channel) -> Option<&Schedule> {
        Some(&self.held.get(&key(channel)?)?.schedule)
    }

    /// What's on a channel now, and next.
    pub fn now(&self, channel: &Channel, time: i64) -> (Option<&Programme>, Option<&Programme>) {
        let Some(schedule) = self.of(channel) else { return (None, None) };
        let next = schedule.partition_point(|p| p.start <= time);
        let now = next.checked_sub(1).map(|i| &schedule[i]).filter(|p| p.stop > time);
        (now, schedule.get(next))
    }
}

fn key(channel: &Channel) -> Option<Key> {
    Some((channel.playlist, channel.guide_id.clone().filter(|id| !id.is_empty())?))
}

fn read(database: &Path, wishes: &(Mutex<Wishes>, Condvar), answers: &Sender<Answer>) {
    let mut schedules = match Schedules::open(database) {
        Ok(schedules) => schedules,
        Err(e) => return log!("the guide couldn't be opened: {e}"),
    };
    // It runs for as long as the app does, and mustn't hold the picture up.
    device::give_way();
    let mut round = 0;
    let mut failed = false;
    // Which channels have any is read after every new guide, once what's on screen has been.
    let mut known = None;
    let mut any = false;
    let (wishes, wake) = wishes;
    loop {
        let key = {
            let mut wishes = wishes.lock().unwrap_or_else(|e| e.into_inner());
            loop {
                if round != wishes.round {
                    round = wishes.round;
                    schedules.renew();
                }
                if let Some(key) = wishes.wanted.pop() {
                    wishes.reading = Some(key.clone());
                    any = true;
                    break Some(key);
                }
                if any && known != Some(round) {
                    known = Some(round);
                    break None;
                }
                wishes = wake.wait(wishes).unwrap_or_else(|e| e.into_inner());
            }
        };
        let mut trouble = |schedules: &mut Schedules, e| {
            if !std::mem::replace(&mut failed, true) {
                log!("the guide couldn't be read: {e}");
            }
            schedules.renew();
        };
        let answer = match key {
            Some(key) => {
                let schedule = schedules.of(key.0, &key.1).unwrap_or_else(|e| {
                    trouble(&mut schedules, e);
                    Vec::new()
                });
                Answer::Schedule(key, round, schedule.into())
            }
            None => match schedules.known() {
                Ok(known) => Answer::Known(known),
                Err(e) => {
                    trouble(&mut schedules, e);
                    continue;
                }
            },
        };
        let sent = answers.send(answer);
        wishes.lock().unwrap_or_else(|e| e.into_inner()).reading = None;
        if sent.is_err() {
            return;
        }
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::channels::tests::channel as made;

    pub fn programme(start: i64, stop: i64, title: &str) -> Programme {
        Programme { start, stop, title: title.into(), description: None, category: None }
    }

    /// A guide that's all been read already.
    pub fn guide(all: Vec<(&Channel, Vec<Programme>)>) -> Guide {
        let held = |(channel, programmes): (&Channel, Vec<Programme>)| {
            (key(channel).unwrap(), Held { schedule: programmes.into(), round: 0, used: 0 })
        };
        Guide { held: all.into_iter().map(held).collect(), ..Guide::default() }
    }

    #[test]
    fn whats_on_now_and_next() {
        let channel = made(1, "a", None, 0);
        let guide =
            guide(vec![(&channel, vec![programme(10, 20, "A"), programme(20, 30, "B"), programme(40, 50, "C")])]);
        let at = |time| {
            let (now, next) = guide.now(&channel, time);
            (now.map(|p| p.title.as_str()), next.map(|p| p.title.as_str()))
        };
        assert_eq!(at(5), (None, Some("A")));
        assert_eq!(at(10), (Some("A"), Some("B")));
        assert_eq!(at(20), (Some("B"), Some("C")));
        assert_eq!(at(35), (None, Some("C")));
        assert_eq!(at(50), (None, None));
        assert_eq!(guide.now(&made(1, "other", None, 0), 10), (None, None));
    }

    #[test]
    fn only_so_many_are_kept_and_the_latest_wishes_come_first() {
        let channels: Vec<Channel> = (0..KEPT + 200).map(|i| made(1, &format!("c{i}"), None, 0)).collect();
        let mut guide = guide(channels.iter().map(|c| (c, Vec::new())).collect());
        for (used, channel) in (0..).zip(&channels) {
            guide.held.get_mut(&key(channel).unwrap()).unwrap().used = used;
        }
        guide.turn = 600;
        guide.want(channels[500..510].iter());
        assert!(guide.held.len() <= KEPT && guide.of(&channels[505]).is_some());
        assert!(!guide.waiting);
        // After a new guide they're read again, and shown meanwhile.
        guide.renew();
        guide.want(channels[500..503].iter());
        assert!(guide.of(&channels[501]).is_some());
        let wanted: Vec<String> = guide.wishes.0.lock().unwrap().wanted.iter().map(|k| k.1.clone()).collect();
        assert_eq!(wanted, ["c502", "c501", "c500"]);
    }
}
