//! Workspace services: scrubbed memory, notes, and deterministic self-knowledge (Stage R5).
//!
//! Guarantees:
//! - Every memory write passes through `nexus_core::scrubber::assert_no_secrets`
//!   so API keys, tokens, private keys, and passwords are blocked before persistence.
//! - Self-knowledge queries ("how much RAM is free?", "what model is active?",
//!   "what are my limits?") are answered deterministically from real runtime state,
//!   never hallucinated by an LLM.

use nexus_core::scrubber::{assert_no_secrets, SecretDetectedError};
use nexus_core::{HARD_MAX_CPU_PERCENT, HARD_MIN_AVAILABLE_RAM_GB};
use nexus_resource::ResourceMetrics;
use serde::{Deserialize, Serialize};
use std::sync::Mutex;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemoryEntry {
    pub id: u64,
    pub category: String,
    pub content: String,
}

#[derive(Default)]
pub struct MemoryStore {
    next_id: Mutex<u64>,
    entries: Mutex<Vec<MemoryEntry>>,
}

impl MemoryStore {
    pub fn new() -> Self {
        Self::default()
    }

    /// Save a memory entry after passing the deterministic secret scrubber safety net.
    pub fn save(&self, category: &str, content: &str) -> Result<MemoryEntry, SecretDetectedError> {
        let cat = category.trim();
        let body = content.trim();
        assert_no_secrets(&[cat, body])?;

        let mut id_guard = self.next_id.lock().expect("next_id mutex poisoned");
        *id_guard += 1;
        let entry = MemoryEntry {
            id: *id_guard,
            category: if cat.is_empty() { "general" } else { cat }.to_string(),
            content: body.to_string(),
        };
        self.entries
            .lock()
            .expect("entries mutex poisoned")
            .push(entry.clone());
        Ok(entry)
    }

    pub fn list(&self) -> Vec<MemoryEntry> {
        self.entries.lock().expect("entries mutex poisoned").clone()
    }

    pub fn search(&self, query: &str) -> Vec<MemoryEntry> {
        let q = query.trim().to_ascii_lowercase();
        if q.is_empty() {
            return self.list();
        }
        self.entries
            .lock()
            .expect("entries mutex poisoned")
            .iter()
            .filter(|e| {
                e.content.to_ascii_lowercase().contains(&q)
                    || e.category.to_ascii_lowercase().contains(&q)
            })
            .cloned()
            .collect()
    }

