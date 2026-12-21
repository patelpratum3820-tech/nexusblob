export type NavigationTab =
  | 'today'
  | 'chat'
  | 'voice'
  | 'messages'
  | 'projects'
  | 'discovery'
  | 'research'
  | 'actions'
  | 'memory'
  | 'settings';
export type ApprovalScope = 'once' | 'session' | 'always';

export type OwlMood = 'calm' | 'focused' | 'happy' | 'caring' | 'alert' | 'listening';

export type CompanionEyeState = 'idle' | 'blink' | 'look_left' | 'look_right' | 'listening' | 'processing' | 'happy';

export interface ScheduleBlock {
  id: string;
  time: string;
  title: string;
  source: 'email' | 'message' | 'calendar' | 'focus';
  duration: string;
  status: 'done' | 'current' | 'upcoming';
}

export interface MeetingReminder {
  id: string;
  time: string;
  title: string;
  startsIn: string;
  participants: string;
  isUrgent?: boolean;
}

export interface ImportantTask {
  id: string;
  title: string;
  completed: boolean;
  priority: 'high' | 'normal';
  dueLabel?: string;
}

export interface MessageSummaryItem {
  id: string;
  sender: string;
  channel: 'Email' | 'Slack' | 'WhatsApp' | 'System';
  topic: string;
  summary: string;
  unreadCount: number;
  timeLabel: string;
  urgency: 'high' | 'normal';
}

export interface ActionLogEntry {
  id: string;
  time: string;
  action: string;
  target: string;
  result: string;
  status: 'undoable' | 'locked' | 'undone';
}

export interface RoutineItem {
  id: string;
  title: string;
  trigger: string;
  stepsSummary: string;
  approved: boolean;
}

export interface ModelBenchmarkEntry {
  model: string;
  display_name: string;
  status: 'ok' | 'skipped_admission' | 'skipped_invalid' | 'failed';
  tokens_per_second?: number;
  elapsed_ms?: number;
  eval_count?: number;
  provider?: string;
  is_mock?: boolean;
  ram_used_gb?: number | null;
  ram_available_gb?: number | null;
  size_gb?: number | null;
  capabilities?: string[];
  error?: string;
  benchmarked_at?: string;
}

export interface TaskAssignmentDefinition {
  task: string;
  label: string;
  criteria: string;
}

export interface TaskAssignmentsResponse {
  saved: {
    mode: 'auto' | 'manual';
    assignments: Record<string, string>;
    reasons: Record<string, string>;
    updated_at?: string | null;
  };
  recommended_auto: {
    mode: 'auto';
    assignments: Record<string, string>;
    reasons: Record<string, string>;
    hardware_tier?: string;
    hardware_tier_label?: string;
  };
  task_definitions: TaskAssignmentDefinition[];
  models?: AIModelCatalogItem[];
}

export interface SetupCatalogModelItem {
  tag: string;
  display_name: string;
  size_gb: number;
  min_ram_gb: number;
  recommended_system_ram_gb: number;
  role: string;
  role_label: string;
  license: string;
  license_summary: string;
  default_benchmark_tps: number;
  is_chat_allowed: boolean;
  requires_confirmation: boolean;
  capabilities: string[];
  fit_status: 'compatible' | 'limited' | 'not_recommended' | 'recommended' | 'optional' | 'heavy_restricted' | 'insufficient_resources';
  fit_label: string;
  fit_reason: string;
  fits_hardware: boolean;
  version_compatible?: boolean;
  min_ollama_version?: string | null;
  quantization?: string;
  runtime_num_ctx?: number;
  estimated_runtime_gb?: number;
  supports_vision?: boolean;
  vision_verification_status?: string;
  language_support?: string;
  limitations?: string;
  license_provenance_status?: string;
  commercial_use_allowed?: boolean;
  installed_digest?: string | null;
  is_installed: boolean;
  installed_size_gb?: number | null;
  measured_tokens_per_second?: number | null;
  benchmarked_at?: string | null;
}

export interface HardwareSetupStatusResponse {
  catalog_version: string;
  catalog_source: string;
  host: {
    os_version: string;
    cpu_arch: string;
    cpu_name: string;
    cpu_threads: number;
    gpu_name: string;
    gpu_type?: 'dedicated' | 'integrated' | 'unknown';
    vram_dedicated_gb?: number | null;
    shared_gpu_memory_gb?: number | null;
    gpu_acceleration_available?: boolean | null;
    detection_confidence?: 'high' | 'medium' | 'low';
    has_dedicated_gpu: boolean;
    ram_total_gb: number | null;
    ram_available_gb: number | null;
    disk_drive: string;
    disk_free_gb?: number | null;
    disk_total_gb?: number | null;
    hardware_tier: string;
    hardware_tier_label: string;
  };
  ollama_available: boolean;
  ollama_version?: string | null;
  installed_chat_count: number;
  setup_dismissed: boolean;
  needs_first_run_setup: boolean;
  models: SetupCatalogModelItem[];
}

