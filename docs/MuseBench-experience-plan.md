# MuseBench experience plan

Open [the local review](MuseBench-review.html) and choose a section on the left. Each screen uses the same fictional Harbor project. Use Comment, click a location in the main panel and save a note. Export JSON under Notes before moving the file. Local browser storage can be unavailable. The review never invokes a provider, signs in, writes to a project or accesses audio.

## What works today

The Rust build already supports dictation, model review and child session controls. This branch adds a live audio cost estimate, model family suggestions in both catalogs and a desk layout alongside the existing child list. The native office and the HTML review share an eight-person sprite sheet and a waterfront floor. Each department fills two rows of four, then opens another floor. Use Move to in the office to group agents for the live session. The List view opens available chat history through View chat. Key movement illustrates running status. It does not record keyboard input. Numbered seats show the live session selection. The preview uses fictional characters and sample work snapshots. Only expose each native action when its underlying provider actually supports it.

### Native implementation checkpoint

The Windows toolbar includes minimize, maximize or restore, and close. Drag the empty toolbar or chat heading to move the window. The Muse AI product switch opens the embedded bot. New chat opens the local composer. Expand Workspace to reach Studio, Work, Finance, Spaces, Sites and Plugins.

| Area | Available in this branch | Remaining work |
| --- | --- | --- |
| Voice and usage | Headset setup, opt-in transcript, last spoken request to a reviewed draft, connection and audio metering, profile spending cap and reservations for calls and both dictation modes | Device and paid-call verification, live delegated work with spoken status, combined budgets for non-voice APIs |
| Models and agents | Per-task family and effort suggestions, catalog filters, eight seats per floor, zoom, keyboard selection, bounded child status history, reported usage, sequential workflow starters and aggregate limits | Verified payer, modality and spend-aware routing, rich file snapshots, provider-dependent controls, dependency scheduling and recovery |
| Studio | Image job review, template composition, manual grid cutout to transparent PNG, up to twelve storyboard shots, silent local MP4 export, clipboard OBJ wireframe inspection and export | Semantic masks and tracking, generated moving footage, clip editing, materials and textures, live Code generation and job reconciliation across modes |
| Research | Scoped research prompt, source link review, Word-compatible RTF export, timeline branching and reply comparison, saved compaction metadata, reusable project prompts | Independent retrieval, claim verification and citation history, PDF and Work or Spaces handoff, generated compaction summaries |
| Connections | Project Code diagnostics, limited local JSON Schema validation, per-schedule permission preview and stop control | Cloud identity, provisioning, isolated execution and a global scheduler stop |

**Voice setup** — Choose a lifetime cap under Settings → Voice. It starts at $0. Each operation reserves its maximum before submission. A crash may leave the reservation counted toward the cap. The estimate applies to this local profile only. The provider account can have other charges.

**Studio inputs** — Paste a PNG, JPEG or WebP for manual selection. Use Add cells and Erase cells to refine the mask. Video renders a silent slideshow from the bundled gallery. For 3D, paste geometry-only OBJ text and use the orbit controls. The viewer rejects unsupported external references.

The sections below describe the target experience. A prepared draft still requires review and submission. Local fixtures cannot establish provider availability, billing accuracy or live agent behavior.

## 1 • Composer and billing

