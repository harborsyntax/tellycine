//! The page phones add playlists from, which is only served while its address is on screen.

use crate::library::Library;
use crate::log;
use crate::settings_view::{PhoneShown, code};
use phone::Server;
use platform::device;
use std::net::Ipv4Addr;
use std::path::Path;
use std::time::{Duration, Instant};

/// How often to see whether the TV's address has changed, as when it's just been connected.
const LOOK: Duration = Duration::from_secs(2);

pub struct PhonePage {
    looked: Instant,
    host: Option<Ipv4Addr>,
    server: Option<Server>,
    pub shown: PhoneShown,
}

impl PhonePage {
    pub fn open(library: &Library, now: Instant) -> PhonePage {
        let shown = PhoneShown { address: None, added: Vec::new() };
        let mut page = PhonePage { looked: now, host: None, server: None, shown };
        page.look(library);
        page
    }

    pub fn update(&mut self, library: &Library, now: Instant) {
        if now - self.looked >= LOOK {
            self.looked = now;
            self.look(library);
        }
    }

    fn look(&mut self, library: &Library) {
        let host = device::address();
        if host == self.host {
            return;
        }
        self.host = host;
        self.server = host.and_then(|host| {
            let folder = library.file.parent().unwrap_or(Path::new(""));
            Server::start(host, folder, library.adder()).map_err(|e| log!("the page for phones: {e}")).ok()
        });
        self.shown.address = self.server.as_ref().map(|server| (server.address.clone(), code(&server.address)));
        log!("the page for phones {}", if self.server.is_some() { "is open" } else { "has no network to be on" });
    }

    pub fn added(&mut self, name: String) {
        self.shown.added.push(name);
    }
}