export interface Project {
  id: string;
  name: string;
  description: string;
  status: 'planning' | 'active' | 'paused' | 'completed';
  spec?: ProjectSpecification;
  created_at?: string;
  updated_at?: string;
}

export interface ProjectAdvisorQuestion {
  id: string;
  question: string;
  why_it_matters: string;
  suggested_answers: string[];
}

export interface ProjectAdvisorOption {
  id: string;
  name: string;
  tagline: string;
  stack: string[];
  best_for: string;
  effort: 'Low' | 'Medium' | 'High' | string;
  cost: string;
  pros: string[];
  cons: string[];
}

export interface ProjectAdvisorResponse {
  mode: string;
  model_used: string;
  idea: string;
  answers: Record<string, string>;
  project_summary: string;
  clarifying_questions: ProjectAdvisorQuestion[];
  options: ProjectAdvisorOption[];
  recommendation: {
    winner_option_id: string;
    winner_name: string;
    verdict: string;
    why_better: string;
    when_to_pick_alternatives: string;
  };
  step_by_step_plan: Array<{
    step: number;
    title: string;
    details: string;
  }>;
  follow_up_answer?: string | null;
}

export interface ActivityTimelineItem {
  id: number;
  event_type: string;
  action: string;
  target: string;
  result: string;
  undoable: boolean;
  undo_label: 'Undoable' | "Can't undo" | 'Undone' | 'Expired';
  undo_kind?: string | null;
  undo_ref?: string | null;
  undo_status: 'none' | 'undoable' | 'undone' | 'expired';
  created_at: string;
}

export interface RoutineStepItem {
  action: 'open_app' | 'open_folder' | 'open_url';
  target: string;
  display: string;
}

export interface SavedRoutineItem {
  id: string;
  name: string;
  pattern_key: string;
  time_bucket: string;
  steps: RoutineStepItem[];
  status: 'suggested' | 'approved' | 'dismissed';
  run_count: number;
  last_run_at?: string | null;
  created_at: string;
}

export interface RoutineSuggestionItem {
  pattern_key: string;
  name: string;
  time_bucket: string;
  days_observed: number;
  steps: RoutineStepItem[];
  source: 'activity_timeline';
}

export interface RoutinesResponse {
  routines: SavedRoutineItem[];
  suggestions: RoutineSuggestionItem[];
}

export interface SkillActionItem {
  id: string;
  label: string;
  action: 'open_app' | 'open_folder' | 'open_url';
  target: string;
  display?: string;
}

export interface SkillManifest {
  schema_version: number;
  name: string;
  display_name: string;
  version: string;
  description: string;
  author: string;
  permissions: string[];
  actions: SkillActionItem[];
}

export interface InstalledSkillItem {
  id: string;
  skill_name: string;
  version: string;
  schema_version: number;
  display_name: string;
  description: string;
  author: string;
  permissions: string[];
  actions: SkillActionItem[];
  enabled: boolean;
  trust_level: string;
  installed_at: string;
  updated_at: string;
}

export interface SkillsListResponse {
  skills: InstalledSkillItem[];
  templates: SkillManifest[];
  schema_version: number;
  arbitrary_code_plugins_allowed: boolean;
  sandbox_notice: string;
}

export interface RemoteDeviceItem {
  id: string;
  device_name: string;
  token_prefix: string;
  revoked: boolean;
  last_seen_at?: string | null;
  created_at: string;
}

export interface RemoteApprovalItem {
  id: string;
  action_kind: string;
  title: string;
  detail: string;
  status: 'pending' | 'approved' | 'denied';
  requested_by: string;
  resolved_by?: string | null;
  created_at: string;
}

export interface RemoteAuditItem {
  id: number;
  device_id?: string | null;
  client_ip: string;
  endpoint: string;
  outcome: string;
  detail: string;
  created_at: string;
}

export interface RemoteAccessStatusResponse {
  enabled: boolean;
  warning: string;
  tailscale_ip: string;
  detected_tailscale_ips: string[];
  browser_profile_path: string;
  browser_profile_note: string;
  session_unlocked: boolean;
  session_lock_warning?: string | null;
  sqlcipher: {
    sqlcipher_driver_installed: boolean;
    encrypted_backup_available: boolean;
    note: string;
  };
  devices: RemoteDeviceItem[];
  approvals: RemoteApprovalItem[];
  audit_logs: RemoteAuditItem[];
}

export interface EnabledFolderItem {
  id: string;
  folder_key: string;
  display_name: string;
  folder_path: string;
  is_preset: boolean;
  enabled: boolean;
  content_index_enabled: boolean;
  indexed_files_count?: number;
  exists_on_disk?: boolean;
  last_indexed_at?: string | null;
}

