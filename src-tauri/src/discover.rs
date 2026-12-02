//! 扫描主目录，把「装了什么智能体」反过来查一遍。
//!
//! 和 [`crate::diagnose`] 的区别：diagnose 是**从预设出发**找目录（每家查一次，
//! 命中就说装了），而这里补的是反过来那一半 —— 主目录里躺着的未知名目录
//! （`.roo` / `.copilot` …）到底是不是一个智能体？用户装了个清单外的工具，
//! 唯一路径是自己去猜 `signalhub add-agent` 的四个参数，尤其 `--family`
//! （同构关系）最容易猜错。这里给一份**猜测 + 可直接复制的命令草稿**。
//!
//! **只读，不写任何东西。** 不装 hook、不改 agents.json、不跟随符号链接、
//! 不读任何文件内容 —— 只看目录名和「目录里有没有那几个标志文件」。
//! 这是「发现」不是「接入」：用户点了复制、自己执行，决定权始终在他手上。
//! 一个把扫描结果自动写进配置的命令，比不扫描更危险 —— 它会在用户不知情时
//! 改掉他没碰过的文件。

use crate::hooks::{self, Agent};
use serde::Serialize;
use std::fs;
use std::path::Path;

/// 主目录里这些名字**跳过**：要么和智能体无关，要么内容敏感，扫了也是噪音。
///
/// 大小写敏感是按 Unix 主目录的习惯；Windows 上这些目录名也是小写，够用。
const SKIP: &[&str] = &[
    ".ssh", ".aws", ".gnupg", ".kube", ".docker", ".config/gh", ".config/gcloud",
    ".config/aws", ".npm", ".cache", ".cargo", ".rustup", ".m2", ".gradle",
    ".Trash", ".local", ".gitconfig", ".git", ".vscode", ".idea", ".DS_Store",
];

/// 「看起来像智能体配置目录」的标志：有其中任意一个就算候选。
///
/// 不读文件内容，只看名字存在 —— 读内容会碰到密钥（`.config/gh`），
/// 而「是不是配置目录」光看这几个名字已经够判。
const MARKERS: &[&str] = &["settings.json", "hooks.json", "plugins", "extensions", "agents"];

/// 一个内置预设的检测结果。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub struct Builtin {
    /// `ALL_NAMES` 里的名字（`claude-code`）。
    pub id: String,
    /// 界面上的名字（`Claude Code`）。
    pub name: String,
    /// 痕迹目录在不在。
    pub marker: bool,
    /// PATH 上找得到命令吗。
    pub command: bool,
    /// `both` 完整安装 / `marker_only` 有目录没命令 / `command_only` 有命令没目录 / `none`。
    pub status: String,
}

impl Builtin {
    /// 完整安装和半安装都要报 —— 半安装（目录在、命令不在 PATH，或反之）
    /// 是用户最常困惑的状态：东西明明装了，灯却不亮。
    pub fn interesting(&self) -> bool {
        self.status != "none"
    }
}

/// 主目录里扫出来的候选目录。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub struct Candidate {
    /// 目录名（`.roo`），相对主目录。
    pub dir: String,
    /// 命中的标志文件（`settings.json` 等）。
    pub markers: Vec<String>,
    /// 猜测的同构家族 id。**猜测，需人工确认**。
    pub family_guess: String,
    /// 猜测依据，`0..=100`。
    pub confidence: u8,
    /// 可直接复制的命令草稿。
    pub command: String,
}

/// 整份扫描结果。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub struct Report {
    /// 扫描的根目录。
    pub root: String,
    /// 内置预设里的命中（含半安装）。
    pub builtins: Vec<Builtin>,
    /// 未命中的候选目录。
    pub candidates: Vec<Candidate>,
}

/// 扫一个目录。纯函数，不写盘、不跟随符号链接。
///
/// `root` 可以是任意目录（`--root`），默认是用户主目录。
pub fn scan(root: &Path) -> Report {
    let builtins = hooks::ALL_NAMES
        .iter()
        .filter_map(|name| {
            let agent = Agent::parse(name).ok()?;
            let marker_dir = hooks::detect_root_marker(root, agent);
            let command = hooks::detect_root_command(agent);
            let status = match (marker_dir, command) {
                (true, true) => "both",
                (true, false) => "marker_only",
                (false, true) => "command_only",
                (false, false) => "none",
            };
            Some(Builtin {
                id: (*name).to_string(),
                name: agent.name().to_string(),
                marker: marker_dir,
                command,
                status: status.to_string(),
            })
        })
        .collect();

    let mut candidates = Vec::new();
    if let Ok(entries) = fs::read_dir(root) {
        for entry in entries.flatten() {
            let path = entry.path();
            // 不跟随符号链接：一是避免扫到网络盘，二是链接指回主目录时会递归。
            if path.is_symlink() || !path.is_dir() {
                continue;
            }
            let name = match path.file_name().and_then(|n| n.to_str()) {
                Some(name) => name,
                None => continue,
            };
            if !name.starts_with('.') || SKIP.contains(&name) {
                continue;
            }
            // 已经被内置预设认领的目录不再当候选。
            if hooks::ALL_NAMES
                .iter()
                .filter_map(|n| Agent::parse(n).ok())
                .any(|agent| hooks::detect_root_marker(root, agent) && marker_owned_by(&path, agent, root))
            {
                continue;
            }
            let markers: Vec<String> = MARKERS
                .iter()
                .filter(|m| path.join(m).exists())
                .map(|m| (*m).to_string())
                .collect();
            if markers.is_empty() {
                continue;
            }
            let (family_guess, confidence) = guess_family(name, &markers);
            candidates.push(Candidate {
                dir: name.to_string(),
                markers,
                family_guess: family_guess.to_string(),
                confidence,
                command: draft_command(name, family_guess),
            });
        }
    }
    candidates.sort_by(|a, b| a.dir.cmp(&b.dir));

    Report {
        root: root.display().to_string(),
        builtins,
        candidates,
    }
}

