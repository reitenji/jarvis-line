use serde_json::Value;

pub fn effective(config: &mut Value) {
    config["update_source"] = "git".into();
    config.as_object_mut().unwrap().remove("update_index_url");
}

pub fn validate_edit(edits: &Value) -> Result<(), String> {
    if edits.get("update_index_url").is_some()
        || edits.get("update_source").is_some_and(|v| v != "git")
    {
        return Err("Updates use Git release tags; configure update_git_repo instead.".into());
    }
    Ok(())
}
