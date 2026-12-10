use serde_json::Value;

const INVALID_REPO: &str =
    "update_git_repo must be an HTTPS repository URL without credentials, query, or fragment.";

fn valid_authority(authority: &str) -> bool {
    let port = if let Some(rest) = authority.strip_prefix('[') {
        let Some((ip, suffix)) = rest.split_once(']') else {
            return false;
        };
        if ip.parse::<std::net::Ipv6Addr>().is_err() {
            return false;
        }
        suffix
    } else {
        let (host, suffix) = authority.split_at(authority.find(':').unwrap_or(authority.len()));
        if !host
            .strip_suffix('.')
            .unwrap_or(host)
            .split('.')
            .all(|label| {
                !label.is_empty()
                    && !label.starts_with('-')
                    && !label.ends_with('-')
                    && label
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'-')
            })
        {
            return false;
        }
        suffix
    };
    port.is_empty()
        || port
            .strip_prefix(':')
            .is_some_and(|n| n.bytes().all(|b| b.is_ascii_digit()) && n.parse::<u16>().is_ok())
}

pub fn validate_repo(repo: &str) -> Result<(), &'static str> {
    let rest = repo.strip_prefix("https://").ok_or(INVALID_REPO)?;
    let authority = rest.split('/').next().unwrap_or_default();
    if !valid_authority(authority)
        || rest.contains(['?', '#', '\\'])
        || rest.chars().any(|c| c.is_control() || c.is_whitespace())
    {
        return Err(INVALID_REPO);
    }
    Ok(())
}

pub fn validate_repo_setting(config: &Value) -> Result<(), &'static str> {
    match &config["update_git_repo"] {
        Value::Null => Ok(()),
        Value::String(repo) => validate_repo(repo),
        _ => Err(INVALID_REPO),
    }
}

pub fn effective(config: &mut Value) {
    // Do not expose invalid legacy values via config get, GUI reads, or new profiles.
    if validate_repo_setting(config).is_err() {
        config["update_git_repo"] = Value::Null;
    }
    config["update_source"] = "git".into();
    config.as_object_mut().unwrap().remove("update_index_url");
}

pub fn validate_edit(edits: &Value) -> Result<(), String> {
    if edits.get("update_index_url").is_some()
        || edits.get("update_source").is_some_and(|v| v != "git")
    {
        return Err("Updates use Git release tags; configure update_git_repo instead.".into());
    }
    validate_repo_setting(edits).map_err(String::from)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn update_repo_accepts_public_urls_and_nullable_default() {
        for repo in [
            "https://github.com/reitenji/jarvis-line.git",
            "https://git.example.org:8443/a%20group/sub/repo",
            "https://[2001:db8::1]/team/repo.git",
        ] {
            assert!(validate_edit(&json!({"update_git_repo": repo})).is_ok());
        }
        assert!(validate_edit(&json!({"update_git_repo": null})).is_ok());
        assert!(validate_edit(&json!({})).is_ok());
    }

    #[test]
    fn update_repo_rejects_ambiguous_or_private_values_with_a_constant_error() {
        for repo in [
            "https://fixture@example.org/repo",
            "https://user:fixture@example.org/repo",
            "https://@example.org/repo",
            "https://example.org/repo?token=fixture",
            "https://example.org/repo#fixture",
            "https://example.org\\repo",
            "https://example.org/repo\n",
            "http://example.org/repo",
            "https:///repo",
            "https://bad%40authority/repo",
            "https://example.org:bad/repo",
        ] {
            assert_eq!(validate_repo(repo), Err(INVALID_REPO));
        }
        assert_eq!(
            validate_repo_setting(&json!({"update_git_repo": 1})),
            Err(INVALID_REPO)
        );
    }
}