export interface FileSearchResult {
  folder_id: string;
  folder_name: string;
  filename: string;
  relative_path: string;
  full_path: string;
  extension: string;
  size_bytes: number;
  size_kb: number;
  modified_at: string;
  matched_via: string;
  snippet?: string | null;
}

export interface FileSearchResponse {
  results: FileSearchResult[];
  total_found: number;
  searched_folders: number;
  content_fts_used: boolean;
}

export interface OrganizeMoveItem {
  filename: string;
  category: string;
  source_path: string;
  dest_path: string;
  file_size: number;
  file_mtime: number;
}

export interface OrganizePreviewResponse {
  has_changes: boolean;
  plan_id: string | null;
  batch_label?: string;
  folder_key: string;
  folder_display: string;
  total_files?: number;
  moves: OrganizeMoveItem[];
  skipped: Array<{ file: string; reason: string }>;
  reply: string;
}

export interface Level2PlanStep {
  action: 'open_app' | 'open_folder' | 'open_url';
  target: string;
  display: string;
  editable_query?: string;
  search_engine?: 'google' | 'youtube' | 'youtube_play' | 'url';
}

export interface Level2ActionLog {
  id: number;
  action: 'open_app' | 'open_folder' | 'open_url' | 'rejected';
  target: string;
  result: string;
  created_at: string;
}

export interface CustomAllowlistApp {
  id: string;
  app_key: string;
  display_name: string;
  executable_path: string;
  aliases: string[];
  added_by?: string;
  created_at?: string;
}

export interface FreeToolDefinition {
  id: string;
  name: string;
  requires_key: boolean;
  key_slot?: string;
  category: string;
}

export interface FreeApiKeySlotStatus {
  slot: string;
  label: string;
  hint: string;
  configured: boolean;
  masked?: string | null;
}

export interface FreeToolsCatalogResponse {
  tools: FreeToolDefinition[];
  key_slots: FreeApiKeySlotStatus[];
}

export interface SelfQueryResponse {
  handled: boolean;
  intent: string;
  stage?: string;
  reply?: string;
  data?: Record<string, any>;
}

export interface AIRouteDecision {
  selected_model: string;
  display_name: string;
  route_category: string;
  reason: string;
  admitted: boolean;
  admission_note?: string | null;
  fallback_triggered?: boolean;
  fallback_reason_type?: 'cpu' | 'ram' | 'both' | 'resource' | null;
  fallback_notification?: string | null;
  notifications_muted?: boolean;
  requires_confirmation: boolean;
  is_task_override?: boolean;
  capabilities?: string[];
  hardware_tier?: string;
  permissions_used: string[];
}

export interface Level2Suggestion {
  action: 'open_app' | 'open_folder';
  target: string;
  display: string;
}

export interface Level2RouteResponse {
  handled: boolean;
  executed?: boolean;
  mode:
    | 'chat'
    | 'executed'
    | 'plan_pending'
    | 'needs_confirmation'
    | 'unsupported_app'
    | 'blocked_level3'
    | 'rejected'
    | 'failed'
    | 'denied';
  action?: string;
  target?: string;
  reply?: string;
  plan_id?: string;
  steps?: Level2PlanStep[];
  suggestion?: Level2Suggestion;
  log?: Level2ActionLog | null;
  logs?: Level2ActionLog[];
}

export interface DiscoveryQuestion {
  id: string;
  text: string;
  type: 'choice' | 'multiselect' | 'text' | 'skip';
  options?: string[];
  allow_custom?: boolean;
  allow_not_sure?: boolean;
  category: string;
}

export interface DiscoverySession {
  session_id: string;
  title: string;
  initial_prompt: string;
  flow_type: string;
  total_questions_estimated: number;
  current_question?: DiscoveryQuestion;
  status: 'in_progress' | 'completed';
}

export interface ConfirmedDecision {
  question: string;
  decision: any;
  type: string;
}

export interface ProjectSpecification {
  title: string;
  initial_goal: string;
  confirmed_decisions: ConfirmedDecision[];
  assumptions: ConfirmedDecision[];
  recommended_architecture: {
    frontend: string;
    backend: string;
    database: string;
    state_management: string;
  };
  status: 'pending_user_approval' | 'approved';
  next_steps: string[];
}

export interface MemoryItem {
  id: string;
  category:
    | 'personal_preference'
    | 'project_decision'
    | 'conversation_context'
    | 'confirmed_decision'
    | 'technical_doc'
    | 'task_history';
  project_id?: string;
  key: string;
  content: string;
  source: string;
  confidence: number;
  is_active: number;
  created_at?: string;
  updated_at?: string;
  matched_via?: string;
  score?: number;
  decision_reason?: string;
}

export interface MemorySearchResponse {
  results: MemoryItem[];
  retrieval_mode: string;
  semantic_active: boolean;
  decision_reason: string;
}

