use super::{Desktop, Intent::*, controls::*, state::Page};
use crate::runtime::{self, Action, Assistant};
use gpui::{Context, Div, prelude::*};

#[derive(Clone, Copy, Debug, PartialEq)]
enum Delivery {
    Checking,
    Offline,
    HookError,
    Disconnected,
    CheckApproval,
    Approval,
    ReviewUnavailable,
    Stopped,
    Paused,
    Muted,
    Disabled,
    ResultsOff,
    Waiting,
    Verified,
    Cancelled,
    Suppressed,
    Device,
    ModelUnavailable,
    Failed,
}

impl Desktop {
    fn shared_block(&self, now: u64) -> Option<Delivery> {
        use super::Readiness::*;
        match self.readiness(now) {
            Offline | Unknown | Connecting => Some(Delivery::Offline),
            Stopped => Some(Delivery::Stopped),
            SpeechOff => Some(Delivery::Muted),
            Paused => Some(Delivery::Paused),
            AwaitingSession | AssistantsMuted | Listening => None,
        }
    }

    fn delivery_state(&self, agent: Assistant, now: u64) -> Delivery {
        use Delivery::*;
        if !self.snapshot_fresh(now) {
            return Offline;
        }
        if self.checking_setup
            || (agent == Assistant::Codex && self.pending == Some(Action::CheckHooks))
        {
            return Checking;
        }
        let status = &self.info["status"];
        let cfg = &self.info["current"];
        let id = agent.id();
        let receipt = &status["speech_hooks"][id];
        let saved = &self.integrations.before[id];
        if status[format!("{id}_hook_error")] == true {
            return HookError;
        }
        if let Some(reason) = self.shared_block(now) {
            return reason;
        }
        let observed = receipt["current_session"] == true;
        let outcome = receipt["outcome_ms"]
            .as_u64()
            .filter(|t| {
                *t > 0
                    && *t <= now
                    && (*t > cfg["silence_before_ms"].as_u64().unwrap_or(0)
                        || (receipt["outcome"] == "cancelled"
                            && *t == cfg["silence_before_ms"].as_u64().unwrap_or(0)))
            })
            .and_then(|_| receipt["outcome"].as_str());
        let review = self.hook_review["session"]
            .as_str()
            .filter(|_| agent == Assistant::Codex);
        let registered = status[format!("{id}_hook_installed")]
            .as_bool()
            .unwrap_or(saved["registered"] == true);
        if !registered
            && !observed
            && outcome.is_none()
            && !matches!(review, Some("trusted" | "modified" | "untrusted"))
        {
            return Disconnected;
        }
        if self.assistant_enabled(id) == Some(false) {
            return Disabled;
        }
        if cfg[format!("integration_{id}_volume_percent")] == 0 {
            return Suppressed;
        }
        if matches!(
            cfg[format!("integration_{id}_speak_mode")].as_str(),
            Some("requests_only" | "commentary_only" | "off")
        ) {
            return ResultsOff;
        }
        if matches!(review, Some("untrusted" | "modified" | "disabled")) {
            return Approval;
        }
        if matches!(review, Some("unknown" | "missing")) && !observed && outcome.is_none() {
            return ReviewUnavailable;
        }
        if agent == Assistant::Codex && review.is_none() && !observed && outcome.is_none() {
            return CheckApproval;
        }
        match outcome {
            Some("completed") => Verified,
            Some("device_unavailable") => Device,
            Some("model_unavailable") => ModelUnavailable,
            Some("failed") => Failed,
            Some("cancelled") => Cancelled,
            Some("muted") => Suppressed,
            // A session receipt describes hook context, not eligibility for the next reply.
            _ => Waiting,
        }
    }

    // Name the actual blocker. Waiting for a first eligible response is normal.
    pub(super) fn attention(&self) -> Option<String> {
        use Delivery::*;
        let now = runtime::millis();
        let mut issues = super::profiles::assistants().filter_map(|agent| {
            if self.assistant_enabled(agent.id()) != Some(true) {
                return None;
            }
            let reason = match self.delivery_state(agent, now) {
                HookError => "Connection error",
                Disconnected => "Connect",
                Approval => "Approval needed",
                ReviewUnavailable => "Check /hooks",
                Device => "Check output",
                ModelUnavailable => "Check voice",
                Failed => "Playback failed",
                _ => return None,
            };
            Some((agent.label(), reason))
        });
        let (name, reason) = issues.next()?;
        let more = issues.count();
        Some(if more == 0 {
            format!("{name} · {reason}")
        } else {
            format!("{name} · {reason}  +{more}")
        })
    }

