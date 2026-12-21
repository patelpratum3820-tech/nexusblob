"""
NEXUS Developer Project Planner, Idea Guide & Option Advisor.
Helps developers think through project ideas, ask clarifying engineering questions,
compare architectural options side-by-side, decide which option is better, and get
a step-by-step build plan. Uses active local AI when available and admitted, with
a deterministic domain-aware fallback so planning always works offline or under load.
"""
import json
import re
from typing import Any, Dict, List, Optional

from app.services.ai.factory import AIProviderFactory
from app.services.ai.registry import DEFAULT_CHAT_MODEL
from app.services.resource_mgr import ResourceManager


def _classify_domain(idea: str) -> str:
    low = idea.lower()
    if any(w in low for w in ("shop", "store", "ecommerce", "e-commerce", "cart", "checkout", "marketplace", "product catalog")):
        return "ecommerce"
    if any(w in low for w in ("mobile", "android", "ios", "react native", "flutter", "apk", "app store")):
        return "mobile"
    if any(w in low for w in ("ai", "llm", "agent", "rag", "chatbot", "voice", "ocr", "automation", "ollama", "ml")):
        return "ai_automation"
    if any(w in low for w in ("desktop", "electron", "tauri", "windows app", "cli", "terminal tool")):
        return "desktop_cli"
    if any(w in low for w in ("saas", "dashboard", "api", "backend", "portal", "crm", "website", "web app", "next")):
        return "web_saas"
    return "general"


