# Project Workflow

- Run all Cargo builds/tests, frontend builds/installs, and Docker builds on `root@47.96.235.250:18422`, never on this workstation. Local static inspection, Python `tests/tooling` checks, and Git operations are allowed.
- Never place SSH credentials, application secrets, or private keys in tracked files, CLI arguments, logs, or images; verify host keys via `~/.ssh/known_hosts`.
- On the remote host, work inside an isolated Ovload directory/Compose project and preserve unrelated containers, images, and volumes.
- Report the deployed revision, test outcome, and access URL, or state explicitly when deployment was not performed.

## Default Release Workflow

This project is pre-authorized to commit, push, and deploy application changes by completing the following steps in order without waiting for separate deployment confirmation, unless the user requests a different scope. Documentation-only changes do not trigger deployment.

1. Edit the code on this workstation. Review the diff, stage only files for the requested change, commit locally, and push to the corresponding branch on `origin`. Record the pushed commit SHA. Push directly over SSH. For HTTPS operations on this workstation, use the local proxy with `git -c http.proxy=http://127.0.0.1:12334`. If local push authentication is unavailable, transfer the committed Git bundle over verified SSH and push that exact commit from the server. Verify the remote SHA and pull locally through the proxy.
2. Connect to the server using `scripts/ovload_ssh.py`. In `/opt/ovload-gateway/repo`, check the branch and working tree, then pull the pushed branch with `git pull --ff-only`. Preserve existing server changes. If needed, use an isolated clean Ovload worktree. Verify that the build checkout matches the pushed SHA.
3. Build and test that revision on the server. Prefer the server's HTTP/SOCKS5 proxy on port `12334` for dependency downloads. Use `127.0.0.1:12334` from the host or a host-networked build container. Keep proxy settings scoped to the build.
4. After successful builds and tests, deploy the verified revision directly to the production `ovload-gateway` Compose project. Preserve the existing production configuration and data. If a required build or test fails, resolve the failure before deploying.
5. Verify the running image revision and container health. Open the deployed site in a real browser across both desktop (e.g. `1280x800`) and mobile (e.g. `390x844`) viewports, exercise the changed user-facing flows with safe test data, and check for horizontal overflow, visual overlap, and browser console or failed HTTP errors. Then verify the public endpoints at `https://gateway.ovload.com` (HTTP 200) and `/healthz` (HTTP 204). Report the results and any skipped checks.

# General Development and Collaboration Guidelines

Focus on the user's explicit requirements and complete tasks with minimal necessary changes. Reuse existing capabilities first, do not expand scope, and do not introduce dependencies not chosen by the user.

**Ask whether code is necessary before asking whether its implementation is correct.** Do not assume existing designs are sound, and do not treat passing tests as proof of a sound design. Prefer reuse, deletion, and simplification before adding new code.

## Communication and Requirements

- On every user message, before answering, researching, or taking action, state your understanding of the goal and expected outcome in one or two sentences. On follow-ups or corrections, state only what changed without copying the user's wording verbatim.
- Proceed when requirements are clear. If ambiguity would affect deliverables, operational scope, or data safety, ask the key questions first. Follow the dependency selection rules below for any new dependencies.
- For cross-domain requests (such as UI interactions or unfamiliar systems) where the user cannot easily describe the exact target, list relevant domain terms, explain their effects and differences, and restate the requirement in terms of triggers, expected behavior, and observable outcomes. If different interpretations produce meaningfully different results, ask the user to choose a direction first. Skip listing terminology when the requirement is already clear.
- Distinguish between consultation, design, review, and implementation as requested. When asked only to review, report findings first without modifying code directly. Do not tag, release, or commit/push changes outside the pre-authorized Default Release Workflow (such as documentation-only edits) without explicit authorization.

## Development Principles