    pub(super) fn chat_playback_completed(&self, agent: Assistant) -> bool {
        self.delivery_state(agent, runtime::millis()) == Delivery::Verified
    }

    pub(super) fn waiting_for_summary(&self, agent: Assistant) -> bool {
        self.delivery_state(agent, runtime::millis()) == Delivery::Waiting
    }

    pub(super) fn profile_notice(&self, cx: &Context<Self>, agent: Assistant) -> Option<Div> {
        use Delivery::*;
        let state = self.delivery_state(agent, runtime::millis());
        match state {
            Disabled | Disconnected => None,
            Approval | ReviewUnavailable if self.connection_details != Some(agent) => {
                Some(self.delivery_hint(cx, agent, state))
            }
            Offline | Stopped | Paused | Muted | Suppressed | Device | ModelUnavailable
            | Failed | HookError => Some(self.delivery_hint(cx, agent, state)),
            _ => None,
        }
    }

    pub(super) fn delivery_row(&self, cx: &Context<Self>, agent: Assistant) -> Div {
        if self.page == Page::General
            && self
                .active_chat()
                .is_some_and(|(name, _)| name == agent.label())
        {
            return row().flex_1().child(
                hint("Speaking now")
                    .opacity(1.)
                    .text_color(gpui::rgb(self.palette.accent))
                    .debug_selector(move || format!("playing-{}", agent.id())),
            );
        }
        self.delivery_hint(cx, agent, self.delivery_state(agent, runtime::millis()))
    }

