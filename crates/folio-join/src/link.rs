//! `folio://join?server=…&room=…&ticket=…`: what somebody gets who is invited to a folio.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use url::Url;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Link {
    /// The address of the server.
    pub server: Url,
    pub room: String,
    /// Lets them in the first time.
    pub ticket: String,
    /// Where the folio is, in words of who made the link: `Harbour Legal › Deals`. Only SynckHub
    /// says so.
    pub place: Option<String>,
    /// The server cannot read the folio, and every app runs the room itself.
    #[serde(default)]
    pub sealed: bool,
}

impl Link {
    pub fn parse(text: &str) -> Option<Self> {
        let link = Url::parse(text.trim()).ok()?;
        if link.scheme() != "folio" || link.host_str() != Some("join") {
            return None;
        }
        let get = |name: &str| {
            let mut all = link.query_pairs();
            let value = all.find(|(key, _)| key == name)?.1.into_owned();
            (!value.is_empty()).then_some(value)
        };
        let server = Url::parse(&get("server")?).ok()?;
        let is_here = matches!(server.host_str(), Some("127.0.0.1" | "localhost" | "[::1]"));
        // What people write goes over no network that others can read.
        let is_safe = server.scheme() == "https" || server.scheme() == "http" && is_here;
        (is_safe && !server.cannot_be_a_base()).then_some(Self {
            server,
            room: get("room")?,
            ticket: get("ticket")?,
            place: get("place"),
            sealed: get("sealed").as_deref() == Some("1"),
        })
    }

    /// The address of the room, or of something in it.
    pub(crate) fn address(&self, more: &[&str]) -> Url {
        let mut address = self.server.clone();
        if let Ok(mut path) = address.path_segments_mut() {
            let rooms: &[&str] = match self.sealed {
                true => &["v1", "public", "sealed-rooms"],
                false => &["rooms"],
            };
            path.pop_if_empty()
                .extend(rooms)
                .push(&self.room)
                .extend(more);
        }
        address
    }

    /// The name of its folder: the same for every ticket. The app of SynckHub on this computer has
    /// another address each time that it starts.
    pub fn key(&self) -> String {
        let is_here = self.server.host_str() == Some("127.0.0.1");
        let name = match self.sealed && is_here {
            true => format!("sealed\n{}", self.room),
            false => format!("{}\n{}", self.server, self.room),
        };
        let hash = format!("{:x}", Sha256::digest(name.as_bytes()));
        hash[..32].to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_are_read() {
        let link =
            "folio://join?server=https%3A%2F%2Fa.example%2Fx&room=Deals%2FA%20b.folio&ticket=k";
        let link = Link::parse(link).unwrap();
        assert_eq!(link.room, "Deals/A b.folio");
        assert_eq!(link.place, None);
        assert_eq!(
            link.address(&["files", "00"]).as_str(),
            "https://a.example/x/rooms/Deals%2FA%20b.folio/files/00"
        );
        let link = "folio://join?server=https%3A%2F%2Fa.example&room=r&ticket=k&place=Acme+%E2%80%BA+Deals";
        assert_eq!(Link::parse(link).unwrap().place.unwrap(), "Acme › Deals");
        let sealed = |port: u16, ticket: &str| {
            let server = format!("http%3A%2F%2F127.0.0.1%3A{port}");
            let link = format!("folio://join?server={server}&room=r&ticket={ticket}&sealed=1");
            Link::parse(&link).unwrap()
        };
        assert_eq!(
            sealed(1234, "k").address(&["open"]).as_str(),
            "http://127.0.0.1:1234/v1/public/sealed-rooms/r/open"
        );
        assert_eq!(sealed(1234, "k").key(), sealed(4321, "l").key());
        for wrong in [
            "folio://join?server=http%3A%2F%2Fa.example&room=r&ticket=k",
            "folio://join?server=https%3A%2F%2Fa.example&room=&ticket=k",
            "https://join?server=https%3A%2F%2Fa.example&room=r&ticket=k",
        ] {
            assert_eq!(Link::parse(wrong), None);
        }
    }
}