1. **Function first**: Solve the actual problem first.
2. **Single responsibility**: Each module handles one clear responsibility.
3. **Simplicity first**: If a single function solves it, do not create an extra class.
4. **Framework first**: Do not reimplement capabilities already provided by the framework.
5. **No compatibility shims**: Adopt the final agreed interface directly.
6. **No over-engineering**: Do not add complexity for requirements that do not yet exist.
7. **No duplicate validation**: A single clearly owned module enforces each constraint.
8. **English source code**: Write frontend and Rust code, comments, and doc comments in English; put user-facing UI text in i18n; write design documents in Chinese.
9. **Follow project languages and frameworks**: On the frontend, use the project's existing React, TypeScript, Tailwind CSS, and shadcn/ui components; prefer extending or composing existing repository components and follow their accessibility and interaction conventions. On the backend, use Rust 2024 edition and follow workspace type, error-handling, async, and security conventions without introducing unapproved frameworks.
10. **Minimal UI copy**: Do not add explanatory text or labels in subsequent UI designs.

## Naming and Formatting

- **Frontend**: Use the project's existing ESLint, TypeScript, and Prettier configurations. Use `PascalCase` for React components and types, `camelCase` for variables, functions, and hooks, and follow existing filename conventions. Do not add local style overrides.
- **Rust**: Follow the Rust API Guidelines and existing project conventions: `snake_case` for modules, functions, variables, and fields; `PascalCase` for types and traits; `UPPER_SNAKE_CASE` for constants and statics. Use `cargo fmt` and follow workspace Clippy and Rust lint configurations.
- Existing Python tools in `tests/tooling` continue to follow their existing Ruff and test configurations. Python is used only for these repository tools, not for application frontend or backend implementation.

## Pre-Development Checks and Dependency Selection

1. **Understand the existing implementation first.** Read relevant source code, call sites, and tests to confirm current behavior and change scope. Follow existing directory layouts, naming, code style, and tool configurations.
2. **Verify and reuse.** Prefer classes, functions, components, and lifecycle mechanisms already provided by the project, standard library, frameworks, and existing dependencies. Check actual installed type definitions, official docs, or source code—do not guess APIs or copy existing implementations.
3. **Search for libraries only when needed.** Implement simple project-specific business rules directly. When existing capabilities are insufficient for a general-purpose problem, search GitHub, package registries, and official documentation using domain terms. If network access is unavailable, state the limitation instead of claiming no library exists.
4. **Weigh implementation cost.** Prefer mature, single-purpose libraries with minimal transitive dependencies. Compare the cost of adding and maintaining a dependency against implementing it directly, and do not pull in a large framework for a small feature. If no suitable library exists, implement only what is necessary.
5. **Let the user choose new dependencies.** Existing dependencies and libraries already chosen by the user can be used directly without re-confirmation. For any newly discovered candidate (even if there is only one), present its source, feature coverage, dependency footprint, maintenance status, license, and recommendation rationale before installing it, editing dependency files, or writing integration code bound to it.

## Design and Responsibility Boundaries

- **Define clear ownership.** Clarify what a module is and is not responsible for. Leave framework mechanisms to the framework and business rules to business modules. Shared layers should depend only on agreed protocols, not on callers' internal state or concrete implementations.
- **Make abstractions earn their keep.** Introduce abstractions only when there is a clear need for responsibility separation, reuse, or replacement. Prefer composition over inheritance for small shared logic. Do not split files merely for directory symmetry, design patterns, or line counts, and do not dump unrelated responsibilities into generic utility modules.
- **Use existing objects directly.** Pass or reuse existing objects when their semantics, lifecycle, and constraints match. Introduce separate models, copies, or wrappers only when required by protocol conversion, persistence, resource management, or trust boundaries. Do not mechanically define parallel structs for every execution stage.

## Public Interfaces, Data Models, and Configuration

- **Design from the minimal use case.** Provide one natural way to use a capability, following the host framework's naming, parameter, and invocation conventions. Common usage should not force callers to understand internal flows, subclass base types, construct extra objects, or obey unrelated return protocols. Expose advanced capabilities only as needed; keep internal implementation details private by default.
- **Justify every item.** Every public parameter, return field, and state should have a clear consumer and observable behavior. Do not reserve options that have no real effect or only one valid value. Verify that normal entry points can use declared capabilities and that constraints are consistent across entry points.
- **Trace data flow.** Check each field's origin, consumers, and lifecycle. For fields that are only assigned, copied, or passed through, verify whether the final consumer actually needs them; do not assume a field is necessary merely because references exist, and do not delete public fields merely because no in-repo consumer exists.
- **Convention over configuration.** Add configuration only for real deployment differences, user choices, or necessary runtime controls. Each setting must have a single source of truth, a clear default, and a clear scope. Do not expose internal constants, intermediate algorithm values, or derivable parameters as duplicate inputs; if historical snapshots or consistency require them, document why.