export interface MemoryCandidateSuggestion {
  category: MemoryItem['category'];
  key: string;
  content: string;
}

export interface WorkspaceSymbolItem {
  symbol: string;
  kind: 'function' | 'class' | 'symbol';
  path: string;
  line: number;
}

export interface ClipboardExplainResponse {
  error_type: string;
  headline: string;
  locations: { path: string; line: number; snippet: string }[];
  suggestions: string[];
  scrubbed_text: string;
  ai_explanation?: string | null;
  read_only: boolean;
}

export interface WorkspaceIntelligenceResponse {
  root_path: string;
  folder_name: string;
  file_count: number;
  truncated: boolean;
  detected_stack: string[];
  extension_counts: Record<string, number>;
  readme_preview: string;
  query: string;
  matches: { path: string; line: number; snippet: string }[];
  symbols?: WorkspaceSymbolItem[];
  read_only: boolean;
}

export interface Level2PlanStep {
  action: 'open_app' | 'open_folder' | 'open_url';
  target: string;
  display: string;
  editable_query?: string;
  search_engine?: 'google' | 'youtube' | 'youtube_play' | 'url';
}

export interface Level2ActionLog {
  id: number;
  action: 'open_app' | 'open_folder' | 'open_url' | 'rejected';
  target: string;
  result: string;
  created_at: string;
}

export interface CustomAllowlistApp {
  id: string;
  app_key: string;
  display_name: string;
  executable_path: string;
  aliases: string[];
  added_by?: string;
  created_at?: string;
}

export interface FreeToolDefinition {
  id: string;
  name: string;
  requires_key: boolean;
  key_slot?: string;
  category: string;
}

export interface FreeApiKeySlotStatus {
  slot: string;
  label: string;
  hint: string;
  configured: boolean;
  masked?: string | null;
}

export interface FreeToolsCatalogResponse {
  tools: FreeToolDefinition[];
  key_slots: FreeApiKeySlotStatus[];
}

export interface SelfQueryResponse {
  handled: boolean;
  intent: string;
  stage?: string;
  reply?: string;
  data?: Record<string, any>;
}

export interface AIRouteDecision {
  selected_model: string;
  display_name: string;
  route_category: string;
  reason: string;
  admitted: boolean;
  admission_note?: string | null;
  fallback_triggered?: boolean;
  fallback_reason_type?: 'cpu' | 'ram' | 'both' | 'resource' | null;
  fallback_notification?: string | null;
  notifications_muted?: boolean;
  requires_confirmation: boolean;
  is_task_override?: boolean;
  capabilities?: string[];
  hardware_tier?: string;
  permissions_used: string[];
}

export interface Level2Suggestion {
  action: 'open_app' | 'open_folder';
  target: string;
  display: string;
}

export interface Level2RouteResponse {
  handled: boolean;
  executed?: boolean;
  mode:
    | 'chat'
    | 'executed'
    | 'plan_pending'
    | 'needs_confirmation'
    | 'unsupported_app'
    | 'blocked_level3'
    | 'rejected'
    | 'failed'
    | 'denied';
  action?: string;
  target?: string;
  reply?: string;
  plan_id?: string;
  steps?: Level2PlanStep[];
  suggestion?: Level2Suggestion;
  log?: Level2ActionLog | null;
  logs?: Level2ActionLog[];
}

export interface ConversationSummary {
  id: string;
  title: string;
  project_id?: string | null;
  model_name?: string | null;
  archived: number;
  active_branch_id?: string;
  created_at: string;
  updated_at: string;
  message_count?: number;
}

export interface ConversationBranch {
  id: string;
  conversation_id: string;
  parent_branch_id?: string | null;
  fork_point_message_id?: number | null;
  edit_root_message_id?: number | null;
  label: string;
  revision_index: number;
  created_at?: string;
}

export interface ScreenContextMetadata {
  capture_id?: string;
  generation_seq?: number;
  capture_mode?: string;
  source_label?: string;
  captured_at?: number;
  normalized_dimensions?: string;
  model?: string;
}

export interface ScreenContextHandoff {
  captureId: string | null;
  generationSeq: number | null;
  mode: 'display' | 'window' | 'region' | null;
  sourceLabel: string;
  width: number | null;
  height: number | null;
  scaleFactor?: number;
  confirmed: boolean;
  capturedAt: number;
  retentionMode?: CaptureRetentionMode | null;
  expiresAt?: number | null;
  stale?: boolean;
  warningText?: string | null;
  promptSummary?: string | null;
  answerSummary?: string | null;
}