/// 这个目录是否就是某家预设的痕迹目录（或其祖先）。
fn marker_owned_by(path: &Path, agent: Agent, root: &Path) -> bool {
    let marker = hooks::detect_root_marker_path(root, agent);
    marker
        .map(|m| path == m || m.starts_with(path))
        .unwrap_or(false)
}

/// 按目录名猜同构家族。**只是猜测**，置信度明示给用户。
///
/// 目前内置十一家里，绝大多数冷门工具都是 Claude Code JSON 家族 —— 但
/// 「大多数」不等于「这一家」，所以置信度分档写清楚，命令草稿也注明要人工确认。
fn guess_family(dir: &str, markers: &[String]) -> (&'static str, u8) {
    let dir = dir.to_ascii_lowercase();
    if dir.contains("codex") || dir.contains("openai") {
        return ("codex", 80);
    }
    if dir.contains("gemini") || dir.contains("google") {
        return ("gemini", 80);
    }
    if dir.contains("cursor") {
        return ("cursor", 80);
    }
    if dir.contains("goose") {
        return ("goose", 75);
    }
    if markers.iter().any(|m| m == "plugins" || m == "extensions") {
        // 插件目录形状最像 Pi / opencode：都靠自动加载一个文件。
        return ("pi", 55);
    }
    ("claude-code", 40)
}

/// 生成一条**只读展示**的命令草稿。用户复制后自己决定要不要执行。
fn draft_command(dir: &str, family: &str) -> String {
    let id = dir.trim_start_matches('.').replace(['_', ' '], "-").to_ascii_lowercase();
    let name = dir.trim_start_matches('.').to_string();
    let config = format!("{dir}/settings.json");
    format!(
        "signalhub add-agent --id {id} --name \"{name}\" --family {family} --config {config} --marker {dir}"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn skip_list_covers_sensitive_dirs() {
        for name in [".ssh", ".aws", ".gnupg", ".kube", ".docker", ".config/gh"] {
            assert!(SKIP.contains(&name), "{name} 该被跳过");
        }
    }

    #[test]
    fn guess_family_prefers_explicit_names() {
        assert_eq!(guess_family(".my-codex", &[]), ("codex", 80));
        assert_eq!(guess_family(".gemini-cli", &[]), ("gemini", 80));
        assert_eq!(guess_family(".cursor-old", &[]), ("cursor", 80));
    }

    #[test]
    fn unknown_dir_falls_back_to_claude_family_with_low_confidence() {
        let (family, confidence) = guess_family(".roo", &["settings.json".into()]);
        assert_eq!(family, "claude-code");
        assert!(confidence <= 50, "猜的就要明说置信度低");
    }

    #[test]
    fn plugin_dirs_guess_pi() {
        assert_eq!(guess_family(".fex", &["extensions".into()]), ("pi", 55));
    }

    #[test]
    fn draft_command_is_copyable() {
        let cmd = draft_command(".roo", "claude-code");
        assert!(cmd.contains("--id roo"), "{cmd}");
        assert!(cmd.contains("--family claude-code"), "{cmd}");
        assert!(cmd.contains("--config .roo/settings.json"), "{cmd}");
        assert!(cmd.contains("--marker .roo"), "{cmd}");
    }

    #[test]
    fn scan_empty_root_has_no_candidates() {
        let dir = std::env::temp_dir().join(format!("sh-discover-empty-{}", std::process::id()));
        let _ = fs::create_dir_all(&dir);
        let report = scan(&dir);
        assert!(report.candidates.is_empty());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn scan_lists_hidden_dir_with_marker_file() {
        let dir = std::env::temp_dir().join(format!("sh-discover-marker-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let _ = fs::create_dir_all(dir.join(".roo"));
        let _ = fs::write(dir.join(".roo/settings.json"), "{}");
        let report = scan(&dir);
        assert!(report.candidates.iter().any(|c| c.dir == ".roo"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn scan_skips_sensitive_dir_even_with_marker() {
        let dir = std::env::temp_dir().join(format!("sh-discover-skip-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let _ = fs::create_dir_all(dir.join(".ssh"));
        let _ = fs::write(dir.join(".ssh/settings.json"), "{}");
        let report = scan(&dir);
        assert!(!report.candidates.iter().any(|c| c.dir == ".ssh"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn scan_skips_symlink_dir() {
        let dir = std::env::temp_dir().join(format!("sh-discover-link-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let _ = fs::create_dir_all(&dir);
        let target = dir.join(".real");
        let _ = fs::create_dir_all(&target);
        let _ = fs::write(target.join("settings.json"), "{}");
        #[cfg(unix)]
        std::os::unix::fs::symlink(&target, dir.join(".link")).ok();
        #[cfg(windows)]
        std::os::windows::fs::symlink_dir(&target, dir.join(".link")).ok();
        let report = scan(&dir);
        assert!(report.candidates.iter().any(|c| c.dir == ".real"));
        assert!(!report.candidates.iter().any(|c| c.dir == ".link"));
        let _ = fs::remove_dir_all(&dir);
    }
}
