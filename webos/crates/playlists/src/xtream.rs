//! The Xtream Codes API, `player_api.php`. Servers differ in how they write things (numbers as text,
//! empty text for nothing, objects for lists), so every value is read loosely.

use crate::address::{decode, encode};
use serde::de::{DeserializeSeed, Deserializer, IgnoredAny, MapAccess, SeqAccess, Visitor};
use serde_json::{Map, Value};
use std::fmt;

/// Builds one account's addresses.
#[derive(Clone, PartialEq, Eq)]
pub struct Login {
    pub server: String,
    pub username: String,
    pub password: String,
}

impl Login {
    pub fn new(server: &str, username: &str, password: &str) -> Login {
        Login { server: tidy_server(server), username: username.into(), password: password.into() }
    }

    pub fn api(&self, action: Option<&str>) -> String {
        let action = action.map(|a| format!("&action={a}")).unwrap_or_default();
        format!(
            "{}/player_api.php?username={}&password={}{action}",
            self.server,
            encode(&self.username),
            encode(&self.password)
        )
    }

    pub fn guide(&self) -> String {
        format!("{}/xmltv.php?username={}&password={}", self.server, encode(&self.username), encode(&self.password))
    }

    pub fn live(&self, id: &str, extension: &str) -> String {
        format!("{}/live/{}/{}/{id}.{extension}", self.server, encode(&self.username), encode(&self.password))
    }

    /// The login in an M3U link, such as `http://host:8080/get.php?username=u&password=p&type=m3u_plus`
    /// or, from XUI.one, `http://host:8080/playlist/u/p/m3u_plus`.
    pub fn from_link(link: &str) -> Option<Login> {
        let link = link.trim();
        let (scheme, rest) = link.split_once("://")?;
        if !["http", "https"].contains(&scheme.to_ascii_lowercase().as_str()) {
            return None;
        }
        let path = rest.split(['?', '#']).next()?;
        let mut parts = path.split('/');
        if let (Some(host), Some(list), Some(user), Some(password)) =
            (parts.next(), parts.next(), parts.next(), parts.next())
            && list.eq_ignore_ascii_case("playlist")
            && ![host, user, password].contains(&"")
        {
            return Some(Login::new(&format!("{scheme}://{host}"), &decode(user), &decode(password)));
        }
        let (_, query) = link.split_once('?')?;
        if !link.to_ascii_lowercase().contains("get.php") {
            return None;
        }
        let value = |name: &str| {
            let found = query.split('&').filter_map(|p| p.split_once('=')).rfind(|(n, _)| n.eq_ignore_ascii_case(name));
            found.map(|(_, value)| decode(value)).filter(|value| !value.trim().is_empty())
        };
        Some(Login::new(link, &value("username")?, &value("password")?))
    }
}

