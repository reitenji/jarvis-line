use crate::view::Locale;
use native_windows_gui as nwg;
use std::ffi::OsString;
use std::io;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::ptr;

fn taskbar_preference() -> io::Result<PathBuf> {
    std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .map(|p| p.join("Jarvis Line/hide-taskbar"))
        .ok_or_else(|| io::Error::other("Local app data is unavailable"))
}

pub fn shows_taskbar() -> bool {
    taskbar_preference().map_or(true, |p| !p.exists())
}

pub fn save_taskbar(show: bool) -> io::Result<()> {
    set_hidden(&taskbar_preference()?, !show)
}

fn set_hidden(file: &Path, hidden: bool) -> io::Result<()> {
    if hidden {
        std::fs::create_dir_all(file.parent().unwrap())?;
        match std::fs::File::create_new(file) {
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => Ok(()),
            other => other.map(drop),
        }
    } else {
        match std::fs::remove_file(file) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            other => other,
        }
    }
}

#[link(name = "msi")]
extern "system" {
    fn MsiEnumRelatedProductsW(
        upgrade: *const u16,
        reserved: u32,
        index: u32,
        product: *mut u16,
    ) -> u32;
    fn MsiGetProductInfoW(
        product: *const u16,
        property: *const u16,
        value: *mut u16,
        len: *mut u32,
    ) -> u32;
}
#[link(name = "kernel32")]
extern "system" {
    fn GetSystemDirectoryW(path: *mut u16, len: u32) -> u32;
}
#[link(name = "shell32")]
extern "system" {
    fn SHGetFolderPathW(owner: isize, id: i32, token: isize, flags: u32, path: *mut u16) -> i32;
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

fn installed_product(exe: &Path) -> Option<Removal> {
    let exe = exe.canonicalize().ok()?;
    // Pre-1.1 installers used this per-user location and omitted ARPINSTALLLOCATION.
    let mut local = [0u16; 260];
    let default_dir =
        (unsafe { SHGetFolderPathW(0, 0x1c, 0, 0, local.as_mut_ptr()) } == 0).then(|| {
            PathBuf::from(OsString::from_wide(
                &local[..local.iter().position(|n| *n == 0).unwrap_or(local.len())],
            ))
            .join("Programs/Jarvis Line")
        });
    let upgrade = wide("{72461C82-B443-47D8-8AEF-604B4E6EF528}");
    let property = wide("InstallLocation");
    for index in 0.. {
        let mut product = [0u16; 39];
        if unsafe { MsiEnumRelatedProductsW(upgrade.as_ptr(), 0, index, product.as_mut_ptr()) } != 0
        {
            break;
        }
        let mut value = vec![0u16; 32768];
        let mut len = value.len() as u32;
        let verified = unsafe {
            MsiGetProductInfoW(
                product.as_ptr(),
                property.as_ptr(),
                value.as_mut_ptr(),
                &mut len,
            )
        } == 0
            && len > 0;
        let dir = if verified {
            Some(PathBuf::from(OsString::from_wide(&value[..len as usize])))
        } else {
            default_dir.clone()
        };
        if dir
            .and_then(|dir| dir.join("JarvisLine.exe").canonicalize().ok())
            .as_ref()
            == Some(&exe)
        {
            return Some(if verified {
                Removal::Installer(OsString::from_wide(&product[..38]))
            } else {
                Removal::InstalledApps
            });
        }
    }
    None
}

pub enum Removal {
    Installer(OsString),
    InstalledApps,
    Portable(PathBuf),
}

fn candidates(review: &serde_json::Value, l: Locale) -> Option<String> {
    if review["version"] != 1 || review["ok"] != true {
        return None;
    }
    let mut paths = Vec::new();
    let mut kept = Vec::new();
    for item in review["items"].as_array()? {
        if item["eligible"].as_bool()? {
            paths.push(item["path"].as_str()?);
        } else {
            kept.push(format!(
                "{} · {}",
                item["path"].as_str()?,
                item["detail"].as_str()?
            ));
        }
    }
    if paths.is_empty() {
        return None;
    }
    let mut result = format!("{}\r\n{}", l.t("Remove", "Kaldır"), paths.join("\r\n"));
    if !kept.is_empty() {
        result.push_str(&format!(
            "\r\n\r\n{}\r\n{}",
            l.t("Keep", "Koru"),
            kept.join("\r\n")
        ));
    }
    Some(result)
}

// Use the native unchecked verification box where Common Controls v6 is active.
fn choose_removal(owner: &nwg::Window, l: Locale, question: &str) -> Option<bool> {
    use winapi::um::{
        commctrl::*,
        libloaderapi::{GetModuleHandleW, GetProcAddress},
        winuser::{IDNO, IDYES},
    };
    let title = l.t("Remove Jarvis Line", "Jarvis Line’ı kaldır");
    let note=l.t("Downloaded voices and app-owned settings are shared by every Jarvis Line copy on this Windows account.", "İndirilen sesler ve uygulamaya ait ayarlar bu Windows hesabındaki tüm Jarvis Line kopyaları arasında paylaşılır.");
    let check = l.t(
        "Also remove reviewed Jarvis data for this Windows account",
        "Bu Windows hesabı için incelenen Jarvis verilerini de kaldır",
    );
    unsafe {
        let module = GetModuleHandleW(wide("comctl32.dll").as_ptr());
        let addr = GetProcAddress(module, b"TaskDialogIndirect\0".as_ptr().cast());
        if !addr.is_null() {
            let dialog: unsafe extern "system" fn(
                *const TASKDIALOGCONFIG,
                *mut i32,
                *mut i32,
                *mut i32,
            ) -> i32 = std::mem::transmute(addr);
            let mut cfg: TASKDIALOGCONFIG = std::mem::zeroed();
            let (title, question, note, check) =
                (wide(title), wide(question), wide(note), wide(check));
            cfg.cbSize = std::mem::size_of_val(&cfg) as u32;
            cfg.hwndParent = owner.handle.hwnd().unwrap();
            cfg.dwFlags = TDF_ALLOW_DIALOG_CANCELLATION | TDF_POSITION_RELATIVE_TO_WINDOW;
            cfg.dwCommonButtons = TDCBF_YES_BUTTON | TDCBF_NO_BUTTON;
            cfg.nDefaultButton = IDNO;
            cfg.pszWindowTitle = title.as_ptr();
            cfg.pszContent = note.as_ptr();
            cfg.pszMainInstruction = question.as_ptr();
            cfg.pszVerificationText = check.as_ptr();
            let (mut choice, mut checked) = (0, 0);
            if dialog(&cfg, &mut choice, ptr::null_mut(), &mut checked) >= 0 {
                return (choice == IDYES).then_some(checked != 0);
            }
        }
    }
    let prompt=format!("{question}\n\n{note}\n\n{}",l.t("Keep the data? Yes keeps your files. No reviews data removal. Cancel returns to Settings.","Veriler korunsun mu? Evet dosyalarını korur. Hayır veri kaldırmayı gösterir. İptal ayarlara döner."));
    match nwg::modal_message(
        owner,
        &nwg::MessageParams {
            title,
            content: &prompt,
            buttons: nwg::MessageButtons::YesNoCancel,
            icons: nwg::MessageIcons::Question,
        },
    ) {
        nwg::MessageChoice::Yes => Some(false),
        nwg::MessageChoice::No => Some(true),
        _ => None,
    }
}

pub fn review(
    owner: &nwg::Window,
    l: Locale,
    output: Option<&str>,
) -> io::Result<Option<(Removal, Option<serde_json::Value>)>> {
    let exe = std::env::current_exe()?;
    let dir = exe
        .parent()
        .ok_or_else(|| io::Error::other("Application folder is unavailable"))?;
    let product = installed_product(&exe);
    let question = match &product {
        Some(Removal::Installer(_))=>l.t("Close Jarvis Line and open Windows Installer for this installation? The installer removes the app and its direct Codex hooks.", "Jarvis Line kapatılsın ve bu kurulum için Windows Installer açılsın mı? Yükleyici uygulamayı ve doğrudan Codex kancalarını kaldırır.").to_owned(),
        Some(Removal::InstalledApps)=>l.t("Close Jarvis Line and open Windows Installed apps to select the installation to remove?", "Jarvis Line kapatılsın ve kaldırılacak kurulumu seçmek için Windows Yüklü uygulamalar sayfası açılsın mı?").to_owned(),
        _=>format!("{}\n\n{}\n\n{}", l.t("Close this portable copy and open its folder in File Explorer?", "Bu taşınabilir kopya kapatılsın ve klasörü Dosya Gezgini’nde açılsın mı?"), dir.display(), l.t("Stop listening and disconnect this copy’s direct hooks before removing its extracted files.", "Çıkarılan dosyaları kaldırmadan önce oturum takibini durdur ve bu kopyanın doğrudan kancalarını ayır."))
    };
    let target = product.unwrap_or_else(|| Removal::Portable(dir.to_owned()));
    let reviewed = output.and_then(|text| serde_json::from_str::<serde_json::Value>(text).ok());
    if let Some(paths) = reviewed.as_ref().and_then(|data| candidates(data, l)) {
        return Ok(match choose_removal(owner, l, &question) {
            Some(false) => Some((target, None)),
            Some(true) => {
                let confirm=format!("{}\r\n\r\n{paths}",l.t("Remove the reviewed items now for all Jarvis Line copies on this Windows account, before opening the uninstaller or portable folder?","Kaldırma aracı veya taşınabilir klasör açılmadan önce incelenen öğeler bu Windows hesabındaki tüm Jarvis Line kopyaları için kaldırılsın mı?"));
                let answer = unsafe {
                    winapi::um::winuser::MessageBoxW(
                        owner.handle.hwnd().unwrap(),
                        wide(&confirm).as_ptr(),
                        wide(l.t("Remove reviewed data", "İncelenen verileri kaldır")).as_ptr(),
                        winapi::um::winuser::MB_YESNO
                            | winapi::um::winuser::MB_DEFBUTTON2
                            | winapi::um::winuser::MB_ICONQUESTION,
                    )
                };
                (answer == winapi::um::winuser::IDYES).then_some((target, reviewed))
            }
            None => None,
        });
    }
    let yes = nwg::modal_message(
        owner,
        &nwg::MessageParams {
            title: l.t("Remove Jarvis Line", "Jarvis Line’ı kaldır"),
            content: &question,
            buttons: nwg::MessageButtons::YesNo,
            icons: nwg::MessageIcons::Question,
        },
    ) == nwg::MessageChoice::Yes;
    Ok(yes.then_some((target, None)))
}

pub fn finish(owner: &nwg::Window, l: Locale, target: &Removal) -> io::Result<()> {
    if let Removal::Installer(product) = target {
        let mut buf = vec![0u16; 32768];
        let n = unsafe { GetSystemDirectoryW(buf.as_mut_ptr(), buf.len() as u32) } as usize;
        if n == 0 || n >= buf.len() {
            return Err(io::Error::last_os_error());
        }
        let installer = PathBuf::from(OsString::from_wide(&buf[..n])).join("msiexec.exe");
        std::process::Command::new(installer)
            .arg("/x")
            .arg(product)
            .spawn()?;
    } else {
        let (verb, path) = match target {
            Removal::Portable(dir) => (
                "explore",
                dir.as_os_str().encode_wide().chain(Some(0)).collect(),
            ),
            Removal::InstalledApps => ("open", wide("ms-settings:appsfeatures")),
            Removal::Installer(_) => unreachable!(),
        };
        let result = unsafe {
            winapi::um::shellapi::ShellExecuteW(
                owner.handle.hwnd().unwrap(),
                wide(verb).as_ptr(),
                path.as_ptr(),
                ptr::null(),
                ptr::null(),
                winapi::um::winuser::SW_SHOWNORMAL,
            )
        };
        if result as isize <= 32 {
            return Err(io::Error::other(l.t(
                "Windows could not open the removal destination.",
                "Windows kaldırma hedefini açamadı.",
            )));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn optional_data_removal_needs_eligible_reviewed_paths_and_explains_retained_items() {
        let lang = Locale::system(Some("en"));
        let retained =
            json!({"eligible":false,"path":"custom config","detail":"No ownership marker"});
        let mut review = json!({"version":1,"ok":true,"items":[retained]});
        assert!(candidates(&review, lang).is_none());
        review["items"]
            .as_array_mut()
            .unwrap()
            .push(json!({"eligible":true,"path":"owned voice"}));
        let display = candidates(&review, lang).unwrap();
        assert!(display.contains("Remove\r\nowned voice"));
        assert!(display.contains("Keep\r\ncustom config · No ownership marker"));
        review["ok"] = false.into();
        assert!(candidates(&review, lang).is_none());
    }
}
