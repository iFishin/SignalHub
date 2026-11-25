//! 「我不用了」的完整退出：摘 hook → 关自启 → 删数据目录。
//!
//! 为什么单独一处编排而不是让前端逐个调现成的命令：这三步**有顺序**，而且
//! 任何一步失败都不能悄悄吞掉。只删 `~/.signalhub` 是不够的 —— hook 还写在
//! 用户的 `.claude/settings.json` 里，下次那个智能体启动还会往一个不存在的
//! 服务上报；自启也还在，重启之后灯又亮了。那叫「卸载了一半」，比不卸更糟。
//!
//! **删目录放在最后**，且执行前会置 [`UNINSTALLING`]：应用的 `RunEvent::Exit`
//! 还要落盘一份灯窗位置（`lamps::save_open_positions`），不挡住的话刚删完的
//! 目录立刻又带着 `lamp-positions.json` 长回来。

use crate::{agents, config, hooks};
use std::fs;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use tauri_plugin_autostart::ManagerExt;

/// 正在卸载。退出事件据此跳过一切写盘。
pub static UNINSTALLING: AtomicBool = AtomicBool::new(false);

pub fn is_uninstalling() -> bool {
    UNINSTALLING.load(Ordering::Relaxed)
}

/// 卸载前给用户看的清单。**只读，绝不创建目录**。
#[derive(serde::Serialize, Debug, Clone, PartialEq, Eq)]
pub struct UninstallPreview {
    /// 数据目录路径（可能还不存在）
    pub data_dir: String,
    /// 目录里现有的条目名（文件 + 子目录），供界面一行行列出来
    pub entries: Vec<String>,
    /// 检测到已接入的 hook id
    pub hooks: Vec<String>,
    /// 开机自启当前是否开着
    pub autostart: bool,
}

/// 每一步的结果。逐项列出失败，而不是一句「卸载失败」——
/// 用户得知道是 hook 没摘掉还是目录没删掉，才能决定下一步怎么办。
#[derive(serde::Serialize, Debug, Clone, PartialEq, Eq)]
pub struct UninstallReport {
    pub hooks_removed: Vec<String>,
    /// (hook id, 原因)。插件式的 hook 文件被用户改过时需要手动处理。
    pub hooks_failed: Vec<(String, String)>,
    pub autostart_off: bool,
    /// 数据目录是否删除成功。目录本来就不存在也算成功。
    pub data_dir_removed: bool,
    pub data_dir: String,
}

/// 列出所有候选 hook：内置的 + 用户自定义预设。
///
/// 和 `detect_agents` 同一套枚举，否则会出现「接入页看得到的 hook，卸载时
/// 没被摘掉」。自定义预设读不出来不影响内置的（部分成功）。
fn all_presets() -> Vec<hooks::Preset> {
    let builtin = hooks::ALL_NAMES
        .iter()
        .filter_map(|id| hooks::Preset::parse(id).ok());
    let custom = agents::load()
        .agents
        .into_iter()
        .map(hooks::Preset::Custom);
    builtin.chain(custom).collect()
}

