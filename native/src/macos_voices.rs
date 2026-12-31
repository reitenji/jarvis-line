//! Use the same installed names for setup validation and desktop selection.
use std::process::{Command, Stdio};

pub fn installed() -> Option<Vec<(String, String)>> {
    let out = Command::new("/usr/bin/say")
        .args(["-v", "?"])
        .stdin(Stdio::null())
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let listing = String::from_utf8_lossy(&out.stdout);
    let names = voice_names(&listing)
        .map(|(name, code)| (name.to_owned(), code.to_owned()))
        .collect::<Vec<_>>();
    (!names.is_empty()).then_some(names)
}

// The profile stores the exact name accepted by say. The locale is only for
// sorting and display. Some installed variants share a selectable name.
fn voice_names(listing: &str) -> impl Iterator<Item = (&str, &str)> {
    let mut seen = std::collections::HashSet::new();
    listing.lines().filter_map(move |line| {
        let fields = line.split_once('#')?.0.trim_end();
        let (name, locale) = fields.rsplit_once(char::is_whitespace)?;
        let name = name.trim();
        let code = locale.split(['_', '-']).next()?;
        (!name.is_empty() && seen.insert(name)).then_some((name, code))
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn voice_labels_keep_spaces_and_ignore_duplicate_names() {
        assert_eq!(
            super::voice_names("Samantha (Enhanced)   en_US  # Hello\nAva    en_UK # Test\nAva    en_UK # Another sample\n")
                .collect::<Vec<_>>(),
            [("Samantha (Enhanced)", "en"), ("Ava", "en")]
        );
    }
}
