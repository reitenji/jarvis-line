use std::{collections::BTreeMap, ffi::OsString, io};

pub(super) type Result<T> = io::Result<T>;
pub(super) fn invalid(s: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, s)
}

pub(super) struct Args<'a> {
    pub(super) pos: Vec<&'a str>,
    pub(super) opts: BTreeMap<&'a str, &'a str>,
}
impl<'a> Args<'a> {
    pub(super) fn parse(args: &'a [OsString], switches: &[&str], values: &[&str]) -> Result<Self> {
        let mut out = Self {
            pos: vec![],
            opts: BTreeMap::new(),
        };
        let mut iter = args.iter();
        while let Some(arg) = iter.next() {
            let word = arg.to_str().ok_or_else(|| invalid("invalid argument"))?;
            if !word.starts_with('-') {
                out.pos.push(word);
                continue;
            }
            let (name, val) = word
                .split_once('=')
                .map_or((word, None), |(k, v)| (k, Some(v)));
            let val = if switches.contains(&name) && val.is_none() {
                ""
            } else if values.contains(&name) {
                val.or_else(|| {
                    iter.next()
                        .and_then(|s| s.to_str())
                        .filter(|s| !s.starts_with("--"))
                })
                .ok_or_else(|| invalid("missing option value"))?
            } else {
                return Err(invalid("unknown option"));
            };
            out.opts.insert(name, val);
        }
        Ok(out)
    }
    pub(super) fn flag(&self, name: &str) -> bool {
        self.opts.contains_key(name)
    }
    pub(super) fn int(&self, name: &str, default: i64) -> Result<i64> {
        self.opts.get(name).map_or(Ok(default), |s| {
            s.parse().map_err(|_| invalid("expected an integer"))
        })
    }
}