def _build_domain_blueprint(
    idea: str,
    answers: Dict[str, str],
    constraints: str,
) -> Dict[str, Any]:
    domain = _classify_domain(idea)
    combined = " ".join([idea, constraints, *answers.values()]).lower()

    prefers_fast_mvp = any(w in combined for w in ("fast", "mvp", "solo", "quick", "weekend", "prototype", "simple", "low budget", "free"))
    prefers_local = any(w in combined for w in ("local", "offline", "private", "sqlite", "desktop", "zero cost", "self-host"))
    prefers_scale = any(w in combined for w in ("scale", "team", "enterprise", "high traffic", "multi-tenant", "microservices", "production"))

    if domain == "ecommerce":
        options = [
            {
                "id": "opt_a",
                "name": "Option A: Managed Storefront (Next.js + Stripe Checkout + Supabase)",
                "tagline": "Fastest reliable custom storefront with zero payment-PCI headache.",
                "stack": ["Next.js (App Router)", "Tailwind CSS", "Supabase (Postgres + Auth)", "Stripe Checkout"],
                "best_for": "Solo devs or small teams shipping a real store in 1–2 weeks.",
                "effort": "Low",
                "cost": "Free tier to start (~$0–$25/mo)",
                "pros": [
                    "Fast time-to-market with built-in auth, DB, and hosted checkout",
                    "PCI compliance offloaded directly to Stripe",
                    "SEO-ready server rendering out of the box",
                ],
                "cons": [
                    "Vendor lock-in to managed Auth/Stripe webhooks",
                    "Complex multi-vendor payouts require Stripe Connect setup",
                ],
            },
            {
                "id": "opt_b",
                "name": "Option B: Full Custom Modular API (React + FastAPI + PostgreSQL)",
                "tagline": "Complete control over custom pricing rules, inventory, and workflows.",
                "stack": ["React + TypeScript", "Python FastAPI", "PostgreSQL + Redis", "Razorpay / Stripe SDK"],
                "best_for": "Developers building custom B2B rules, complex inventory, or deep integrations.",
                "effort": "High",
                "cost": "$15–$50/mo VPS / Cloud DB",
                "pros": [
                    "Zero platform limits — custom discounts, multi-warehouse, analytics",
                    "Clean separation between API and web/mobile clients",
                    "Easier to swap providers or add AI search later",
                ],
                "cons": [
                    "Takes 2x–3x longer before taking your first order",
                    "You maintain auth security, migrations, and hosting",
                ],
            },
            {
                "id": "opt_c",
                "name": "Option C: Headless Commerce Core (MedusaJS / Shopify Headless + React)",
                "tagline": "Pre-built commerce domain logic with a custom frontend.",
                "stack": ["React / Next.js", "MedusaJS or Shopify Storefront API", "PostgreSQL"],
                "best_for": "Stores needing ready-made returns, tax rules, and admin panel immediately.",
                "effort": "Medium",
                "cost": "$0 open-source host or $39+/mo Shopify",
                "pros": [
                    "Orders, refunds, carts, and admin dashboard already solved",
                    "Custom UI without rewriting cart/tax edge cases",
                ],
                "cons": [
                    "Less intuitive customization when bending core commerce models",
                    "Heavier initial setup than Option A",
                ],
            },
        ]
        questions = [
            {
                "id": "q_team_timeline",
                "question": "Who is building this and how fast do you need v1 live?",
                "why_it_matters": "Determines whether pre-built BaaS/checkout beats custom backend code.",
                "suggested_answers": ["Solo dev · Launch MVP in 2 weeks", "Small team · 1–2 months", "Long-term custom platform"],
            },
            {
                "id": "q_catalog",
                "question": "Will multiple vendors sell on it, or only your own inventory?",
                "why_it_matters": "Multi-vendor marketplaces need split payouts & seller dashboards early.",
                "suggested_answers": ["Single brand store", "Multi-vendor marketplace", "Digital downloads / SaaS"],
            },
            {
                "id": "q_region_pay",
                "question": "Which payment flow matters most first?",
                "why_it_matters": "Razorpay/UPI vs Stripe changes webhook & currency architecture.",
                "suggested_answers": ["UPI / Razorpay (India)", "Global Cards (Stripe)", "Cash on Delivery + Cards"],
            },
        ]
    elif domain == "ai_automation":
        options = [
            {
                "id": "opt_a",
                "name": "Option A: Hybrid Local-First Agent (FastAPI + SQLite FTS5 + Small Local Models)",
                "tagline": "Zero API bills, strict privacy, deterministic action routing + local LLM fallback.",
                "stack": ["Python FastAPI", "SQLite + FTS5", "Ollama / llama.cpp", "React UI"],
                "best_for": "Personal assistants, desktop tools, and private document workflows.",
                "effort": "Medium",
                "cost": "$0/month (runs on user hardware)",
                "pros": [
                    "Zero token cost and works offline",
                    "Deterministic rules handle commands reliably before touching LLM",
                    "Full audit log & privacy boundary",
                ],
                "cons": [
                    "Model reasoning quality capped by user RAM/CPU",
                    "Requires hardware-aware admission guards",
                ],
            },
            {
                "id": "opt_b",
                "name": "Option B: Cloud API Agent (FastAPI/Node + Frontier API + Vector DB)",
                "tagline": "Highest reasoning accuracy and minimal local hardware requirement.",
                "stack": ["Next.js / FastAPI", "Gemini / Claude / OpenAI API", "Postgres + pgvector"],
                "best_for": "Web SaaS products where users pay per workspace and expect top reasoning.",
                "effort": "Low",
                "cost": "Pay-per-token API cost + Cloud hosting",
                "pros": [
                    "Strongest tool-calling & long-context reasoning out of the box",
                    "Runs smoothly on any lightweight browser client",
                ],
                "cons": [
                    "Ongoing API costs & internet dependency",
                    "User data leaves the device",
                ],
            },
            {
                "id": "opt_c",
                "name": "Option C: Workflow Orchestrator + Human-in-the-Loop (Worker Queue + Approval Gate)",
                "tagline": "Structured task pipelines with explicit Preview/Approve/Undo before side effects.",
                "stack": ["Python Workers", "SQLite / Postgres Queue", "Deterministic Schema Validator"],
                "best_for": "Automation apps touching files, emails, or external APIs safely.",
                "effort": "Medium",
                "cost": "Low ($0 local or small worker VPS)",
                "pros": [
                    "Prevents prompt injection and silent destructive actions",
                    "Every multi-step action is inspectable and reversible",
                ],
                "cons": [
                    "Slightly more UX work for preview & approval cards",
                ],
            },
        ]
        questions = [
            {
                "id": "q_privacy",
                "question": "Does the AI data need to stay 100% offline on the user's machine?",
                "why_it_matters": "Decides local small models vs cloud frontier APIs.",
                "suggested_answers": ["100% offline & local", "Hybrid (local default + optional API)", "Cloud APIs are fine"],
            },
            {
                "id": "q_actions",
                "question": "Will the AI only answer text, or execute real OS/web actions?",
                "why_it_matters": "Real actions require allowlists, approval cards, and undo logs.",
                "suggested_answers": ["Read-only chat & search", "Safe guided actions with approval", "Full automated pipeline"],
            },
            {
                "id": "q_hardware",
                "question": "What target PC/device spec will most users run on?",
                "why_it_matters": "16 GB laptops favor 1B–3B quantized models + deterministic routers.",
                "suggested_answers": ["Standard 8–16 GB laptop", "High-end GPU / 32+ GB PC", "Browser / Cloud thin client"],
            },
        ]
    elif domain == "mobile":
        options = [
            {
                "id": "opt_a",
                "name": "Option A: React Native (Expo) + Lightweight REST Backend",
                "tagline": "Single TypeScript codebase shipping fast to both Android and iOS.",
                "stack": ["Expo / React Native", "TypeScript", "FastAPI or Supabase"],
                "best_for": "Fast cross-platform MVP sharing web React skills.",
                "effort": "Low",
                "cost": "$0 dev (Play/App Store fees only)",
                "pros": [
                    "OTA updates & unified JS/TS ecosystem",
                    "Huge library ecosystem for auth, camera, notifications",
                ],
                "cons": [
                    "Heavy native background OS hooks still need custom modules",
                ],
            },
            {
                "id": "opt_b",
                "name": "Option B: Flutter + Firebase / Postgres API",
                "tagline": "Consistent 60fps custom UI across Android, iOS, and desktop.",
                "stack": ["Flutter (Dart)", "FastAPI / Supabase", "SQLite local cache"],
                "best_for": "Animation-rich UI where pixel consistency matters.",
                "effort": "Medium",
                "cost": "Free / Low cloud tier",
                "pros": [
                    "Smooth custom rendering engine with predictable UI",
                    "Strong offline SQLite support",
                ],
                "cons": [
                    "Separate Dart codebase from React web frontends",
                ],
            },
            {
                "id": "opt_c",
                "name": "Option C: Progressive Web App (PWA) First",
                "tagline": "Skip app store review delays and validate with real users via URL.",
                "stack": ["React + Vite", "Service Worker", "FastAPI / Supabase"],
                "best_for": "Validating product-market fit before investing in native store builds.",
                "effort": "Low",
                "cost": "$0–$5/mo",
                "pros": [
                    "Instant updates, one codebase for desktop & mobile",
                    "Zero app store rejection friction",
                ],
                "cons": [
                    "Limited iOS background push & hardware API access",
                ],
            },
        ]
        questions = [
            {
                "id": "q_stores",
                "question": "Do you actually need Google Play / App Store install on day one?",
                "why_it_matters": "If not, PWA ships 2x faster for validation.",
                "suggested_answers": ["Yes, native Android/iOS required", "Android first, iOS later", "Web / PWA is fine for MVP"],
            },
            {
                "id": "q_offline",
                "question": "Must the app work without internet connection?",
                "why_it_matters": "Offline-first needs local SQLite sync conflict rules.",
                "suggested_answers": ["Online-first", "Offline-capable local cache", "Local-only"],
            },
            {
                "id": "q_skills",
                "question": "Which language are you fastest in today?",
                "why_it_matters": "Developer velocity beats theoretical benchmark differences.",
                "suggested_answers": ["TypeScript / React", "Python + minimal UI", "Flutter / Dart or Kotlin"],
            },
        ]
    else:
        # web_saas, desktop_cli, general
        options = [
            {
                "id": "opt_a",
                "name": "Option A: Rapid Full-Stack Monolith (React/Next + FastAPI/Node + Postgres)",
                "tagline": "Clean modular monolith — fastest path from idea to production without distributed overhead.",
                "stack": ["React + TypeScript", "Python FastAPI", "PostgreSQL (or SQLite dev)", "Tailwind CSS"],
                "best_for": "Most web apps, SaaS tools, and developer dashboards.",
                "effort": "Low",
                "cost": "$0–$10/mo starter",
                "pros": [
                    "Easy to understand, test, debug, and deploy as one clean service",
                    "Type-safe contracts and simple migrations",
                    "Easy to split heavy workers out later if traffic grows",
                ],
                "cons": [
                    "Needs discipline to keep service modules cleanly separated",
                ],
            },
            {
                "id": "opt_b",
                "name": "Option B: BaaS-Accelerated Stack (React + Supabase Auth/DB + Edge Functions)",
                "tagline": "Skip writing boilerplate auth, CRUD, and file storage from scratch.",
                "stack": ["React / Next.js", "Supabase (Postgres + RLS + Auth)", "Vercel / Cloudflare"],
                "best_for": "Solo founders optimizing for speed to first 100 users.",
                "effort": "Low",
                "cost": "Generous free tier",
                "pros": [
                    "Auth, Row-Level Security, and Realtime included immediately",
                    "Minimal backend ops or server patching",
                ],
                "cons": [
                    "Complex Python/AI workloads still require a separate backend service",
                ],
            },
            {
                "id": "opt_c",
                "name": "Option C: Local-First Desktop / Self-Hosted Workspace (SQLite + Local API)",
                "tagline": "Zero cloud latency, private local storage, full OS integration.",
                "stack": ["Electron / Web UI", "FastAPI", "SQLite + FTS5"],
                "best_for": "Developer tools, private notebooks, and hardware-local workflows.",
                "effort": "Medium",
                "cost": "$0 hosting cost",
                "pros": [
                    "Instant local reads/writes and full user privacy",
                    "Zero ongoing cloud server bills",
                ],
                "cons": [
                    "Cross-device sync requires an explicit opt-in sync layer later",
                ],
            },
        ]
        questions = [
            {
                "id": "q_goal",
                "question": "What is your #1 priority for version 1?",
                "why_it_matters": "Speed vs full control vs privacy directly picks the winner.",
                "suggested_answers": ["Ship MVP as fast as possible", "Clean scalable architecture", "100% local privacy & zero hosting cost"],
            },
            {
                "id": "q_users",
                "question": "Who will use this in the first 3 months?",
                "why_it_matters": "Personal/internal tools don't need multi-tenant billing or complex SaaS auth yet.",
                "suggested_answers": ["Just me / local team", "Public web users (100–5k)", "B2B paying organizations"],
            },
            {
                "id": "q_data",
                "question": "What kind of data & heavy processing does it handle?",
                "why_it_matters": "AI, files, or background jobs favor a dedicated FastAPI service.",
                "suggested_answers": ["Simple CRUD forms & dashboards", "Heavy Python / AI / file workflows", "Real-time collaboration / streaming"],
            },
        ]

    # Pick winner dynamically based on answers + constraints
    if prefers_local and any(opt["id"] == "opt_c" for opt in options):
        winner = next((o for o in options if o["id"] == "opt_c"), options[0])
        runner_up = options[0]
        why_better = (
            f"{winner['name']} wins because your goal/answers prioritize privacy, local control, or zero cloud cost. "
            "SQLite + a local API avoids recurring server bills and keeps user data on-device."
        )
    elif prefers_scale and any(opt["id"] == "opt_b" for opt in options) and domain == "ecommerce":
        winner = options[1]
        runner_up = options[0]
        why_better = (
            f"{winner['name']} wins for custom business rules and multi-team scaling because a modular FastAPI + Postgres "
            "backend avoids hitting managed storefront limits later."
        )
    elif prefers_fast_mvp:
        winner = options[0]
        runner_up = options[1]
        why_better = (
            f"{winner['name']} is better right now because it gives the shortest, safest path to a working v1 without "
            "over-engineering infrastructure before users validate the idea."
        )
    else:
        winner = options[0]
        runner_up = options[1]
        why_better = (
            f"{winner['name']} offers the best balance of build speed, clean code structure, and low maintenance overhead "
            "while leaving clean upgrade paths as your requirements grow."
        )

    plan_steps = [
        {
            "step": 1,
            "title": "Lock Scope & Data Schema First",
            "details": "Write down the 3 core user flows and define the core tables/models before building screens.",
        },
        {
            "step": 2,
            "title": "Build Vertical Thin Slice (UI -> API -> DB)",
            "details": f"Implement one end-to-end working flow using {winner['stack'][0]} + {winner['stack'][1]} and test it early.",
        },
        {
            "step": 3,
            "title": "Add Guardrails, Auth & Error States",
            "details": "Validate inputs at the API boundary, add loading/error recovery UI, and write core automated tests.",
        },
        {
            "step": 4,
            "title": "Ship MVP & Measure Before Optimizing",
            "details": "Deploy/run locally with real tasks first; only introduce caching, queues, or microservices if real metrics prove you need them.",
        },
    ]

    return {
        "domain": domain,
        "project_summary": f"Engineering plan & architecture comparison for: {idea.strip()}",
        "clarifying_questions": questions,
        "options": options,
        "recommendation": {
            "winner_option_id": winner["id"],
            "winner_name": winner["name"],
            "verdict": f"Recommended: {winner['name']}",
            "why_better": why_better,
            "when_to_pick_alternatives": (
                f"Pick {runner_up['name']} instead if {runner_up['best_for'].lower()}"
            ),
        },
        "step_by_step_plan": plan_steps,
    }