/// 目录里现有的条目名，按名字排序（界面的清单要稳定，不能每次刷新跳顺序）。
fn dir_entries(dir: &Path) -> Vec<String> {
    let Ok(read) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut names: Vec<String> = read
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

/// 只读预览：列出会动的三样东西。
pub fn preview(autostart: bool) -> UninstallPreview {
    let dir = config::data_dir_path();
    let display = dir
        .as_ref()
        .map(|path| path.to_string_lossy().into_owned())
        .unwrap_or_default();
    let entries = dir.map(|path| dir_entries(&path)).unwrap_or_default();
    let hooks = all_presets()
        .iter()
        .filter(|preset| hooks::preset_installed(preset))
        .map(|preset| preset.id().to_string())
        .collect();
    UninstallPreview {
        data_dir: display,
        entries,
        hooks,
        autostart,
    }
}

/// 执行卸载。**不动应用进程** —— 退出由前端拿到报告后再调 `quit`，
/// 这样失败项能显示在界面上，而不是随进程一起消失。
pub fn execute(app: &tauri::AppHandle, autostart: bool) -> UninstallReport {
    // 先立标志：从这里开始到进程真正退出之间，任何写盘都不该再把目录建回来。
    UNINSTALLING.store(true, Ordering::Relaxed);

    let dir = config::data_dir_path();
    let display = dir
        .as_ref()
        .map(|path| path.to_string_lossy().into_owned())
        .unwrap_or_default();

    let mut hooks_removed = Vec::new();
    let mut hooks_failed = Vec::new();
    for preset in all_presets() {
        if !hooks::preset_installed(&preset) {
            continue;
        }
        let id = preset.id().to_string();
        match hooks::uninstall_preset(&preset, false) {
            Ok(_) => hooks_removed.push(id),
            Err(err) => hooks_failed.push((id, err)),
        }
    }

    // 自启关不掉不是致命错误（用户还能自己去系统设置里关），但要报出来。
    let autostart_off = if autostart {
        match app.autolaunch().disable() {
            Ok(()) => true,
            Err(err) => {
                hooks_failed.push(("autostart".into(), format!("关闭开机自启失败: {err}")));
                false
            }
        }
    } else {
        true
    };

    let data_dir_removed = match dir {
        Ok(path) => remove_dir(&path),
        // 解析不出主目录就没法删；这种情况预览里也拿不到路径，如实报失败。
        Err(err) => {
            hooks_failed.push(("data_dir".into(), err.to_string()));
            false
        }
    };

    UninstallReport {
        hooks_removed,
        hooks_failed,
        autostart_off,
        data_dir_removed,
        data_dir: display,
    }
}

/// 目录不存在视为已删除（幂等）。删不掉才失败。
fn remove_dir(path: &Path) -> bool {
    if !path.exists() {
        return true;
    }
    fs::remove_dir_all(path).is_ok() || !path.exists()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::Ordering;

    /// 报告要能被前端逐项读出来：哪一步失败、失败在哪个 hook，都不能
    /// 被压成一句笼统的「卸载失败」。这条守住字段本身没被序列化属性漏掉。
    #[test]
    fn a_report_carries_each_failed_step_separately() {
        let report = UninstallReport {
            hooks_removed: vec!["claude-code".into()],
            hooks_failed: vec![("cursor".into(), "权限不足".into())],
            autostart_off: true,
            data_dir_removed: false,
            data_dir: "/tmp/.signalhub".into(),
        };
        let json = serde_json::to_value(&report).unwrap();
        assert_eq!(json["hooks_removed"][0], "claude-code");
        assert_eq!(json["hooks_failed"][0][0], "cursor");
        assert_eq!(json["hooks_failed"][0][1], "权限不足");
        assert_eq!(json["autostart_off"], true);
        assert_eq!(json["data_dir_removed"], false);
    }

    /// 删目录是幂等的：预览过的目录可能在两次点击之间被用户自己删了。
    #[test]
    fn removing_an_absent_dir_counts_as_success() {
        let missing = std::env::temp_dir().join("signalhub-uninstall-never-exists");
        let _ = fs::remove_dir_all(&missing);
        assert!(remove_dir(&missing), "本来就不存在也算删掉了");
    }

    /// 预览阶段目录可能压根不存在（从没写成功过）。这时候要给出空清单，
    /// 而不是报错吓人 —— 用户仍未确认，预览不能有任何副作用。
    #[test]
    fn listing_a_missing_dir_is_empty_not_an_error() {
        let missing = std::env::temp_dir().join("signalhub-uninstall-preview-missing");
        let _ = fs::remove_dir_all(&missing);
        assert!(dir_entries(&missing).is_empty());

        let present = std::env::temp_dir().join("signalhub-uninstall-preview-entries");
        let _ = fs::remove_dir_all(&present);
        fs::create_dir_all(&present).unwrap();
        fs::write(present.join("token"), "x").unwrap();
        fs::write(present.join("config.json"), "{}").unwrap();
        assert_eq!(dir_entries(&present), ["config.json", "token"], "清单要按名字排序");
        let _ = fs::remove_dir_all(&present);
    }

    #[test]
    fn the_uninstall_flag_can_be_set_and_read() {
        UNINSTALLING.store(false, Ordering::Relaxed);
        assert!(!is_uninstalling());
        UNINSTALLING.store(true, Ordering::Relaxed);
        assert!(is_uninstalling());
        // 复位，别影响同进程里的其它测试。
        UNINSTALLING.store(false, Ordering::Relaxed);
    }
}
