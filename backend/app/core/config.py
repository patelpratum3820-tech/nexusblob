"""
Configuration module for NEXUS Local-First AI OS.
Safe defaults, no auto-startup, strictly local file boundaries.
"""
from pathlib import Path
import os

BASE_DIR = Path(__file__).resolve().parent.parent.parent
DATA_DIR = BASE_DIR / "data"
DATA_DIR.mkdir(parents=True, exist_ok=True)

SQLITE_DB_PATH = DATA_DIR / "nexus.db"
DEFAULT_HOST = "127.0.0.1"
DEFAULT_PORT = 8765

# Resource Management Defaults
RESOURCE_SAMPLE_INTERVAL_SEC = 5.0
RESOURCE_IDLE_SAMPLE_INTERVAL_SEC = 15.0
MAX_SAFE_CPU_PERCENT = 80.0
MIN_SAFE_AVAILABLE_RAM_GB = 0.0

# Non-Overridable Hard Safety Boundaries
# User settings may be stricter, but CPU cannot exceed 80.0%.
HARD_MAX_CPU_PERCENT = 80.0          # Task admission threshold: cannot exceed 80.0%
HARD_MIN_AVAILABLE_RAM_GB = 0.0     # RAM reserve disabled per user request (0.0 GB)

# Antigravity & OS Priority Constraints
ANTIGRAVITY_PRIORITY_RESERVE_RAM_GB = 0.0
SINGLE_MODEL_RESIDENCE_ONLY = True
ALLOW_EMBEDDING_CONCURRENCY = False

# Safe environment settings
ALLOW_BACKGROUND_INDEXING = False
AUTO_START_LOCAL_MODELS = False
ENABLE_AUTO_STARTUP = False

# Confirmed Model Role Assignments (Approved by Concurrency Benchmark)
MODEL_ROLES = {
    "default_assistant": "gemma3:1b",
    "coding_assistant": "qwen2.5-coder:1.5b",
    "restricted_reasoning": "phi4-mini:latest",
    "memory_embeddings": "nomic-embed-text:latest",
    "optional": "qwen3:1.7b"
}

# Embedded Standalone GGUF Runtime (Run AI without external Ollama daemon)
EMBEDDED_LLAMA_HOST = "127.0.0.1"
EMBEDDED_LLAMA_PORT = 11435
EMBEDDED_LLAMA_BINARY_ENV = "NEXUS_LLAMA_SERVER_BIN"
EMBEDDED_MODELS_DIR = BASE_DIR / "models"
OLLAMA_MODELS_DIR_ENV = "OLLAMA_MODELS"