export interface ConversationMessage {
  id: number | string;
  conversation_id?: string;
  role: 'user' | 'assistant' | 'system';
  content: string;
  model_name?: string | null;
  provider?: string | null;
  tokens_per_second?: number | null;
  eval_count?: number | null;
  branch_id?: string;
  parent_message_id?: number | null;
  revision_number?: number;
  edited_from_message_id?: number | null;
  superseded_by_branch_id?: string | null;
  is_active?: boolean;
  status?: 'completed' | 'failed' | 'cancelled' | 'generating' | 'outdated' | 'superseded' | 'deleted';
  context_meta?: ScreenContextMetadata | null;
  created_at?: string;
  updated_at?: string | null;
  isMock?: boolean;
  wasCancelled?: boolean;
}

export interface ConversationDetail extends ConversationSummary {
  active_branch_id: string;
  branches?: ConversationBranch[];
  outdated_count?: number;
  messages: ConversationMessage[];
}

export interface ConversationSearchHit {
  conversation_id: string;
  title: string;
  model_name?: string | null;
  updated_at: string;
  snippet: string;
  match_source: 'fts5' | 'title';
}

export interface BackgroundTaskState {
  active: boolean;
  title?: string;
  detail?: string;
  progress?: number;
  status?: 'idle' | 'running' | 'done' | 'error';
}

export interface NoteItem {
  id: string;
  kind: 'note' | 'todo' | 'reminder';
  title: string;
  content: string;
  is_done: number;
  remind_at?: string | null;
  notified_at?: string | null;
  created_at?: string;
  updated_at?: string;
}

export interface Level2PlanStep {
  action: 'open_app' | 'open_folder' | 'open_url';
  target: string;
  display: string;
  editable_query?: string;
  search_engine?: 'google' | 'youtube' | 'youtube_play' | 'url';
}

export interface Level2ActionLog {
  id: number;
  action: 'open_app' | 'open_folder' | 'open_url' | 'rejected';
  target: string;
  result: string;
  created_at: string;
}

export interface CustomAllowlistApp {
  id: string;
  app_key: string;
  display_name: string;
  executable_path: string;
  aliases: string[];
  added_by?: string;
  created_at?: string;
}

export interface FreeToolDefinition {
  id: string;
  name: string;
  requires_key: boolean;
  key_slot?: string;
  category: string;
}

export interface FreeApiKeySlotStatus {
  slot: string;
  label: string;
  hint: string;
  configured: boolean;
  masked?: string | null;
}

export interface FreeToolsCatalogResponse {
  tools: FreeToolDefinition[];
  key_slots: FreeApiKeySlotStatus[];
}

export interface SelfQueryResponse {
  handled: boolean;
  intent: string;
  stage?: string;
  reply?: string;
  data?: Record<string, any>;
}

export interface AIRouteDecision {
  selected_model: string;
  display_name: string;
  route_category: string;
  reason: string;
  admitted: boolean;
  admission_note?: string | null;
  fallback_triggered?: boolean;
  fallback_reason_type?: 'cpu' | 'ram' | 'both' | 'resource' | null;
  fallback_notification?: string | null;
  notifications_muted?: boolean;
  requires_confirmation: boolean;
  is_task_override?: boolean;
  capabilities?: string[];
  hardware_tier?: string;
  permissions_used: string[];
}

export interface Level2Suggestion {
  action: 'open_app' | 'open_folder';
  target: string;
  display: string;
}

export interface Level2RouteResponse {
  handled: boolean;
  executed?: boolean;
  mode:
    | 'chat'
    | 'executed'
    | 'plan_pending'
    | 'needs_confirmation'
    | 'unsupported_app'
    | 'blocked_level3'
    | 'rejected'
    | 'failed'
    | 'denied';
  action?: string;
  target?: string;
  reply?: string;
  plan_id?: string;
  steps?: Level2PlanStep[];
  suggestion?: Level2Suggestion;
  log?: Level2ActionLog | null;
  logs?: Level2ActionLog[];
}

export interface WorkspaceFileEntry {
  path: string;
  size_bytes: number;
}

export interface WorkspaceTreeResponse {
  root_path: string;
  folder_name: string;
  file_count: number;
  truncated: boolean;
  files: WorkspaceFileEntry[];
}

export interface WorkspaceFileReadResponse {
  relative_path: string;
  size_bytes: number;
  truncated: boolean;
  content: string;
}

export interface ResearchSource {
  url: string;
  domain: string;
  title: string;
  excerpt?: string;
  matched_passages?: number;
  fetched_at: string;
  bytes_read?: number;
}

export interface ResearchRequestItem {
  id: string;
  topic: string;
  target_url: string;
  target_domain: string;
  mode: 'legal_research' | 'tech_research';
  permission_status: 'pending' | 'approved' | 'denied' | 'completed' | 'failed';
  approved_at?: string | null;
  summary?: string | null;
  sources: ResearchSource[];
  disclaimer: string;
  created_at?: string;
  updated_at?: string;
}

export interface Level2PlanStep {
  action: 'open_app' | 'open_folder' | 'open_url';
  target: string;
  display: string;
  editable_query?: string;
  search_engine?: 'google' | 'youtube' | 'youtube_play' | 'url';
}

