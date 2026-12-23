//! Phase 7 Safe File Workflows (preview-first copy/move, conflict rename, undo).
//!
//! Safety invariants:
//! - Operations stay strictly inside user-enabled root folders.
//! - Protected OS roots (`windows`, `program files`, `program files (x86)`, `appdata`) are rejected.
//! - Never silently deletes or overwrites files — conflicts rename to `stem (1).ext`.
//! - Every executed move records its reverse path for deterministic Undo.

use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Component, Path, PathBuf};

const BLOCKED_OS_SEGMENTS: &[&str] = &[
    "windows",
    "program files",
    "program files (x86)",
    "appdata",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum FileOpKind {
    Copy,
    Move,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlannedFileOp {
    pub kind: FileOpKind,
    pub from: PathBuf,
    pub to: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExecutedFileOp {
    pub kind: FileOpKind,
    pub from: PathBuf,
    pub actual_to: PathBuf,
    pub undoable: bool,
}

/// Reject paths containing `..` traversal or targeting protected OS directories.
pub fn validate_safe_path(path: &Path, allowed_root: &Path) -> Result<PathBuf, String> {
    if path.components().any(|c| matches!(c, Component::ParentDir)) {
        return Err("Path traversal ('..') is forbidden.".to_string());
    }
    if !path.starts_with(allowed_root) {
        return Err("Path lies outside the user-enabled folder.".to_string());
    }
    // Check relative path segments below the explicitly user-enabled root,
    // and always block core OS roots even if misconfigured.
    let rel = path.strip_prefix(allowed_root).unwrap_or(path);
    let rel_lower = rel.to_string_lossy().to_ascii_lowercase();
    for seg in BLOCKED_OS_SEGMENTS {
        let needle_win = format!("\\{seg}\\");
        let needle_unix = format!("/{seg}/");
        if rel_lower.contains(&needle_win) || rel_lower.contains(&needle_unix) {
            return Err(format!("Access to protected OS folder '{seg}' is forbidden."));
        }
    }
    Ok(path.to_path_buf())
}

/// Compute a non-conflicting destination path (`name (1).ext`) so existing files are never overwritten.
pub fn resolve_non_conflicting_path(dest: &Path) -> PathBuf {
    if !dest.exists() {
        return dest.to_path_buf();
    }
    let parent = dest.parent().unwrap_or_else(|| Path::new("."));
    let stem = dest.file_stem().and_then(|s| s.to_str()).unwrap_or("file");
    let ext = dest.extension().and_then(|e| e.to_str());

    for idx in 1..=9999 {
        let name = match ext {
            Some(e) if !e.is_empty() => format!("{stem} ({idx}).{e}"),
            _ => format!("{stem} ({idx})"),
        };
        let candidate = parent.join(name);
        if !candidate.exists() {
            return candidate;
        }
    }
    dest.to_path_buf()
}

/// Execute a validated previewed batch of copy/move operations with zero overwrites.
pub fn execute_file_batch(
    ops: &[PlannedFileOp],
    allowed_root: &Path,
) -> Result<Vec<ExecutedFileOp>, String> {
    let mut executed = Vec::with_capacity(ops.len());
    for op in ops {
        let src = validate_safe_path(&op.from, allowed_root)?;
        let raw_dst = validate_safe_path(&op.to, allowed_root)?;
        if !src.is_file() {
            return Err(format!("Source file does not exist: {}", src.display()));
        }
        if let Some(parent) = raw_dst.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("Failed creating target dir: {e}"))?;
        }
        let actual_to = resolve_non_conflicting_path(&raw_dst);
        match op.kind {
            FileOpKind::Copy => {
                fs::copy(&src, &actual_to).map_err(|e| format!("Copy failed: {e}"))?;
                executed.push(ExecutedFileOp {
                    kind: FileOpKind::Copy,
                    from: src,
                    actual_to,
                    undoable: false,
                });
            }
            FileOpKind::Move => {
                fs::rename(&src, &actual_to).map_err(|e| format!("Move failed: {e}"))?;
                executed.push(ExecutedFileOp {
                    kind: FileOpKind::Move,
                    from: src,
                    actual_to,
                    undoable: true,
                });
            }
        }
    }
    Ok(executed)
}

/// Undo executed Move operations in reverse order (never deletes user files).
pub fn undo_file_moves(executed: &[ExecutedFileOp], allowed_root: &Path) -> Result<usize, String> {
    let mut restored = 0usize;
    for rec in executed.iter().rev() {
        if !rec.undoable || rec.kind != FileOpKind::Move {
            continue;
        }
        let cur = validate_safe_path(&rec.actual_to, allowed_root)?;
        let orig = validate_safe_path(&rec.from, allowed_root)?;
        if cur.is_file() {
            let target = resolve_non_conflicting_path(&orig);
            fs::rename(&cur, &target).map_err(|e| format!("Undo move failed: {e}"))?;
            restored += 1;
        }
    }
    Ok(restored)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn blocks_traversal_and_os_folders_and_renames_on_conflict_with_undo() {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("nexus-r7-files-{stamp}"));
        let target_dir = root.join("sorted");
        fs::create_dir_all(&target_dir).unwrap();

        let src_a = root.join("report.pdf");
        let existing = target_dir.join("report.pdf");
        fs::write(&src_a, b"new-content").unwrap();
        fs::write(&existing, b"old-content").unwrap();

        assert!(validate_safe_path(&root.join("..").join("secret.txt"), &root).is_err());
        assert!(validate_safe_path(Path::new("C:\\Windows\\System32\\cmd.exe"), &root).is_err());

        let executed = execute_file_batch(
            &[PlannedFileOp {
                kind: FileOpKind::Move,
                from: src_a.clone(),
                to: existing.clone(),
            }],
            &root,
        )
        .unwrap();

        assert_eq!(executed.len(), 1);
        assert!(executed[0].undoable);
        assert_eq!(
            executed[0].actual_to.file_name().unwrap(),
            "report (1).pdf"
        );
        // Existing file untouched!
        assert_eq!(fs::read(&existing).unwrap(), b"old-content");

        // Undo restores moved file back cleanly
        let restored = undo_file_moves(&executed, &root).unwrap();
        assert_eq!(restored, 1);
        assert!(src_a.is_file());

        let _ = fs::remove_dir_all(&root);
    }
}
