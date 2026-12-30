//! Starting with the TV. It keeps a list of its inputs, such as HDMI 1, and comes on to the one that was
//! last used. An app can ask to be on that list.

use crate::luna::Luna;
use std::sync::mpsc::{Receiver, channel};

/// Puts the app on the list, or takes it off. The answer comes later.
pub fn set(app: &str, name: &str, on: bool) -> Receiver<Result<(), String>> {
    let (sender, receiver) = channel();
    let (method, payload) = if on {
        let about = format!(
            r#"{{"appId":"{app}","pigImage":"","mvpdIcon":"","type":"MVPD_IP","label":"{name}","description":"{name}","showPopup":false}}"#
        );
        ("addDevice", about)
    } else {
        ("deleteDevice", format!(r#"{{"appId":"{app}"}}"#))
    };
    let answer = sender.clone();
    let asked = Luna::open().and_then(|luna| {
        luna.call(&format!("luna://com.webos.service.eim/{method}"), &payload, move |said| {
            let went = if said.replace(' ', "").contains("\"returnValue\":true") { Ok(()) } else { Err(said) };
            let _ = answer.send(went);
        })
    });
    if let Err(why) = asked {
        let _ = sender.send(Err(why));
    }
    receiver
}