def _answer_followup_deterministically(
    question: str,
    blueprint: Dict[str, Any],
    answers: Dict[str, str],
) -> str:
    q = (question or "").strip()
    if not q:
        return ""

    low = q.lower()
    opts = blueprint["options"]
    opt_a, opt_b, opt_c = opts[0], opts[1], opts[2]
    rec = blueprint["recommendation"]

    if any(w in low for w in ("which", "better", "best", "choose", "compare", "vs", "recommend", "winner")):
        return (
            f"For your current goal, **{rec['winner_name']}** is the better choice.\n\n"
            f"Why it wins: {rec['why_better']}\n"
            f"Compare against alternatives:\n"
            f"- {opt_a['name']}: Effort {opt_a['effort']}, Cost {opt_a['cost']} — {opt_a['best_for']}\n"
            f"- {opt_b['name']}: Effort {opt_b['effort']}, Cost {opt_b['cost']} — {opt_b['best_for']}\n"
            f"- {opt_c['name']}: Effort {opt_c['effort']}, Cost {opt_c['cost']} — {opt_c['best_for']}"
        )

    if any(w in low for w in ("cost", "cheap", "free", "budget", "money", "price")):
        return (
            "Budget comparison:\n"
            f"- Lowest cost: {opt_a['name']} ({opt_a['cost']}) or {opt_c['name']} ({opt_c['cost']}).\n"
            f"- Higher cost if managed/cloud heavy: {opt_b['name']} ({opt_b['cost']}).\n"
            "Recommendation: Start on free tiers / local SQLite until real traffic justifies paid hosting."
        )

    if any(w in low for w in ("start", "step", "first", "how", "begin")):
        steps_txt = "\n".join(f"{s['step']}. {s['title']}: {s['details']}" for s in blueprint["step_by_step_plan"])
        return f"Start with {rec['winner_name']}:\n{steps_txt}"

    answer_ctx = f" Taking your answers ({', '.join(answers.values())}) into account," if answers else ""
    return (
        f"Regarding \"{q}\":{answer_ctx} **{rec['winner_name']}** stays the strongest option because "
        f"{rec['why_better']} {rec['when_to_pick_alternatives']}"
    )