    fn delivery_hint(&self, cx: &Context<Self>, agent: Assistant, state: Delivery) -> Div {
        use Delivery::*;
        let check = Run(Action::Inspect);
        let speech = OpenAssistant(agent, false);
        let playback = Navigate(Page::Sound);
        let connect = OpenAssistant(agent, false);
        let (title, detail, button, action) = match state {
            Checking => return hint("Checking the saved connection…").py_2(),
            Offline => (
                "Connection unavailable",
                "The listener status could not be read. Retry to check delivery.",
                "Retry",
                check,
            ),
            HookError => (
                "Connection error",
                "Check the assistant’s hook file, then retry.",
                "Retry",
                check,
            ),
            Disconnected => ("Connection needed", "", "Assistants", connect),
            // A settings edit expires delivery evidence, not account approval.
            // Keep manual verification in connection details and guided setup.
            CheckApproval if self.page == Page::General => ("No recent playback", "", "", check),
            CheckApproval => (
                "Approval unverified",
                "",
                "Check approval",
                Run(Action::CheckHooks),
            ),
            Approval => (
                "Review /hooks in Codex",
                "SessionStart runs when a chat opens. Approve only commands you trust, then check again here.",
                "Check again",
                Run(Action::CheckHooks),
            ),
            ReviewUnavailable => (
                "Check /hooks in Codex",
                "In Codex, open /hooks and check SessionStart. Then retry here.",
                "Retry",
                Run(Action::CheckHooks),
            ),
            Stopped => (
                "Listening stopped",
                "",
                "Start listening",
                Run(Action::Listen(true)),
            ),
            Paused => (
                "Speech paused",
                "Resume to hear new summaries. Skipped messages stay silent.",
                "Resume",
                Snooze(0),
            ),
            Muted => (
                "Speech off",
                self.readiness_copy(super::Readiness::SpeechOff).1,
                "Settings",
                playback,
            ),
            Disabled => (
                "Assistant muted",
                "Turn on this assistant’s speech and apply.",
                "Assistants",
                connect,
            ),
            ResultsOff => (
                if self.info["current"][format!("integration_{}_subagents", agent.id())] == true {
                    "Main summaries off"
                } else {
                    "Final summaries are off"
                },
                "Enable Final summaries to verify a spoken completion.",
                "Assistants",
                speech,
            ),
            Waiting => (
                "Waiting for a summary",
                "Try your current chat. Only replies with a marked summary can play.",
                "Refresh",
                check,
            ),
            Verified => (
                "Playback completed",
                "The player finished a chat summary. Only you can confirm you heard it.",
                "Refresh",
                check,
            ),
            Cancelled => (
                "Playback cancelled",
                "Ask for a new summary to check delivery.",
                "Refresh",
                check,
            ),
            Suppressed => (
                "Result muted",
                "Check this assistant’s volume and speech settings.",
                "Assistants",
                speech,
            ),
            ModelUnavailable => (
                "Last result · Voice unavailable",
                "Check the model and its companion file. No other voice was used.",
                "Voice Library",
                Navigate(Page::Library),
            ),
            Device => (
                "Last result · Audio output unavailable",
                "Reconnect the selected device or choose another output.",
                "Settings",
                playback,
            ),
            Failed => (
                "Last result · Playback failed",
                "Check the saved voice and try a preview.",
                "Assistants",
                speech,
            ),
        };
        let key = format!("delivery-{}", agent.id());
        if self.page == Page::General {
            use gpui::{FontWeight, SharedString, px, rgb};
            let p = self.palette;
            if self.busy() && matches!(action, Run(Action::CheckHooks)) {
                return row().min_h(px(32.)).child(
                    hint("Approval check available after loading")
                        .opacity(1.)
                        .text_color(rgb(p.muted)),
                );
            }
            let ink = match state {
                Verified => p.green,
                HookError | Failed | Device | ModelUnavailable | ReviewUnavailable => p.red,
                Approval | Disconnected => p.amber,
                _ => p.muted,
            };
            return row()
                .flex_1()
                .when(self.reflow, |r| r.flex_none().w_full().flex_wrap())
                .min_w_0()
                .gap_1()
                .child(
                    hint(title)
                        .opacity(1.)
                        .text_color(rgb(ink))
                        .font_weight(FontWeight::MEDIUM),
                )
                .when_else(
                    matches!(state, Approval | ReviewUnavailable),
                    |r| r.gap_2().flex_wrap(),
                    |r| r.child(gpui::div().flex_1()),
                )
                .when(
                    !matches!(action, Run(Action::Inspect) | OpenAssistant(..)),
                    |row| {
                        let control = if matches!(state, Approval | ReviewUnavailable) {
                            self.primary(cx, key, button, action)
                        } else {
                            self.button(cx, key, button, action)
                        };
                        row.child(control.min_h(px(28.)).px_2().text_size(px(13.)).aria_label(
                            SharedString::from(format!(
                                "{button} · {}. {title}. {detail}",
                                agent.label()
                            )),
                        ))
                    },
                );
        }
        let here = matches!(action, Navigate(p) if p == self.page)
            || matches!(action, OpenAssistant(..) if self.page == Page::Speech);
        if here
            || (self.page == Page::Speech
                && self.connection_details == Some(agent)
                && matches!(action, Run(Action::CheckHooks)))
            || state == Verified
            || (self.page == Page::Complete && matches!(state, Waiting | Cancelled))
        {
            return col()
                .gap_1()
                .py_2()
                .child(heading(title))
                .when(!detail.is_empty(), |v| v.child(hint(detail)));
        }
        let next = if self.page == Page::Complete {
            self.primary(cx, key, button, action)
                .debug_selector(|| "setup-next".into())
        } else {
            self.button(cx, key, button, action)
        };
        if self.page == Page::Speech && matches!(state, Approval | ReviewUnavailable) {
            return col()
                .gap_1()
                .child(
                    row()
                        .flex_wrap()
                        .gap_3()
                        .child(
                            row()
                                .gap_1()
                                .child(super::icons::quick(
                                    super::icons::Quick::Shield,
                                    self.palette.amber,
                                ))
                                .child(heading(title).debug_selector(|| "approval-state".into())),
                        )
                        .child(next.debug_selector(|| "approval-action".into())),
                )
                .when(!detail.is_empty(), |v| v.child(hint(detail)));
        }
        setting(title, detail, next)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn connected() -> Desktop {
        let mut view = Desktop {
            online: true,
            inspected_ms: Some(90),
            info: json!({"current":{"speech_enabled":true,"speak_mode":"final_only"},
                "status":{"watcher":{"ok":true},"codex_hook_installed":true,"claude_hook_installed":true}}),
            ..Default::default()
        };
        view.integrations.refresh(&json!({"codex":{"registered":true,"enabled":true},"claude":{"registered":true,"enabled":true}}));
        view
    }
    #[test]
    fn a_saved_voice_or_preview_never_confirms_a_chat() {
        let mut view = connected();
        let a = Assistant::Codex;
        view.setup = json!({"agent_target":"codex","test_voice":true,"install_codex_hook":true});
        view.info["status"]["speech_hooks"]["codex"] = json!({"played_ms":50});
        assert_eq!(view.delivery_state(a, 100), Delivery::CheckApproval);
        view.hook_review = json!({"session":"untrusted"});
        assert_eq!(view.delivery_state(a, 100), Delivery::Approval);
        view.hook_review = json!({"session":"trusted","permission":"untrusted"});
        assert_eq!(view.delivery_state(a, 100), Delivery::Waiting);
        view.info["status"]["speech_hooks"]["codex"] =
            json!({"session_ms":60,"current_session":true,"sent":true});
        assert_eq!(view.delivery_state(a, 100), Delivery::Waiting);
        view.info["status"]["speech_hooks"]["claude"] =
            json!({"outcome":"completed","outcome_ms":70});
        assert_eq!(view.delivery_state(a, 100), Delivery::Waiting);
        assert_eq!(
            view.delivery_state(Assistant::Claude, 100),
            Delivery::Verified
        );
        view.info["status"]["speech_hooks"]["codex"] =
            json!({"outcome":"completed","outcome_ms":75});
        assert_eq!(view.delivery_state(a, 100), Delivery::Verified);
        view.hook_review = json!({"session":"modified"});
        assert_eq!(view.delivery_state(a, 100), Delivery::Approval);
        view.checking_setup = true;
        assert_eq!(view.delivery_state(a, 100), Delivery::Checking);
    }

    #[test]
    fn an_inspection_failure_cannot_leave_a_completed_or_loading_badge() {
        let mut view = connected();
        let a = Assistant::Codex;
        view.info["status"]["speech_hooks"]["codex"] =
            json!({"outcome":"completed","outcome_ms":75});
        view.inspect_failed = true;
        assert_eq!(view.delivery_state(a, 100), Delivery::Offline);
        view.checking_setup = true;
        assert_eq!(view.delivery_state(a, 100), Delivery::Offline);
    }

    #[test]
    fn current_blockers_win_over_past_playback_and_failures_are_actionable() {
        let mut view = connected();
        let a = Assistant::Claude;
        view.info["status"]["speech_hooks"]["claude"] =
            json!({"current_session":true,"outcome":"completed","outcome_ms":75});
        assert_eq!(view.delivery_state(a, 100), Delivery::Verified);
        view.info["status"]["watcher"]["stopped"] = true.into();
        assert_eq!(view.delivery_state(a, 100), Delivery::Stopped);
        view.info["status"]["watcher"]["stopped"] = false.into();
        view.info["current"]["snooze_until_ms"] = 101.into();
        assert_eq!(view.delivery_state(a, 100), Delivery::Paused);
        view.info["current"]["speech_enabled"] = false.into();
        assert_eq!(view.delivery_state(a, 120), Delivery::Muted);
        view.info["current"]["speech_enabled"] = true.into();
        view.info["current"]["integration_claude_speak_mode"] = "requests_only".into();
        assert_eq!(view.delivery_state(a, 120), Delivery::ResultsOff);
        view.info["current"]["integration_claude_speak_mode"] = "final_only".into();
        for (outcome, expected) in [
            ("device_unavailable", Delivery::Device),
            ("model_unavailable", Delivery::ModelUnavailable),
            ("cancelled", Delivery::Cancelled),
            ("muted", Delivery::Suppressed),
            ("failed", Delivery::Failed),
            ("other", Delivery::Waiting),
        ] {
            view.info["status"]["speech_hooks"]["claude"]["outcome"] = outcome.into();
            assert_eq!(view.delivery_state(a, 120), expected);
        }
        view.info["status"]["claude_hook_error"] = true.into();
        assert_eq!(view.delivery_state(a, 120), Delivery::HookError);
        view.info["status"]["claude_hook_error"] = false.into();
        view.integrations
            .refresh(&json!({"claude":{"registered":true,"enabled":false}}));
        assert_eq!(view.delivery_state(a, 120), Delivery::Disabled);
    }
}
