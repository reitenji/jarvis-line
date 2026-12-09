use serde_json::Value;

// Localized action names shared by the permission templates, in language order below.
const ACTIONS: &[(&str, [&str; 6])] = &[
    (
        "network",
        [
            "connect to the network",
            "ağa bağlanmak",
            "se connecter au réseau",
            "connettersi alla rete",
            "ネットワークに接続する",
            "连接网络",
        ],
    ),
    (
        "dependency_install",
        [
            "install project dependencies",
            "proje bağımlılıklarını yüklemek",
            "installer les dépendances du projet",
            "installare le dipendenze del progetto",
            "プロジェクトの依存関係をインストールする",
            "安装项目依赖",
        ],
    ),
    (
        "git_push",
        [
            "push changes to the remote repository",
            "değişiklikleri uzak depoya göndermek",
            "envoyer les modifications vers le dépôt distant",
            "inviare le modifiche al repository remoto",
            "変更をリモートリポジトリへ送信する",
            "将更改推送到远程仓库",
        ],
    ),
    (
        "git_pull",
        [
            "pull changes from the remote repository",
            "değişiklikleri uzak depodan almak",
            "récupérer les modifications du dépôt distant",
            "ricevere le modifiche dal repository remoto",
            "リモートリポジトリから変更を取得する",
            "从远程仓库拉取更改",
        ],
    ),
    (
        "git_clone",
        [
            "clone a remote repository",
            "uzak depoyu klonlamak",
            "cloner un dépôt distant",
            "clonare un repository remoto",
            "リモートリポジトリを複製する",
            "克隆远程仓库",
        ],
    ),
    (
        "file_delete",
        [
            "delete files",
            "dosyaları silmek",
            "supprimer des fichiers",
            "eliminare file",
            "ファイルを削除する",
            "删除文件",
        ],
    ),
    (
        "process_terminate",
        [
            "stop a process",
            "bir işlemi durdurmak",
            "arrêter un processus",
            "arrestare un processo",
            "プロセスを停止する",
            "停止进程",
        ],
    ),
    (
        "privileged",
        [
            "run a privileged command",
            "yönetici yetkili bir komut çalıştırmak",
            "exécuter une commande privilégiée",
            "eseguire un comando privilegiato",
            "管理者権限のコマンドを実行する",
            "运行特权命令",
        ],
    ),
    (
        "test_build",
        [
            "run project checks",
            "proje kontrollerini çalıştırmak",
            "exécuter les contrôles du projet",
            "eseguire i controlli del progetto",
            "プロジェクトの確認を実行する",
            "运行项目检查",
        ],
    ),
    (
        "file_modify",
        [
            "modify project files",
            "proje dosyalarını değiştirmek",
            "modifier les fichiers du projet",
            "modificare i file del progetto",
            "プロジェクトファイルを変更する",
            "修改项目文件",
        ],
    ),
    (
        "github_pull_request",
        [
            "create a GitHub pull request",
            "GitHub pull request oluşturmak",
            "créer une pull request GitHub",
            "creare una pull request GitHub",
            "GitHubプルリクエストを作成する",
            "创建GitHub拉取请求",
        ],
    ),
];
fn lang(cfg: &Value) -> usize {
    let name = cfg["line_language"].as_str().unwrap_or("").trim();
    [
        "English", "Turkish", "French", "Italian", "Japanese", "Chinese",
    ]
    .iter()
    .position(|l| l.eq_ignore_ascii_case(name))
    .unwrap_or(0)
}
fn safe_part(s: Option<&str>) -> String {
    let text = super::events::norm(s.unwrap_or(""));
    let lower = text.to_lowercase();
    // Never pass code, credentials, file paths or URLs to speech. Keep the other field if safe.
    if [
        "`",
        "://",
        "/",
        "\\",
        "token",
        "password",
        "secret",
        "bearer",
        "api_key",
        "api-key",
        "apikey",
        "authorization",
    ]
    .iter()
    .any(|s| lower.contains(s))
    {
        return String::new();
    }
    text.trim_matches(|c: char| c.is_whitespace() || "-:;,.".contains(c))
        .chars()
        .take(160)
        .collect()
}
pub(super) fn input(cfg: &Value, q: &Value) -> String {
    let l = lang(cfg);
    let h = safe_part(q["header"].as_str());
    let question = safe_part(q["question"].as_str());
    let mut q = if h.eq_ignore_ascii_case(&question) {
        h
    } else {
        [h, question]
            .into_iter()
            .filter(|v| !v.is_empty())
            .collect::<Vec<_>>()
            .join(". ")
    }
    .chars()
    .take(160)
    .collect::<String>();
    if q.is_empty() {
        return [
            "Your input is needed to continue.",
            "Devam etmek için yanıtınız gerekiyor.",
            "Votre réponse est nécessaire pour continuer.",
            "È necessaria una risposta per continuare.",
            "続行するには入力が必要です。",
            "需要您的输入才能继续。",
        ][l]
            .into();
    }
    if !q.ends_with(['.', '?', '!', '。', '？', '！']) {
        q.push(if l >= 4 { '。' } else { '.' })
    }
    format!(
        "{}: {q}",
        [
            "Your input is needed",
            "Yanıtınız gerekiyor",
            "Votre réponse est nécessaire",
            "È necessaria una risposta",
            "入力が必要です",
            "需要您的输入"
        ][l]
    )
}
pub(super) fn permission(cfg: &Value, p: &Value) -> String {
    let l = lang(cfg);
    let tool = p["tool_name"]
        .as_str()
        .unwrap_or("")
        .to_lowercase()
        .replace('-', "_");
    let mut host = None;
    let kind = match tool.as_str() {
        "bash" | "shell" | "exec_command" | "command" => {
            let input = &p["tool_input"];
            let raw = input.get("command").unwrap_or(&input["cmd"]);
            let cmd = if let Some(parts) = raw.as_array() {
                parts
                    .iter()
                    .filter_map(Value::as_str)
                    .collect::<Vec<_>>()
                    .join(" ")
            } else {
                raw.as_str().unwrap_or("").into()
            };
            let words = shlex::split(&cmd).unwrap_or_default();
            let exe = words
                .first()
                .and_then(|s| s.rsplit('/').next())
                .unwrap_or("")
                .to_lowercase();
            let arg = words.get(1).map(|s| s.to_lowercase()).unwrap_or_default();
            match (exe.as_str(), arg.as_str()) {
                ("sudo" | "doas", _) => "privileged",
                ("git", "push") => "git_push",
                ("git", "pull") => "git_pull",
                ("git", "clone") => "git_clone",
                (
                    "npm" | "pnpm" | "yarn" | "pip" | "pip3" | "uv" | "poetry" | "bundle" | "gem",
                    "add" | "install" | "i" | "sync",
                ) => "dependency_install",
                ("rm" | "rmdir" | "unlink" | "trash", _) => "file_delete",
                ("kill" | "killall" | "pkill" | "taskkill", _) => "process_terminate",
                (
                    "pytest" | "tox" | "nox" | "make" | "cmake" | "gradle" | "mvn" | "swift"
                    | "cargo" | "go",
                    _,
                )
                | ("npm" | "pnpm" | "yarn", "test" | "build" | "check" | "lint") => "test_build",
                ("curl" | "wget" | "http" | "https", _)
                    if words.iter().skip(1).any(|s| !s.starts_with('-')) =>
                {
                    host = words
                        .iter()
                        .filter_map(|s| s.split_once("://"))
                        .filter_map(|(_, s)| {
                            s.split(['/', '?', '#'])
                                .next()?
                                .rsplit('@')
                                .next()?
                                .split(':')
                                .next()
                        })
                        .map(|s| s.trim_end_matches('.').to_ascii_lowercase())
                        .find(|s| {
                            !s.is_empty()
                                && s.len() <= 253
                                && s.bytes()
                                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'-'))
                        });
                    "network"
                }
                _ => "shell",
            }
        }
        "apply_patch" | "edit" | "write" | "write_file" | "replace" => "file_modify",
        "mcp__github__create_pull_request"
        | "github__create_pull_request"
        | "github_create_pull_request" => "github_pull_request",
        _ => "tool",
    };
    if let Some(h) = host {
        return match l {
            1 => format!("{h} adresine bağlanmak için izin gerekiyor."),
            2 => format!("Une autorisation est nécessaire pour se connecter à {h}."),
            3 => format!("È necessaria l'autorizzazione per connettersi a {h}."),
            4 => format!("{h}には許可が必要です。"),
            5 => format!("{h}需要权限。"),
            _ => format!("Permission is needed to connect to {h}."),
        };
    }
    if kind == "shell" {
        return [
            "Permission is required for a shell command.",
            "Bir shell komutu için izin gerekiyor.",
            "Une autorisation est nécessaire pour une commande shell.",
            "È necessaria l'autorizzazione per un comando shell.",
            "shellには許可が必要です。",
            "shell需要权限。",
        ][l]
            .into();
    }
    let label = tool
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|s| !s.is_empty())
        .map(|s| {
            if matches!(s, "api" | "mcp") {
                s.to_ascii_uppercase()
            } else {
                format!("{}{}", s[..1].to_ascii_uppercase(), &s[1..])
            }
        })
        .collect::<Vec<_>>()
        .join(" ");
    let label: String = label.chars().take(80).collect();
    let a = ACTIONS
        .iter()
        .find(|(k, _)| *k == kind)
        .map(|(_, a)| a[l])
        .unwrap_or(if label.is_empty() { "Tool" } else { &label });
    match l {
        1 => {
            let mut it = a.chars();
            format!(
                "{}{} için izin gerekiyor.",
                it.next().unwrap().to_uppercase(),
                it.as_str()
            )
        }
        2 => format!("Une autorisation est nécessaire pour {a}."),
        3 => format!("È necessaria l'autorizzazione per {a}."),
        4 => format!("{a}には許可が必要です。"),
        5 => format!("{a}需要权限。"),
        _ if kind == "tool" => format!("Permission is required for {a}."),
        _ => format!("Permission is needed to {a}."),
    }
}