export interface Level2ActionLog {
  id: number;
  action: 'open_app' | 'open_folder' | 'open_url' | 'rejected';
  target: string;
  result: string;
  created_at: string;
}

export interface CustomAllowlistApp {
  id: string;
  app_key: string;
  display_name: string;
  executable_path: string;
  aliases: string[];
  added_by?: string;
  created_at?: string;
}

export interface FreeToolDefinition {
  id: string;
  name: string;
  requires_key: boolean;
  key_slot?: string;
  category: string;
}

export interface FreeApiKeySlotStatus {
  slot: string;
  label: string;
  hint: string;
  configured: boolean;
  masked?: string | null;
}

export interface FreeToolsCatalogResponse {
  tools: FreeToolDefinition[];
  key_slots: FreeApiKeySlotStatus[];
}

export interface SelfQueryResponse {
  handled: boolean;
  intent: string;
  stage?: string;
  reply?: string;
  data?: Record<string, any>;
}

export interface AIRouteDecision {
  selected_model: string;
  display_name: string;
  route_category: string;
  reason: string;
  admitted: boolean;
  admission_note?: string | null;
  fallback_triggered?: boolean;
  fallback_reason_type?: 'cpu' | 'ram' | 'both' | 'resource' | null;
  fallback_notification?: string | null;
  notifications_muted?: boolean;
  requires_confirmation: boolean;
  is_task_override?: boolean;
  capabilities?: string[];
  hardware_tier?: string;
  permissions_used: string[];
}

export interface Level2Suggestion {
  action: 'open_app' | 'open_folder';
  target: string;
  display: string;
}

export interface Level2RouteResponse {
  handled: boolean;
  executed?: boolean;
  mode:
    | 'chat'
    | 'executed'
    | 'plan_pending'
    | 'needs_confirmation'
    | 'unsupported_app'
    | 'blocked_level3'
    | 'rejected'
    | 'failed'
    | 'denied';
  action?: string;
  target?: string;
  reply?: string;
  plan_id?: string;
  steps?: Level2PlanStep[];
  suggestion?: Level2Suggestion;
  log?: Level2ActionLog | null;
  logs?: Level2ActionLog[];
}

export interface FileUndoBatch {
  batch_id: string;
  batch_label: string;
  folder_key: string;
  total_files: number;
  active_files: number;
  undone_files: number;
  created_at: string;
  expires_at: string;
  can_undo: boolean;
}

export interface DesktopWindowInfo {
  hwnd: number;
  pid: number;
  title: string;
  executable_path: string;
  exe_name: string;
}

export interface DesktopControlInfo {
  name: string;
  control_type: string;
  automation_id: string;
  is_enabled: boolean;
  is_password: boolean;
}

export interface DesktopInspectResponse {
  window: DesktopWindowInfo;
  input_source: 'ui_tree';
  untrusted_data: boolean;
  controls_count: number;
  controls: DesktopControlInfo[];
}

export interface ResourceMetrics {
  cpu_percent: number;
  ram_used_gb: number;
  ram_total_gb: number;
  ram_available_gb: number;
  ram_load_percent: number;
  status: 'normal' | 'constrained' | 'critical';
  active_tasks_count: number;
  can_start_heavy_task: boolean;
  hardware_tier?: 'compact' | 'balanced' | 'workstation';
  hardware_tier_label?: string;
  recommended_max_model_gb?: number;
  timestamp: number;
}

export interface ResourceRamBounds {
  min_ram_gb: number;
  max_ram_gb: number;
  detected_total_ram_gb: number | null;
  presets_gb: number[];
}

export interface ResourceCpuBounds {
  min_cpu_percent: number;
  max_cpu_percent: number;
}

export interface ResourceLimits {
  max_cpu_percent: number;
  min_ram_gb: number;
  max_concurrent_tasks: number;
  mute_resource_notifications?: boolean;
  active_workers: string[];
  ram_bounds?: ResourceRamBounds;
  cpu_bounds?: ResourceCpuBounds;
  hard_boundaries?: {
    max_cpu_percent: number;
    min_ram_gb: number;
  };
}

export interface VoiceProfileItem {
  id: string;
  label: string;
  style: 'female' | 'male' | 'child_style' | 'anime_style';
  license: string;
  origin_note: string;
  cloning_allowed: boolean;
}

export interface EmailNotificationItem {
  id: string;
  sender: string;
  subject: string;
  category: 'payment' | 'company' | 'other';
  message_link: string;
  input_source: 'email_untrusted';
  notified: boolean;
  seen: boolean;
  received_at: string;
  created_at?: string;
}

