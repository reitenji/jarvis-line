//! These cases exercise the Unix watcher store, not the Windows protocol harness.
use super::{
    events::{action, publish, select, spoken, Action, Origin},
    now, Store, QUEUE,
};
use jarvis_line_native::integrations::{self, rules};
use serde_json::{json, Value};

#[test]
fn spoken_length_uses_the_source_before_clipping_a_marked_line() {
    let home = tempfile::tempdir().unwrap();
    let store = Store {
        home: home.path().into(),
        hooks: home.path().join("hooks"),
    };
    std::fs::create_dir(&store.hooks).unwrap();
    let cfg = json!({"max_spoken_chars":120,"integration_codex_max_spoken_chars":240,
         "integration_claude_enabled":true,"integration_claude_max_spoken_chars":180,
         "integration_antigravity_enabled":true,"message_template":"{assistant} {line}"});
    let mut state = json!({});
    for (key, limit) in [("codex:a", 240), ("claude:b", 180), ("antigravity:c", 120)] {
        let line = select(&format!("Jarvis line: {}", "ğ".repeat(260)), &cfg).unwrap();
        assert!(publish(
            &store,
            &mut state,
            key,
            spoken("final", line),
            &cfg,
            &Origin::default()
        )
        .unwrap());
        let q = store.load(QUEUE).unwrap();
        let text = q["jobs"]
            .as_array()
            .unwrap()
            .iter()
            .find(|v| v["session_key"] == key)
            .unwrap()["jarvis_line"]
            .as_str()
            .unwrap();
        let body = integrations::limit_line(&"ğ".repeat(260), limit);
        assert_eq!(text, rules::render("{assistant} {line}", &body, key, None));
    }
}

#[cfg(all(test, unix))]
mod subagent_matrix {
    use super::*;
    use crate::watch::{antigravity, attention, claude_events};
    use crate::worker::jobs::policy_for_job;

    fn sample(provider: &str, bit: u8, child: bool, cfg: &Value, body: &str) -> Option<Action> {
        let question = json!({"questions":[{"question":"Continue?"}]});
        match (provider, bit) {
            // Codex permission stdin also launches the worker. Start at its normalized event.
            ("codex", 4) => Some(Action::Speak {
                phase: "attention".into(),
                line: attention::permission(cfg, "codex", &json!({"tool_name":"Shell"})),
                kind: Some("permission_request"),
                token: None,
            }),
            ("codex", 8) => action(
                &json!({"type":"response_item","payload":{
                "type":"function_call","name":"request_user_input","call_id":"fixture",
                "arguments":question.to_string()}}),
                cfg,
            ),
            ("codex", _) => action(
                &json!({"type":"response_item","payload":{
                "role":"assistant","type":"message","phase":if bit==1 {"commentary"} else {"final_answer"},
                "content":[{"type":"output_text","text":body}]}}),
                cfg,
            ),
            ("claude", 4) => claude_events::hook_action(
                &json!({"isSidechain":child,"tool_name":"Bash"}),
                "PermissionRequest",
                cfg,
            ),
            ("claude", _) => {
                let block = if bit == 8 {
                    json!({"type":"tool_use","id":"fixture","name":"AskUserQuestion","input":question})
                } else {
                    json!({"type":"text","text":body})
                };
                claude_events::action(
                    &json!({"type":"assistant","isSidechain":child,
                    "message":{"role":"assistant","stop_reason":if bit==2 {"end_turn"}else{"tool_use"},"content":[block]}}),
                    cfg,
                )
            }
            ("antigravity", _) => {
                let payload = json!({"type":"PLANNER_RESPONSE","source":"MODEL","status":"DONE",
                    "tool_calls":if bit==1 {json!([{}])}else{json!([])},"content":body});
                let (done, line) = antigravity::reply(payload.to_string().as_bytes(), true)?;
                claude_events::speak(if done { "final" } else { "commentary" }, &line, cfg)
            }
            _ => unreachable!(),
        }
    }