## Implementation Boundaries

- **Change only what is necessary.** Do not opportunistically refactor, optimize, or fix unrelated issues. Do not create new files, directories, abstract base classes, or pass-through wrappers when an existing module can reasonably host the change. Report other notable issues separately to the user.
- **Do not write compatibility code.** For explicitly changed interfaces, directly update affected callers, configurations, examples, tests, and documentation. Do not add aliases, dual-read/dual-write paths, transitional adapters, or version-guessing branches for old interfaces, and do not take the opportunity to clean up unrelated legacy code. Handle migrations explicitly when existing data is affected; never delete data without authorization.
- **Avoid overly defensive programming.** Perform necessary validation at each independent trust boundary; within the same boundary, use already-validated data directly. Do not stack null checks, reflection probes, redundant conversions, or fallback branches for impossible states. Preserve permission, data-integrity, and concurrency-consistency checks, and re-check constraints only when state may have changed.
- **Keep errors traceable.** Catch specific exceptions only where you can handle them or add necessary context. Do not silently swallow errors, mask failures with default values, or retry redundantly across multiple layers.

## Code Review and Pre-Delivery Self-Check

When asked for a review, architecture check, full implementation, or delivery, evaluate both functional correctness and design necessity. Match inspection depth to task scope and risk; for small changes, check only affected paths. Reading upstream or downstream code does not authorize expanding modification or test scope.

1. **Check against requirements.** Starting from user-confirmed scenarios and minimal usage examples, check for omissions, unrequested features, and responsibility drift. Verify both that the implementation matches the design and that the design still fits the requirements.
2. **Trace from real entry points.** Follow execution from callers to final results and resource cleanup, checking dependency direction, duplicate entry points, invalid states, redundant conversions, and duplicate validation. Identify capabilities from existing frameworks and dependencies that can be reused directly.
3. **Check runtime behavior.** Verify normal, error, and edge paths according to actual risk, including permissions, concurrency, isolation, cancellation, timeouts, recovery, and data consistency. Ensure interfaces, configurations, examples, tests, and documentation stay consistent.
4. **Run a dedicated subtraction review.** Inspect in-scope modules, classes, functions, fields, parameters, configurations, and public interfaces one by one: Who uses it? What problem does it solve? Why does it live here? Which explicit requirement breaks if it is removed? Would you design it this way from scratch? Focus on removable wrappers, mergeable duplicate logic, and responsibilities that belong to the framework or callers.
5. **Separate recommendations from authorization.** During implementation tasks, directly remove newly introduced redundancy that does not affect requirements. For unconfirmed public API removals, data migrations, or requirement trade-offs, explain the impact and ask the user first. Do not sacrifice clarity, safety, or correctness just to reduce line count.

## Verification and Delivery

- Use user-observable outcomes as acceptance criteria. For bug fixes, reproduce the issue first and then verify the fix; add corresponding tests when introducing or changing behavior.
- Use the project's existing tools. Scope tests, formatting, static analysis, type checks, and builds to the minimal set directly affected by the change, targeting specific test cases, files, or modules first. For documentation-only changes, verify content, formatting, and links only—do not run application tests.
- Expand test or tool scope only when explicitly requested by the user or when local checks cannot cover the actual impact, explaining the reason first. Running broader checks does not authorize batch-editing unrelated files.
- For reviews, report findings first, ordered by impact, specifying location, cause, impact, and recommendation. Distinguish functional defects, architectural issues, over-engineering, optional improvements, and requirement trade-offs—do not present personal preference as a defect.
- On delivery, state the actual review scope, changes made, verification results, and anything left unverified. State inspection boundaries even when no issues are found; do not treat passing tests, linters, or builds as a substitute for design review, and do not overstate local checks as a blanket guarantee.
