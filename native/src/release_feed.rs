use serde_json::Value;

pub fn stable(s: &str) -> Option<[u64; 3]> {
    let mut parts = s.split('.');
    let mut number = || {
        let part = parts.next()?;
        let n = part.parse::<u64>().ok()?;
        (n.to_string() == part).then_some(n)
    };
    let version = [number()?, number()?, number()?];
    parts.next().is_none().then_some(version)
}

pub fn platform_release<'a>(feed: &'a Value, prefix: &str) -> Option<&'a Value> {
    feed.as_array()?
        .iter()
        .filter_map(|entry| {
            if entry["draft"] != false || entry["prerelease"] != false {
                return None;
            }
            let tag = entry["tag_name"].as_str()?.strip_prefix(prefix)?;
            Some((stable(tag)?, entry))
        })
        .max_by_key(|(version, _)| *version)
        .map(|(_, entry)| entry)
}