export interface EmailNotifierStatusResponse {
  enabled: boolean;
  provider_preset: string;
  imap_host: string;
  imap_port: number;
  username: string;
  webmail_base_url: string;
  company_domains: string[];
  payment_keywords: string[];
  last_sync_at: string | null;
  last_error: string;
  has_app_password: boolean;
  vault_available: boolean;
  read_only: boolean;
  stores_body: boolean;
  google_policy_note: string;
  provider_presets?: Record<string, { label: string; imap_host: string; imap_port: number; webmail_base_url: string }>;
  unread_count: number;
  notifications: EmailNotificationItem[];
}

export interface VoiceSettings {
  voice_enabled: boolean;
  tts_enabled: boolean;
  speak_main_chat: boolean;
  stt_model: 'tiny' | 'base' | 'base.en' | 'small';
  tts_rate: number;
  preferred_tts: 'auto' | 'kokoro' | 'piper' | 'sapi5';
  voice_profile: string;
  voice_cloning_enabled: boolean;
}

export interface VoiceStatus {
  mode: 'push_to_talk_only';
  passive_listening: boolean;
  voice_enabled: boolean;
  voice_cloning_enabled: boolean;
  is_speaking: boolean;
  is_transcribing: boolean;
  last_stt_ms: number | null;
  last_tts_ms: number | null;
  last_stt_engine: string | null;
  last_tts_engine: string | null;
  limits: {
    max_audio_bytes: number;
    max_text_chars: number;
  };
  engines: {
    stt: {
      ready: boolean;
      active_engine: string | null;
      installed_engines: string[];
      sounddevice_ready?: boolean;
      install_hint?: string | null;
    };
    tts: {
      ready: boolean;
      active_engine: string | null;
      installed_engines: string[];
      install_hint?: string | null;
    };
  };
  profiles?: VoiceProfileItem[];
  settings: VoiceSettings;
}

export interface VoiceTranscribeResponse {
  text: string;
  language: string;
  engine: string;
  model: string;
  stt_ms: number;
  input_source: string;
}

export interface VoiceSpeakResponse {
  started: boolean;
  engine: string | null;
  truncated: boolean;
  chars?: number;
  reason?: string;
}

export interface AIModelCatalogItem {
  name: string;
  display_name: string;
  role: string;
  role_label: string;
  is_chat_allowed: boolean;
  requires_confirmation: boolean;
  min_ram_gb: number;
  is_experimental: boolean;
  warning_message?: string | null;
  capabilities?: string[];
  is_installed: boolean;
  size_gb?: number | null;
  parameter_size?: string;
  is_resident: boolean;
  is_loaded: boolean;
  ownership?: 'nexus_managed' | 'external_unowned' | null;
  is_selected: boolean;
  provider: string;
  is_mock: boolean;
}

export interface AIModelCatalogResponse {
  ollama_available: boolean;
  embedded_available?: boolean;
  selected_model: string;
  nexus_managed_model: string | null;
  is_generating: boolean;
  active_generation_model: string | null;
  models: AIModelCatalogItem[];
}

export interface AIProviderStatus {
  active_provider_id: 'ollama' | 'embedded' | 'mock';
  active_display_name: string;
  mode: 'auto' | 'embedded' | 'ollama' | 'mock';
  ollama_available: boolean;
  embedded_available?: boolean;
  embedded_endpoint?: string;
  is_mock_fallback: boolean;
  is_generating: boolean;
  active_generation_model?: string | null;
  fallback_notice?: string | null;
}

export interface FloatingCompanionBounds {
  x: number;
  y: number;
  width: number;
  height: number;
}

export interface FloatingCompanionState {
  enabled: boolean;
  visible: boolean;
  launchOnStartup: boolean;
  bounds: FloatingCompanionBounds;
  shortcut: string;
  shortcutRegistered: boolean;
  shortcutConflict: boolean;
  shortcutError?: string | null;
}

export interface VisionCapabilityStatus {
  phase: number;
  screenCaptureSupported: boolean;
  continuousCaptureAllowed?: boolean;
  permanentStorageByDefault?: boolean;
  cameraSupported: boolean;
  ollamaCallsAllowed: boolean;
  modelLoadingAllowed: boolean;
  explicitConsentRequired: boolean;
  reason: string;
}

export type CaptureRetentionMode = 'single_turn' | 'session_until_cleared' | 'ttl_5m';

export interface ScreenCapturePreview {
  captureId: string;
  generationSeq?: number;
  mode: 'display' | 'window' | 'region';
  sourceLabel: string;
  width: number;
  height: number;
  scaleFactor: number;
  byteLength: number;
  previewDataUrl: string;
  confirmed: boolean;
  createdAt: number;
  capturedAt?: number;
  retentionMode?: CaptureRetentionMode;
  expiresAt?: number | null;
  staleAfterMs?: number;
  storageNote: string;
}

