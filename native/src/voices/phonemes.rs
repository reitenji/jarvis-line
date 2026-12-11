use super::Result;
use libloading::Symbol;
use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::path::Path;
use std::sync::Mutex;

// eSpeak's active voice and its returned phoneme buffer are process-global.
static ESPEAK: Mutex<Option<super::runtime::Loaded>> = Mutex::new(None);
type Init = unsafe extern "C" fn(c_int, c_int, *const c_char, c_int) -> c_int;
type Voice = unsafe extern "C" fn(*const c_char) -> c_int;
type Translate = unsafe extern "C" fn(*mut *const c_void, c_int, c_int) -> *const c_char;

pub(super) fn same_data_path(expected: &CStr, selected: &CStr) -> bool {
    let mut bytes = selected.to_bytes();
    while bytes.last() == Some(&b'/') || (cfg!(windows) && bytes.last() == Some(&b'\\')) {
        bytes = &bytes[..bytes.len() - 1];
    }
    bytes == expected.to_bytes()
}

pub(super) fn clauses(
    root: &Path,
    lang: &str,
    text: &str,
) -> Result<(Vec<String>, ort::environment::Environment)> {
    let mut guard = ESPEAK.lock().map_err(|_| "eSpeak lock poisoned")?;
    if lang.is_empty()
        || lang.len() > 64
        || !lang.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
    {
        return Err("invalid eSpeak language tag".into());
    }
    // eSpeak 1.52's voice names do not always match its advertised language tags.
    let language = CString::new(match lang {
        "en-gb" => "en",
        "fr-fr" => "fr",
        other => other,
    })?;
    // Load only the bundled library; never accept a library path from voice configuration.
    unsafe {
        if guard.is_none() {
            let data = super::runtime::asset(root, "share/espeak-ng-data")?;
            if !super::runtime::asset(root, "share/espeak-ng-data/phondata")?.is_file() {
                return Err("missing eSpeak phondata".into());
            }
            #[cfg(windows)]
            let path = super::windows::data_path(&data)?;
            #[cfg(not(windows))]
            let path = CString::new(data.as_os_str().as_encoded_bytes())?;
            let loaded = super::runtime::libraries(root)?;
            let lib = &loaded.espeak;
            // Verify eSpeak selected our path, not an environment/registry fallback, before reading dictionaries.
            let set_path: Symbol<unsafe extern "C" fn(*const c_char)> =
                lib.get(b"espeak_ng_InitializePath\0")?;
            let info: Symbol<unsafe extern "C" fn(*mut *const c_char) -> *const c_char> =
                lib.get(b"espeak_Info\0")?;
            set_path(path.as_ptr());
            let mut selected = std::ptr::null();
            info(&mut selected);
            if selected.is_null() || !same_data_path(&path, CStr::from_ptr(selected)) {
                return Err("eSpeak rejected bundled data path".into());
            }
            let init: Symbol<Init> = lib.get(b"espeak_Initialize\0")?;
            // Synchronous output, no playback, and do not exit on missing data.
            if init(2, 0, path.as_ptr(), 0x8000) <= 0 {
                return Err("eSpeak initialization failed".into());
            }
            *guard = Some(loaded);
        }
        let loaded = guard.as_ref().unwrap();
        let lib = &loaded.espeak;
        let set_voice: Symbol<Voice> = lib.get(b"espeak_SetVoiceByName\0")?;
        let translate: Symbol<Translate> = lib.get(b"espeak_TextToPhonemes\0")?;
        if set_voice(language.as_ptr()) != 0 {
            return Err(format!("unknown eSpeak voice: {lang}").into());
        }
        let mut sentences = Vec::new();
        let mut sentence = String::new();
        // eSpeak drops punctuation in IPA output. Retain clause/sentence boundaries for the models.
        for part in text.split_inclusive(['.', '?', '!', ',', ':', ';', '\n']) {
            let part = part.trim_start();
            if part.is_empty() {
                continue;
            }
            let last = part.chars().last().unwrap();
            let has_mark = ".,?!:;\n".contains(last);
            let words = if has_mark {
                &part[..part.len() - last.len_utf8()]
            } else {
                part
            };
            if !words.trim().is_empty() {
                let input = CString::new(words)?;
                let mut cursor = input.as_ptr().cast::<c_void>();
                while !cursor.is_null() {
                    let before = cursor;
                    let ipa = translate(&mut cursor, 1, 2); // UTF-8 input, IPA output
                    if ipa.is_null() || cursor == before {
                        return Err("eSpeak translation failed".into());
                    }
                    let ipa = CStr::from_ptr(ipa).to_str()?.trim();
                    if !sentence.is_empty() && !ipa.is_empty() {
                        sentence.push(' ');
                    }
                    sentence.push_str(ipa);
                }
            }
            if has_mark && !sentence.is_empty() {
                if last != '\n' {
                    sentence.push(last);
                }
                if ".?!\n".contains(last) {
                    sentences.push(std::mem::take(&mut sentence));
                }
            }
        }
        if !sentence.is_empty() {
            sentences.push(sentence);
        }
        if sentences.is_empty() {
            return Err("text has no speakable phonemes".into());
        }
        Ok((sentences, loaded.environment.clone()))
    }
}