    #[test]
    fn summary_length_only_clips_updates_not_questions_or_permissions() {
        for agent in ["codex", "claude"] {
            let mut cfg = json!({"speech_enabled":true, "attention_enabled":true,
                "speak_mode":"commentary_and_final","integration_claude_enabled":true,
                "max_spoken_chars":5,"integration_codex_max_spoken_chars":7,
                "message_template":"{assistant}: {line}"});
            let key = format!("{agent}:fixture");
            for bit in [1, 2, 4, 8] {
                let home = tempfile::tempdir().unwrap();
                let store = Store {
                    home: home.path().into(),
                    hooks: home.path().join("hooks"),
                };
                std::fs::create_dir(&store.hooks).unwrap();
                let action =
                    sample(agent, bit, false, &cfg, "Jarvis line: Synthetic update.").unwrap();
                let Action::Speak { ref line, .. } = action else {
                    panic!()
                };
                let limit = if agent == "codex" { 7 } else { 5 };
                let body = integrations::limit_line(line, if bit <= 2 { limit } else { 0 });
                let expected = rules::render("{assistant}: {line}", &body, &key, None);
                assert!(publish(
                    &store,
                    &mut json!({}),
                    &key,
                    action,
                    &cfg,
                    &Origin::default()
                )
                .unwrap());
                let queue = store.load(QUEUE).unwrap();
                let job = &queue["jobs"][0];
                assert_eq!(job["jarvis_line"], expected, "queue {agent} {bit}");
                assert_eq!(
                    rules::spoken_update(&json!({}), &cfg, job),
                    expected,
                    "playback {agent} {bit}"
                );
                if bit >= 4 {
                    let project = format!("integration_{agent}_announce_project");
                    cfg[&project] = "every_update".into();
                    let mut tagged = job.clone();
                    tagged["speaker_project"] = "Delta".into();
                    assert_eq!(
                        rules::spoken_update(&json!({}), &cfg, &tagged),
                        format!("Delta. {expected}")
                    );
                    cfg[&project] = "off".into();
                }
            }
        }
    }

