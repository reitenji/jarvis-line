//! The only identity allowed to cross the playback boundary is the same
//! short, local hash as Activity. No messages, file names or raw session IDs.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Playback {
    Anonymous,
    Chat(&'static str, [u8; 12]),
}

impl Playback {
    pub fn parse(data: &[u8]) -> Option<Self> {
        if data == b"JL1\n" {
            return Some(Self::Anonymous);
        }
        let s = std::str::from_utf8(data)
            .ok()?
            .strip_prefix("JL2 ")?
            .strip_suffix('\n')?;
        let (source, id) = s.split_once(' ')?;
        let name = match source {
            "codex" => "Codex",
            "claude" => "Claude Code",
            "antigravity" => "Antigravity",
            _ => return None,
        };
        let hash: [u8; 12] = id.as_bytes().try_into().ok()?;
        hash.iter()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(b))
            .then_some(Self::Chat(name, hash))
    }
}

#[test]
fn marker_rejects_unknown_sources_invalid_ids_and_trailing_data() {
    for data in [
        "JL2 manual 123456789abc\n",
        "JL2 codex private-data\n",
        "JL2 claude 0123456\n",
        "JL2 codex 0123456789ab\nextra",
        "JL2 codex ABCDEFabcdef\n",
    ] {
        assert_eq!(Playback::parse(data.as_bytes()), None);
    }
}
