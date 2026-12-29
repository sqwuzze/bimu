//! Git-панель: состояние репозитория, в котором лежит открытый файл.
//!
//! Используется системный `git` (как у nano-плагинов и т.п.): никаких
//! библиотек — только `git status --porcelain` и `git log`.

use std::path::{Path, PathBuf};
use std::process::Command;

use crate::app::{App, GitLine, GitPanel, Panel};

/// Найти корень репозитория: подняться от `start` вверх до каталога с `.git`.
pub fn repo_root(start: &Path) -> Option<PathBuf> {
    let mut dir = start.to_path_buf();
    loop {
        if dir.join(".git").exists() {
            return Some(dir);
        }
        if !dir.pop() {
            return None;
        }
    }
}

/// Открыть/закрыть git-панель (Ctrl+G).
pub fn toggle(app: &mut App) {
    if let Some(Panel::Git(_)) = app.panel {
        app.panel = None;
        return;
    }
    refresh(app);
}

/// Перечитать состояние репозитория и показать панель.
pub fn refresh(app: &mut App) {
    let dir = app.base_dir.clone();

    let Some(root) = repo_root(&dir) else {
        app.panel = Some(Panel::Git(GitPanel {
            repo: dir,
            branch: None,
            head: None,
            lines: Vec::new(),
            error: Some("не git-репозиторий".into()),
        }));
        return;
    };

    match git_status(&root) {
        Ok(panel) => app.panel = Some(Panel::Git(panel)),
        Err(e) => app.panel = Some(Panel::Git(GitPanel {
            repo: root,
            branch: None,
            head: None,
            lines: Vec::new(),
            error: Some(e),
        })),
    }
}

/// `git status --porcelain --branch` + короткий лог последнего коммита.
fn git_status(root: &Path) -> Result<GitPanel, String> {
    let out = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["status", "--porcelain", "--branch"])
        .output()
        .map_err(|e| format!("не удалось запустить git: {e}"))?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
    }
    let stdout = String::from_utf8_lossy(&out.stdout).to_string();

    let mut branch = None;
    let mut lines = Vec::new();
    for line in stdout.lines() {
        if let Some(rest) = line.strip_prefix("## ") {
            // "main...origin/main [ahead 1]", "main", "No commits yet on main"
            let b = rest
                .strip_prefix("No commits yet on ")
                .unwrap_or(rest);
            branch = Some(b.split(['.', ' ']).next().unwrap_or(b).to_string());
        } else if line.len() >= 4 {
            let status = line[..2].trim().to_string();
            let mut path = line[3..].to_string();
            // Переименования: "R  old -> new" — показываем только новый путь
            if let Some((_, new)) = path.split_once(" -> ") {
                path = new.to_string();
            }
            lines.push(GitLine { status, path });
        }
    }

    // Последний коммит (в пустом репозитории его нет — не ошибка)
    let head = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["log", "-1", "--format=%h %s"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .filter(|s| !s.is_empty());

    Ok(GitPanel {
        repo: root.to_path_buf(),
        branch,
        head,
        lines,
        error: None,
    })
}

/// Максимум файлов в списке палитры (чтобы не забивать терминал).
const FILE_LIST_CAP: usize = 2000;

/// Список файлов проекта: в git-репозитории — `git ls-files`, иначе обход
/// каталога (скрывает `.git`, `target`, `node_modules`, скрытые каталоги).
/// Пути — абсолютные, не более `FILE_LIST_CAP`.
pub fn list_files(root: &Path) -> Vec<PathBuf> {
    if let Some(repo) = repo_root(root) {
        if let Ok(files) = git_ls_files(&repo) {
            return files;
        }
    }
    let mut out = Vec::new();
    walk(root, &mut out);
    out.sort();
    out.truncate(FILE_LIST_CAP);
    out
}

/// `git ls-files -z --full-name` из корня репозитория; пути — к корню.
fn git_ls_files(repo: &Path) -> Result<Vec<PathBuf>, String> {
    let out = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(["ls-files", "-z", "--full-name"])
        .output()
        .map_err(|e| format!("не удалось запустить git: {e}"))?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
    }
    let files = String::from_utf8_lossy(&out.stdout)
        .split('\0')
        .filter(|s| !s.is_empty())
        .take(FILE_LIST_CAP)
        .map(|rel| repo.join(rel))
        .collect();
    Ok(files)
}

/// Рекурсивный обход каталога (запасной вариант вне git). Пути — абсолютные.
fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
    if out.len() >= FILE_LIST_CAP {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        if out.len() >= FILE_LIST_CAP {
            return;
        }
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().to_string();
        let Ok(ft) = entry.file_type() else { continue };
        if ft.is_dir() {
            if !name.starts_with('.') && name != "target" && name != "node_modules" {
                walk(&path, out);
            }
        } else if ft.is_file() {
            out.push(path);
        }
    }
}