use std::io;
pub(crate) fn merge(old: &str, snippet: &str, replace: bool) -> io::Result<String> {
    let newline = if old.contains("\r\n") { "\r\n" } else { "\n" };
    let block = snippet.trim_end_matches('\n').replace('\n', newline);
    let (mut start, mut end, mut offset, mut heading) = (None, None, 0, false);
    for line in old.split_inclusive('\n') {
        let text = line.trim_end_matches(['\n', '\r']);
        match text {
            "<!-- jarvis-line:begin -->" if start.replace(offset).is_some() => {
                return Err(io::Error::other("duplicate begin marker"))
            }
            "<!-- jarvis-line:end -->" if end.replace(offset + text.len()).is_some() => {
                return Err(io::Error::other("duplicate end marker"))
            }
            s if s.trim_end() == "## Jarvis Line" => heading = true,
            _ => (),
        }
        offset += line.len();
    }
    match (start, end) {
        (Some(a), Some(b)) if a < b && replace => Ok(format!("{}{block}{}", &old[..a], &old[b..])),
        (Some(a), Some(b)) if a < b => Ok(old.to_string()),
        (None, None) if heading && replace => {
            Err(io::Error::other("unmarked section; update manually"))
        }
        (None, None) if heading => Ok(old.to_string()),
        (None, None) => {
            let mut s = old.to_string();
            if !s.is_empty() {
                if !s.ends_with('\n') {
                    s.push_str(newline);
                }
                s.push_str(newline);
            }
            Ok(s + &block + newline)
        }
        _ => Err(io::Error::other(
            "unmatched instruction markers; update manually",
        )),
    }
}