export interface NexusBridge {
  system: {
    getSessionToken?: () => Promise<string | null>;
    getBackendUrl?: () => Promise<string | null>;
    getHealth: () => Promise<any>;
    getMetrics: () => Promise<any>;
    exitApp: () => void;
    minimizeApp: () => void;
    toggleMaximize?: () => void;
    toggleCompanion: () => void;
    enterMiniMode?: () => void;
    enterMainMode?: () => void;
    setGenerationBusy?: (busy: boolean) => void;
    getProcessMemory?: () => Promise<{ total_working_set_mb: number; renderer_mb: number; total_private_mb: number; process_count: number }>;
    readClipboardText?: () => Promise<string>;
    pickFileAndRead?: () => Promise<{ name?: string; path?: string; content?: string; truncated?: boolean; error?: string } | null>;
    pickFolder?: () => Promise<string | null>;
    pickExecutable?: () => Promise<{ displayName?: string; executablePath?: string; error?: string } | null>;
    openModelsFolder?: () => Promise<string>;
    importGgufModel?: () => Promise<{ fileName?: string; destPath?: string; error?: string } | null>;
  };
  companion: {
    onStateChange: (callback: (state: any) => void) => () => void;
    sendAction: (action: string, payload?: any) => void;
    setExpanded?: (opts: boolean | { expanded: boolean; width?: number; height?: number }) => void;
    moveBy?: (dx: number, dy: number) => void;
    setTheme?: (theme: 'light' | 'dark') => void;
    close?: () => void;
    reportBackgroundTask?: (task: BackgroundTaskState) => void;
    getFloatingState?: () => Promise<FloatingCompanionState>;
    setFloatingEnabled?: (enabled: boolean) => Promise<FloatingCompanionState>;
    toggleFloating?: () => Promise<FloatingCompanionState>;
    showFloating?: () => Promise<FloatingCompanionState>;
    hideFloating?: () => Promise<FloatingCompanionState>;
    moveTo?: (pos: { x?: number; y?: number; dx?: number; dy?: number }) => Promise<FloatingCompanionBounds>;
    setLaunchOnStartup?: (launchOnStartup: boolean) => Promise<FloatingCompanionState>;
    setFloatingShortcut?: (shortcut: string) => Promise<{
      ok: boolean;
      error?: string;
      state: FloatingCompanionState;
    }>;
    getVisionCapabilities?: () => Promise<VisionCapabilityStatus>;
    captureListSources?: () => Promise<{ displays: any[]; windows: any[] }>;
    captureScreen?: (req: { mode: 'display' | 'window'; sourceId: string }) => Promise<{
      ok: boolean;
      capture?: ScreenCapturePreview;
      error?: string;
    }>;
    captureStartRegion?: () => Promise<{
      ok: boolean;
      cancelled?: boolean;
      capture?: ScreenCapturePreview;
      error?: string;
    }>;
    captureConfirm?: (
      captureId: string,
      retentionMode?: CaptureRetentionMode
    ) => Promise<{
      ok: boolean;
      captureId?: string;
      generationSeq?: number;
      confirmed?: boolean;
      retentionMode?: CaptureRetentionMode;
      expiresAt?: number | null;
      error?: string;
    }>;
    captureSetRetention?: (
      captureId: string,
      retentionMode: CaptureRetentionMode
    ) => Promise<{ ok: boolean; meta?: any; error?: string }>;
    captureGetMeta?: () => Promise<{ ok: boolean; meta: any }>;
    captureDiscard?: (captureId?: string) => Promise<{ ok: boolean }>;
    visionListModels?: () => Promise<any>;
    visionAsk?: (req: {
      captureId: string;
      prompt: string;
      requestId: string;
      modelName?: string;
      isExplicitConfirmation?: boolean;
      retentionMode?: CaptureRetentionMode;
      history?: Array<{ role: 'user' | 'assistant'; content: string }>;
    }) => Promise<any>;
    visionStream?: (req: {
      captureId: string;
      prompt: string;
      requestId: string;
      modelName?: string;
      isExplicitConfirmation?: boolean;
      retentionMode?: CaptureRetentionMode;
      history?: Array<{ role: 'user' | 'assistant'; content: string }>;
    }) => Promise<any>;
    onVisionStreamEvent?: (callback: (evt: any) => void) => () => void;
    visionStatus?: (requestId: string, captureId?: string, captureGenerationSeq?: number) => Promise<any>;
    visionCancel?: (requestId: string) => Promise<any>;
    runCommand?: (command: string) => Promise<{
      ok: boolean;
      handled?: boolean;
      mode?: string;
      reply?: string;
      error?: string;
    }>;
    sendContextToChat?: (req?: {
      captureId?: string;
      promptSummary?: string;
      answerSummary?: string;
    }) => Promise<{ ok: boolean; context?: ScreenContextHandoff; error?: string }>;
  };
}

declare global {
  interface Window {
    nexusAPI?: NexusBridge;
  }
}