def _extract_json_object(raw_text: str) -> Optional[Dict[str, Any]]:
    text = (raw_text or "").strip()
    if not text:
        return None
    fenced = re.search(r"```(?:json)?\s*(\{.*?\})\s*```", text, re.DOTALL)
    candidate = fenced.group(1) if fenced else text
    start = candidate.find("{")
    end = candidate.rfind("}")
    if start == -1 or end == -1 or end <= start:
        return None
    try:
        parsed = json.loads(candidate[start : end + 1])
        return parsed if isinstance(parsed, dict) else None
    except Exception:
        return None


async def generate_project_advice(
    idea: str,
    answers: Optional[Dict[str, str]] = None,
    follow_up_question: Optional[str] = None,
    constraints: Optional[str] = None,
    model_name: Optional[str] = None,
    use_ai: bool = True,
) -> Dict[str, Any]:
    clean_idea = (idea or "").strip()
    if not clean_idea:
        raise ValueError("Please describe your project idea or technical question.")

    clean_answers = {str(k): str(v).strip() for k, v in (answers or {}).items() if str(v).strip()}
    clean_constraints = (constraints or "").strip()
    clean_followup = (follow_up_question or "").strip()

    blueprint = _build_domain_blueprint(clean_idea, clean_answers, clean_constraints)
    follow_up_answer = _answer_followup_deterministically(clean_followup, blueprint, clean_answers)

    mode = "structured_architect"
    model_used = "nexus-architect"

    if use_ai:
        factory = AIProviderFactory.get_instance()
        rm = ResourceManager.get_instance()
        admitted, _ = rm.check_inference_admission(min_ram_override_gb=2.0)
        if admitted and not factory.coordinator.is_locked:
            try:
                provider = await factory.get_active_provider()
                if getattr(provider, "provider_id", "mock") != "mock":
                    target_model = (model_name or "").strip() or DEFAULT_CHAT_MODEL
                    prompt = (
                        "You are NEXUS Senior Software Architect helping a developer decide options.\n"
                        f"Project idea: {clean_idea}\n"
                        f"Constraints: {clean_constraints or 'None specified'}\n"
                        f"Developer answers: {json.dumps(clean_answers)}\n"
                        f"Follow-up question: {clean_followup or 'Which option is better and why?'}\n\n"
                        "Return ONLY valid JSON with keys:\n"
                        '{"verdict": string, "why_better": string, "follow_up_answer": string, '
                        '"extra_idea": string}'
                    )
                    res = await provider.generate_response(
                        messages=[{"role": "user", "content": prompt}],
                        model=target_model,
                        temperature=0.25,
                        max_tokens=320,
                    )
                    parsed = _extract_json_object(res.get("response", ""))
                    if parsed:
                        if isinstance(parsed.get("verdict"), str) and parsed["verdict"].strip():
                            blueprint["recommendation"]["verdict"] = parsed["verdict"].strip()
                        if isinstance(parsed.get("why_better"), str) and parsed["why_better"].strip():
                            blueprint["recommendation"]["why_better"] = parsed["why_better"].strip()
                        if clean_followup and isinstance(parsed.get("follow_up_answer"), str) and parsed["follow_up_answer"].strip():
                            follow_up_answer = parsed["follow_up_answer"].strip()
                        if isinstance(parsed.get("extra_idea"), str) and parsed["extra_idea"].strip():
                            blueprint["project_summary"] = f"{blueprint['project_summary']} · Tip: {parsed['extra_idea'].strip()}"
                        mode = "ai_assisted"
                        model_used = target_model
            except Exception:
                # Never break Project Planner if local LLM returns invalid JSON or times out
                pass

    return {
        "mode": mode,
        "model_used": model_used,
        "idea": clean_idea,
        "answers": clean_answers,
        "project_summary": blueprint["project_summary"],
        "clarifying_questions": blueprint["clarifying_questions"],
        "options": blueprint["options"],
        "recommendation": blueprint["recommendation"],
        "step_by_step_plan": blueprint["step_by_step_plan"],
        "follow_up_answer": follow_up_answer or None,
    }