/// The server's address, without what people paste along with it.
fn tidy_server(typed: &str) -> String {
    let typed = typed.trim();
    let lower = typed.to_ascii_lowercase();
    let mut address = if lower.starts_with("http://") || lower.starts_with("https://") {
        typed.to_owned()
    } else {
        format!("http://{typed}")
    };
    let host = address.find("://").map_or(0, |at| at + 3);
    let path = address[host..].find('/').map_or(address.len(), |at| host + at);
    let page = ["/player_api.php", "/get.php", "/xmltv.php", "/panel_api.php"]
        .iter()
        .filter_map(|page| address[path..].find(page))
        .min();
    address.truncate(page.map_or_else(|| address.find('?').unwrap_or(address.len()), |at| path + at));
    address.trim_end_matches('/').to_owned()
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Account {
    pub works: bool,
    pub message: Option<String>,
    /// How many streams it allows at once.
    pub connections: Option<i64>,
    /// How it sends live channels: `ts`, `m3u8`.
    pub formats: Vec<String>,
}

impl Account {
    /// The ending to ask for channels with.
    pub fn live_extension(&self) -> &str {
        if self.formats.is_empty() || self.formats.iter().any(|f| f == "ts") { "ts" } else { &self.formats[0] }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Category {
    pub id: String,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Channel {
    pub id: String,
    pub name: String,
    pub number: Option<i64>,
    pub category: Option<String>,
    pub logo: Option<String>,
    pub guide_id: Option<String>,
    pub catchup_days: Option<i64>,
}

fn text(from: &Map<String, Value>, name: &str) -> Option<String> {
    let text = match from.get(name)? {
        Value::String(text) => text.trim().to_owned(),
        Value::Number(number) => number.to_string(),
        Value::Bool(yes) => yes.to_string(),
        _ => return None,
    };
    (!text.is_empty() && text != "null").then_some(text)
}

fn number(from: &Map<String, Value>, name: &str) -> Option<i64> {
    if let Some(Value::Bool(yes)) = from.get(name) {
        return Some(i64::from(*yes));
    }
    let text = text(from, name)?;
    text.parse().ok().or_else(|| text.parse::<f64>().ok().map(|n| n as i64))
}

/// Reads the answer to a login. `None` if the server doesn't have the API.
pub fn account(answer: &[u8]) -> Option<Account> {
    let answer: Value = serde_json::from_str(&String::from_utf8_lossy(answer)).ok()?;
    let user = answer.get("user_info")?;
    let nothing = Map::new();
    let user = user.as_object().unwrap_or(&nothing);
    let formats = user.get("allowed_output_formats").and_then(Value::as_array);
    Some(Account {
        works: number(user, "auth") == Some(1),
        message: text(user, "message"),
        connections: number(user, "max_connections"),
        formats: formats.into_iter().flatten().filter_map(Value::as_str).map(str::to_owned).collect(),
    })
}

pub fn categories(answer: &[u8]) -> Result<Vec<Category>, String> {
    let mut out = Vec::new();
    each(answer, |from| {
        if let Some(id) = text(&from, "category_id") {
            out.push(Category { name: text(&from, "category_name").unwrap_or_else(|| id.clone()), id });
        }
    })?;
    Ok(out)
}

/// Reads `get_live_streams`, giving each channel as it's found.
pub fn channels(answer: &[u8], mut channel: impl FnMut(Channel)) -> Result<(), String> {
    each(answer, |from| {
        let Some(id) = text(&from, "stream_id") else { return };
        channel(Channel {
            name: text(&from, "name").or_else(|| text(&from, "title")).unwrap_or_else(|| id.clone()),
            number: number(&from, "num"),
            category: text(&from, "category_id"),
            logo: text(&from, "stream_icon"),
            guide_id: text(&from, "epg_channel_id"),
            catchup_days: (number(&from, "tv_archive") == Some(1))
                .then(|| number(&from, "tv_archive_duration"))
                .flatten(),
            id,
        });
    })
}

/// Goes through the objects in a list, or in an object some servers send instead, one at a time.
fn each(answer: &[u8], object: impl FnMut(Map<String, Value>)) -> Result<(), String> {
    struct Each<F>(F);

    impl<'a, F: FnMut(Map<String, Value>)> Visitor<'a> for Each<F> {
        type Value = ();

        fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
            f.write_str("a list")
        }

        fn visit_seq<A: SeqAccess<'a>>(mut self, mut list: A) -> Result<(), A::Error> {
            while let Some(value) = list.next_element::<Value>()? {
                if let Value::Object(object) = value {
                    self.0(object);
                }
            }
            Ok(())
        }

        fn visit_map<A: MapAccess<'a>>(mut self, mut map: A) -> Result<(), A::Error> {
            while let Some((_, value)) = map.next_entry::<IgnoredAny, Value>()? {
                if let Value::Object(object) = value {
                    self.0(object);
                }
            }
            Ok(())
        }

        // `null` and `false` are how some say there's nothing.
        fn visit_unit<E>(self) -> Result<(), E> {
            Ok(())
        }

        fn visit_bool<E>(self, _: bool) -> Result<(), E> {
            Ok(())
        }
    }

    impl<'a, F: FnMut(Map<String, Value>)> DeserializeSeed<'a> for Each<F> {
        type Value = ();

        fn deserialize<D: Deserializer<'a>>(self, from: D) -> Result<(), D::Error> {
            from.deserialize_any(self)
        }
    }

    let answer = String::from_utf8_lossy(answer);
    if answer.trim().is_empty() {
        return Ok(());
    }
    // The error says a line and column, never what's there.
    Each(object)
        .deserialize(&mut serde_json::Deserializer::from_str(&answer))
        .map_err(|e| format!("the server's answer isn't a list ({:?} at {})", e.classify(), e.column()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all(answer: &str) -> Vec<Channel> {
        let mut out = Vec::new();
        channels(answer.as_bytes(), |channel| out.push(channel)).unwrap();
        out
    }

    #[test]
    fn reads_an_account() {
        let account = account(
            br#"{"user_info":{"username":"u","auth":1,"status":"Active","exp_date":"1767225600",
               "max_connections":"2","active_cons":0,"allowed_output_formats":["m3u8","ts"]},
               "server_info":{"timezone":"Europe/London"}}"#,
        )
        .unwrap();
        assert!(account.works);
        assert_eq!(account.connections, Some(2));
        assert_eq!(account.live_extension(), "ts");
        assert_eq!(Account { formats: vec!["m3u8".into()], ..account }.live_extension(), "m3u8");
    }

    #[test]
    fn tells_whether_a_server_has_the_api() {
        let works = |answer: &str| account(answer.as_bytes()).map(|a| a.works);
        assert_eq!(works(r#"{"user_info":{"auth":1,"status":"Active"},"server_info":{}}"#), Some(true));
        assert_eq!(works(r#"{"user_info":{"auth":0}}"#), Some(false));
        assert_eq!(works(r#"{"user_info":[]}"#), Some(false));
        assert_eq!(works("#EXTM3U\n#EXTINF:-1,Channel"), None);
        assert_eq!(works(r#"{"error":"not found"}"#), None);
        assert_eq!(works(""), None);
    }

    #[test]
    fn reads_loosely_written_channels() {
        let channels = all(
            r#"[{"num":1,"name":"Chan 1","stream_type":"live","stream_id":101,"stream_icon":"","epg_channel_id":"c1",
                "added":"1700000000","category_id":"5","tv_archive":1,"tv_archive_duration":"7"},
               {"num":"2","name":" Two ","stream_id":"202","stream_icon":"http://i","category_id":null,"tv_archive":"0"},
               {"name":"No id"}, 7]"#,
        );
        assert_eq!(channels.len(), 2);
        assert_eq!((channels[0].id.as_str(), &channels[0].logo), ("101", &None));
        assert_eq!((channels[0].number, channels[0].catchup_days), (Some(1), Some(7)));
        assert_eq!((channels[1].number, channels[1].catchup_days), (Some(2), None));
        assert_eq!((channels[1].name.as_str(), &channels[1].category), ("Two", &None));
    }

    #[test]
    fn a_list_can_come_as_an_object_or_not_at_all() {
        let found = categories(br#"{"a":{"category_id":"1","category_name":"News","parent_id":0}}"#).unwrap();
        assert_eq!(found, [Category { id: "1".into(), name: "News".into() }]);
        assert!(all("[]").is_empty() && all("null").is_empty() && all("").is_empty());
        // Cut short, as when a download fails: not to be taken for a short list.
        assert!(channels(br#"[{"stream_id":1},{"stream_"#, |_| {}).is_err());
        assert!(channels(b"<html>", |_| {}).is_err());
    }

    #[test]
    fn builds_addresses() {
        let login = Login::new("example.com:8080/player_api.php?x=1", "us er", "p@ss");
        assert_eq!(login.server, "http://example.com:8080");
        assert_eq!(login.live("1", "m3u8"), "http://example.com:8080/live/us%20er/p%40ss/1.m3u8");
        assert_eq!(
            login.api(Some("get_live_streams")),
            "http://example.com:8080/player_api.php?username=us%20er&password=p%40ss&action=get_live_streams"
        );
        assert_eq!(tidy_server("https://h/"), "https://h");
        assert_eq!(tidy_server("h/panel/get.php?a=b"), "http://h/panel");
    }

    #[test]
    fn finds_the_login_in_an_m3u_link() {
        let found = |link: &str| Login::from_link(link).map(|l| (l.server, l.username, l.password));
        let is = |a: &str, b: &str, c: &str| Some((a.to_owned(), b.to_owned(), c.to_owned()));
        assert_eq!(
            found("http://h:80/get.php?username=a&password=b&type=m3u_plus&output=ts"),
            is("http://h:80", "a", "b")
        );
        // XUI.one's links have the login in the path.
        assert_eq!(found("http://h:8080/playlist/a%20b/c/m3u_plus?output=hls"), is("http://h:8080", "a b", "c"));
        assert_eq!(found("http://h/lists/mine.m3u"), None);
        assert_eq!(found("http://h/get.php?username=&password=b"), None);
    }
}