    #[test]
    fn event_selection_at_publish_and_before_playback() {
        let mut counts = (0, 0);
        for (agent, limit) in [("codex", 16), ("claude", 16), ("antigravity", 4)] {
            let field = |k: &str| format!("integration_{agent}_{k}");
            for mask in 0..limit {
                for include in [false, true] {
                    let mut cfg = json!({"speech_enabled":true,"speak_mode":"commentary_and_final","attention_enabled":true});
                    cfg[field("enabled")] = true.into();
                    cfg[field("subagents")] = include.into();
                    cfg[field("speak_mode")] = match mask & 3 {
                        0 if mask == 0 => "off",
                        0 => "requests_only",
                        1 => "commentary_only",
                        2 => "final_only",
                        _ => "commentary_and_final",
                    }
                    .into();
                    cfg[field("attention_enabled")] = (mask & 12 != 0).into();
                    cfg[field("request_kind")] = match mask & 12 {
                        4 => "permission_request",
                        8 => "input_required",
                        _ => "both",
                    }
                    .into();
                    for (child, independent) in [(false, false), (true, false), (true, true)] {
                        // The last pass selects the exact opposite of every main choice.
                        let wanted = if independent { limit - 1 - mask } else { mask };
                        if independent {
                            cfg[field("subagent_events")] =
                                ["progress", "results", "permissions", "questions"]
                                    .iter()
                                    .enumerate()
                                    .filter(|(i, _)| wanted & (1 << i) != 0)
                                    .map(|(_, name)| json!(name))
                                    .collect();
                        }
                        for bit in [1, 2, 4, 8].into_iter().filter(|&b| b < limit) {
                            let case = format!(
                                "{agent} mask={mask} include={include} child={child} independent={independent} bit={bit}"
                            );
                            let home = tempfile::tempdir().unwrap();
                            let store = Store {
                                home: home.path().into(),
                                hooks: home.path().join("hooks"),
                            };
                            std::fs::create_dir(&store.hooks).unwrap();
                            let (key, detected) = match agent {
    "codex" => {
        let mut header=integrations::CodexOrigin::default();
        let source=if child {json!({"subagent":{"thread_spawn":{"agent_role":"reviewer"}}})}else{json!("cli")};
        assert_eq!(header.accepts(&json!({"type":"session_meta","payload":{"id":"fixture","source":source}}),include),!child||include);
        ("codex:fixture".into(),header.is_child())
    }
    "claude" => {
        let payload=json!({"session_id":"fixture","isSidechain":child});
        (integrations::claude_hook_key(&payload).unwrap(),claude_events::hook_child(&payload))
    }
    _=>integrations::antigravity_hook_key(&json!({"conversationId":"fixture","rootConversationId":if child {"parent"}else{"fixture"}})).unwrap()
};
                            assert_eq!(detected, child, "{case}");
                            let allowed = wanted & bit != 0 && (!child || include);
                            if bit <= 2 {
                                assert!(
                                    sample(agent, bit, child, &cfg, "Ordinary reply.").is_none(),
                                    "{case}"
                                );
                            }
                            if let Some(a) =
                                sample(agent, bit, child, &cfg, "Jarvis line: Synthetic update.")
                            {
                                let origin = Origin::hook_from(&cfg, &json!({}), detected);
                                publish(&store, &mut json!({}), &key, a, &cfg, &origin).unwrap();
                            }
                            let queue = store.load(QUEUE).unwrap();
                            let jobs = queue["jobs"]
                                .as_array()
                                .map(Vec::as_slice)
                                .unwrap_or_default();
                            assert_eq!(jobs.len(), usize::from(allowed), "{case}");
                            counts.0 += 1;
                            if let Some(job) = jobs.first() {
                                counts.1 += 1;
                                assert_eq!(job["subagent"] == true, child, "{case}");
                                assert_eq!(policy_for_job(&cfg, job, now()), Ok(()), "{case}");
                                let mut changed = cfg.clone();
                                changed[field("subagents")] = false.into();
                                assert_eq!(
                                    policy_for_job(&changed, job, now()).is_ok(),
                                    !child,
                                    "{case}"
                                );
                                let mut deselected = cfg.clone();
                                if independent {
                                    deselected[field("subagent_events")] = json!([]);
                                } else {
                                    match bit {
                                        1 => deselected[field("speak_mode")] = "final_only".into(),
                                        2 => {
                                            deselected[field("speak_mode")] =
                                                "commentary_only".into()
                                        }
                                        4 => {
                                            deselected[field("request_kind")] =
                                                "input_required".into()
                                        }
                                        _ => {
                                            deselected[field("request_kind")] =
                                                "permission_request".into()
                                        }
                                    }
                                }
                                assert!(policy_for_job(&deselected, job, now()).is_err(), "{case}");
                                for (k, v) in [
                                    ("speech_enabled".into(), json!(false)),
                                    (field("enabled"), json!(false)),
                                    ("speak_mode".into(), json!("off")),
                                ] {
                                    let mut muted = cfg.clone();
                                    muted[k] = v;
                                    assert!(policy_for_job(&muted, job, now()).is_err(), "{case}");
                                }
                            }
                        }
                    }
                }
            }
        }
        assert_eq!(counts, (816, 272));
    }
}

#[test]
fn spoken_length_keeps_the_template_around_a_unicode_summary_even_after_a_limit_change() {
    let home = tempfile::tempdir().unwrap();
    let store = Store {
        home: home.path().into(),
        hooks: home.path().join("hooks"),
    };
    std::fs::create_dir(&store.hooks).unwrap();
    let mut cfg = json!({"speech_enabled":true,"max_spoken_chars":7,"message_template":"{assistant}  ·  {line} ({project})"});
    let origin = Origin::default().in_folder(Some(std::path::Path::new("/tmp/Çizgi")));
    assert!(publish(
        &store,
        &mut json!({}),
        "codex:one",
        spoken("final", "Çizgiler hazır".into()),
        &cfg,
        &origin
    )
    .unwrap());
    let queue = store.load(QUEUE).unwrap();
    let job = &queue["jobs"][0];
    assert_eq!(job["jarvis_line"], "Codex · Çizgil… (Çizgi)");
    assert_eq!(
        rules::spoken_update(&json!({}), &cfg, job),
        "Codex · Çizgil… (Çizgi)"
    );
    cfg["max_spoken_chars"] = 4.into();
    assert_eq!(
        rules::spoken_update(&json!({}), &cfg, job),
        "Codex · Çiz… (Çizgi)"
    );
}
