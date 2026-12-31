use super::Desktop;
use std::borrow::Cow;

pub(super) const SPEECH_OFF: &str = "Settings → Sound → Turn on “Audio enabled” → Apply.";

fn explanation(code: &str) -> Option<&'static str> {
    Some(match code {
        "speech_disabled" => SPEECH_OFF,
        crate::speech_profiles::PREVIEW_CHANGED => crate::speech_profiles::PREVIEW_CHANGED,
        "preview_output_changed"
        | "Output changed. Reopen Test voice to review the new device." => {
            "Output changed. Reopen Test voice to review the new device."
        }
        "speak_mode" => {
            "The default mode blocks previews. Choose a mode with final summaries in Settings."
        }
        "assistant_disabled" => {
            "This assistant is muted. Allow speech from this assistant in Assistants."
        }
        "quiet_hours" | "quiet_day" => "Quiet hours are active. Check Settings → Focus & Projects.",
        "snoozed" => "Speech is paused. Resume from the menu bar or wait until the pause ends.",
        "game_mode" => "Game mode is suppressing audio. Check Settings → Focus & Projects.",
        "model_unavailable" => {
            "Voice files are unavailable. Relink them in Voice Library or choose another voice."
        }
        "device_unavailable" | "audio_device_unavailable" | "invalid_output_device" => {
            "The saved output is unavailable. Choose another device in Settings → Sound."
        }
        "external_player_output_unsupported" => {
            "Your external player controls output. Choose System default in Settings → Sound."
        }
        "Model files changed. Review the pair again." => {
            "Model files changed. Review the pair again."
        }
        "Model files unavailable. Relink the original pair in Voice Library." => {
            "Model files unavailable. Relink the original pair in Voice Library."
        }
        "Settings changed elsewhere. Refresh and review your edits." => {
            "Settings changed elsewhere. Refresh and review your edits."
        }
        "audio_lock" | "runtime_busy" => {
            "The audio channel is busy. Wait for playback to finish and try again."
        }
        "stopped" | "cancelled" => "Playback stopped. Start a new preview when ready.",
        _ => return None,
    })
}

impl Desktop {
    pub(crate) fn message(&mut self, msg: impl Into<Cow<'static, str>>, error: bool) {
        let msg = msg.into();
        self.copied = false;
        self.private_notice = matches!(msg, Cow::Owned(_));
        self.error = error;
        self.error_copy.clear();
        if error {
            if let Some(detail) = explanation(msg.trim()) {
                self.private_notice = false;
                self.notice = detail.into();
                self.error_copy = if msg.trim() == detail {
                    detail.to_owned()
                } else {
                    format!("{detail} ({})", msg.trim())
                };
                return;
            }
            // Only app-authored literals and recognized runtime codes may reach the clipboard.
            self.error_copy = match &msg {
                Cow::Borrowed(text) => text.to_string(),
                Cow::Owned(_) => format!(
                    "{} · {} · Request failed. Private details omitted.",
                    self.page.name(),
                    env!("CARGO_PKG_VERSION")
                ),
            };
        }
        self.notice = msg.into_owned();
    }
}