    pub fn delete(&self, id: u64) -> bool {
        let mut guard = self.entries.lock().expect("entries mutex poisoned");
        let before = guard.len();
        guard.retain(|e| e.id != id);
        guard.len() < before
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NoteEntry {
    pub id: u64,
    pub title: String,
    pub done: bool,
}

#[derive(Default)]
pub struct NotesStore {
    next_id: Mutex<u64>,
    notes: Mutex<Vec<NoteEntry>>,
}

impl NotesStore {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn create(&self, title: &str) -> Result<NoteEntry, String> {
        let clean = title.trim();
        if clean.is_empty() {
            return Err("Note title cannot be empty.".to_string());
        }
        assert_no_secrets(&[clean]).map_err(|e| e.to_string())?;
        let mut id_guard = self.next_id.lock().expect("next_id mutex poisoned");
        *id_guard += 1;
        let note = NoteEntry {
            id: *id_guard,
            title: clean.to_string(),
            done: false,
        };
        self.notes
            .lock()
            .expect("notes mutex poisoned")
            .push(note.clone());
        Ok(note)
    }

    pub fn toggle_done(&self, id: u64) -> Option<NoteEntry> {
        let mut guard = self.notes.lock().expect("notes mutex poisoned");
        let note = guard.iter_mut().find(|n| n.id == id)?;
        note.done = !note.done;
        Some(note.clone())
    }

    pub fn list(&self) -> Vec<NoteEntry> {
        self.notes.lock().expect("notes mutex poisoned").clone()
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct SelfQueryResponse {
    pub handled: bool,
    pub topic: Option<&'static str>,
    pub reply: Option<String>,
}

/// Deterministic Stage-A self-knowledge router matching Python `self_knowledge.py`.
pub fn route_self_query(
    message: &str,
    active_model: &str,
    active_provider: &str,
    metrics: &ResourceMetrics,
) -> SelfQueryResponse {
    let q = message.trim().to_ascii_lowercase();

    if q.contains("ram") && (q.contains("free") || q.contains("available") || q.contains("how much")) {
        let reply = match (metrics.ram_available_gb, metrics.ram_total_gb) {
            (Some(avail), Some(total)) => {
                format!("Available RAM: {avail:.2} GB free out of {total:.2} GB total (safety reserve: {HARD_MIN_AVAILABLE_RAM_GB:.1} GB).")
            }
            _ => "RAM telemetry is currently unavailable (fail-closed safety active).".to_string(),
        };
        return SelfQueryResponse {
            handled: true,
            topic: Some("ram"),
            reply: Some(reply),
        };
    }

    if (q.contains("what model") || q.contains("active model") || q.contains("which model"))
        && (q.contains("active") || q.contains("running") || q.contains("using") || q.contains("current"))
    {
        return SelfQueryResponse {
            handled: true,
            topic: Some("active_model"),
            reply: Some(format!(
                "Active model: {active_model} via provider '{active_provider}' (single-model residency enforced)."
            )),
        };
    }

    if q.contains("limit") && (q.contains("cpu") || q.contains("ram") || q.contains("safety")) {
        return SelfQueryResponse {
            handled: true,
            topic: Some("limits"),
            reply: Some(format!(
                "Safety limits: CPU max {HARD_MAX_CPU_PERCENT:.0}%, minimum free RAM reserve {HARD_MIN_AVAILABLE_RAM_GB:.1} GB."
            )),
        };
    }

    if q.contains("what is nexus") || q.contains("what is nexusblob") || q.contains("who are you") {
        return SelfQueryResponse {
            handled: true,
            topic: Some("about"),
            reply: Some(
                "NexusBlob is a local-first personal AI desktop workspace running on your PC with a mandatory Privacy Gateway, allowlisted PC actions, and real-time hardware guardrails."
                    .to_string(),
            ),
        };
    }

    SelfQueryResponse {
        handled: false,
        topic: None,
        reply: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_metrics() -> ResourceMetrics {
        ResourceMetrics {
            cpu_percent: Some(18.5),
            ram_total_gb: Some(16.0),
            ram_available_gb: Some(6.42),
            ram_used_gb: Some(9.58),
            ram_load_percent: Some(60.0),
            telemetry_available: true,
            status: "normal",
            can_start_heavy_task: true,
        }
    }

    #[test]
    fn memory_store_blocks_secrets_and_supports_search_delete() {
        let store = MemoryStore::new();
        assert!(store
            .save("keys", "ghp_1234567890abcdefghij1234")
            .is_err());
        assert!(store.list().is_empty());

        let m = store.save("project", "NexusBlob uses Rust and Electron").unwrap();
        assert_eq!(store.search("rust").len(), 1);
        assert!(store.delete(m.id));
        assert!(store.list().is_empty());
    }

    #[test]
    fn notes_store_creates_toggles_and_blocks_secrets() {
        let notes = NotesStore::new();
        let n = notes.create("Test Stage R5").unwrap();
        assert!(!n.done);
        assert_eq!(notes.toggle_done(n.id).unwrap().done, true);
        assert!(notes.create("password=supersecret123").is_err());
    }

    #[test]
    fn self_knowledge_router_answers_real_data_and_passes_normal_chat() {
        let m = sample_metrics();

        let ram = route_self_query("how much RAM is free?", "gemma3:1b", "ollama", &m);
        assert!(ram.handled);
        assert!(ram.reply.unwrap().contains("6.42 GB free"));

        let model = route_self_query("what model is active right now?", "gemma3:1b", "ollama", &m);
        assert!(model.handled);
        assert!(model.reply.unwrap().contains("gemma3:1b"));

        let limits = route_self_query("what are my cpu and ram safety limits?", "gemma3:1b", "ollama", &m);
        assert!(limits.handled);
        assert!(limits.reply.unwrap().contains("80%"));

        let normal = route_self_query("Explain ownership in Rust", "gemma3:1b", "ollama", &m);
        assert!(!normal.handled);
    }
}