- Settings → Voice → Configure Muse Voice keeps the dedicated key. The microphone or Alt+V continues to dictate into a draft. The waveform opens a separate call setup. Keep text, attachments and pending actions intact when switching. Offer a voice, language, output device, headset test, transcript retention setting, per-call limit and idle timeout. Show the payer and maximum estimated call cost before Connect.
- Use [Muse Realtime Voice](https://dev.meta.ai/docs/muse-realtime-voice) for spoken replies. Add a separate Windows duplex audio worker with bounded queues, echo cancellation or headphones, interruption handling and output flushing. State transitions cover connecting, listening, responding, muted, reconnect required and ended. Mute stops capture. End closes the socket. Disconnect on idle, cap, profile change or device loss. Never reconnect automatically. Retain only an explicitly saved transcript.
- Client-side delegation binds each request to the selected project, session and turn. Let the user hear status while work continues. Present edits, paid tools and destructive operations for normal on-screen approval. Discard late events. Do not interpret audio as approval. Pause or end a call before switching targets.
- Usage opens five-hour and weekly windows from the validated CLI usage command. Show timestamps, resets, unavailable data and stale reads. Keep subscription use, local voice estimates and other API costs separate. Meter dictation by audio and calls by connected time including silence. Use [published rates](https://dev.meta.ai/docs/pricing-rate-limits), version rate data and label estimates. Transactionally reserve a maximum before starting paid work. Warn at 80% and refuse new work at the cap. Only display provider balances or project charges if reported.
- Test with simulated audio, remote disconnects, cap crossings, stale approvals and a fake clock. Real device quality and paid responses require separate verification.

## 2 • Models, agents and workflows

- Open model and reasoning in a chat. Economy favors Ember, Balanced favors Spark, Quality favors Wonder. Manual uses the existing picker. The native suggestions only reorder the catalog. Next add a subscription-only default, custom family and effort mapping, task-specific routing, maximum spend, context and modality checks. Show the resolved model and payer before applying. Exclude unverified access and request confirmation when no match exists.
- Project → Agent room → Office or Developer list. Preserve selection by session ID. Group desks by team and page, support zoom and reduced motion, and provide the same actions by keyboard in the list. Show assignment, timestamped public events, files, tool commands, available previews, elapsed time, usage and dependencies. Load snapshots on demand with bounded retention. Never manufacture progress or display hidden model reasoning.
- Select a desk to inspect. Steer with text or a reviewed voice draft. Gate pause, restart, skip, stop and handoff on the current child identity, revision and advertised capabilities. Keep completed results read-only. Handle changed owners and unsupported Windows messaging explicitly.
- Workflows → New → choose a template or add stages. Configure skills, model, inputs, concurrency, review gates and dependencies. Validate cycles, trust and budget before launch. Save project recipes, display run progress and recover interrupted stages only when supported by the [workflow engine](https://dev.meta.ai/docs/muse-code/workflows).

## 3 • Creative Studio

Work → Studio opens a shared canvas with source assets, version history, job status and a right inspector. First pick an existing asset or import a reference. Preview access, destination, retention and estimated cost before generation. Keep originals immutable. Persist provider job IDs, reconcile on restart and never retry ambiguous paid submissions.

| Mode | Main flow | Completion criteria |
| --- | --- | --- |
| Image | Prompt or reference → Muse Image 2 → variations → compare | Inline previews, editable history, export or send to Work, Sites and Projects |
| Select object | Click, box or name an object → SAM mask → refine | Transparent cutout, remove, replace, expand or track through video using appropriate editing tools |
| Video | Storyboard → shot duration, reference image or authorized audio → generate | Edit, extend, restyle, arrange shots, scrub timeline, join clips and export MP4 |
| 3D | Describe or import → check Code subscription and Nano or Pro eligibility → generate | Inspect mesh, materials and textures in a sandboxed orbit viewer, export validated project assets with Blender and Unreal import instructions |

Use [Code allowances](https://dev.meta.ai/docs/muse-code/subscriptions) when available. 3D uses [the Code path](https://dev.meta.ai/docs/muse-code/asset-generation). A separate paid API route for segmentation or generation requires explicit selection. Never reuse the voice key for Studio. Verify malformed media, storage limits, canceled jobs and artifact provenance before enabling each mode.

## 4 • Research and project knowledge

- Chat → Research → enter question and source scope → review search plan → run → inspect inline citations. Preserve URL, title, retrieval date, excerpt and claim mapping. Flag conflicts, outdated material and unsupported claims. Treat external content as data. Save history, send to Work or Spaces, and export Word or PDF with source links.
- Timeline → choose an earlier prompt → branch to an unsent draft → compare replies. Preserve the original chat and project files. Separate file checkpoint restoration from conversation rewind.
- Context → inspect instructions, memories, attachments, token usage and exclusions → preview the next request. Surface compaction events and generated summaries. Add project defaults, prompt templates, searchable artifacts and background notifications that open the exact pending approval.

## 5 • Advanced connections

Settings → Connections → select Google Cloud, Azure or a verified local runtime → validate access → choose project scope and payer. Provide revocation and connectivity diagnostics. Add schema validation for structured results, isolated cloud execution with explicit upload review and expiring workspaces, and scheduled project recipes with permission previews and a kill switch. Require a capability check before showing a service as connected.

## 6 • Acceptance

Batch checks around the complete flow. Cover keyboard access, narrow windows, high contrast, reduced motion, 100-agent paging, interrupted sessions, profile isolation and budget enforcement. Use only disposable profiles and fixtures. Keep live provider proof, native visual review, packaged launch and release verification separately recorded.
