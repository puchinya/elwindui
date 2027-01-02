# Review phase

Read this file only while the associated Issue is in `phase:review` or an associated Pull Request is open.

The Issue remains the approved specification. The PR reports the actual implementation delta and evidence.

## Delta-oriented Pull Request content

Use this compact structure:

```text
## Purpose / impact
## Delta
## Design deviations
## Verification
## Untested / residual risk
## Reviewer focus
Closes #<issue-number>
```

Rules:

- do not restate the full approved requirements/design/Implementation Contract;
- reference the owning Issue/design and repeat only context needed to understand the delta;
- list actual changed behavior/files at a useful level, not an investigation transcript;
- record exact verification commands/results;
- state deviations/conflicts explicitly, or `None`;
- keep reviewer guidance focused on high-risk changed behavior;
- keep raw logs and long evidence out of the PR body.

Implementer self-review is evidence, not reviewer approval. The reviewer independently inspects the actual diff, Issue/spec/design/contract authority, comments, tests, and required checks. A concise self-review summary may guide focus, but a claimed `PASS` does not change review classification.

Use `gh` to inspect PR comments/reviews/threads/checks.

## Independent review

After the PR is created, and before asking the user to review or merge it, the implementing agent has the PR reviewed by one sub-agent that starts with a fresh context. A reviewer that inherits the implementation conversation (a fork) does not qualify: it repeats the implementer's assumptions.

```text
Claude Code:  Claude Opus, reasoning effort explicitly high
Codex:        the most capable available model, reasoning effort explicitly high
```

Give the reviewer:

- the PR and Issue numbers, the checkout path, and at most a neutral summary of the change; do not pass your own conclusions or suspected weak points;
- the authority to read: this file, the Issue, and the affected specs and designs; PR-body and self-review claims are unproven until checked;
- the boundary: read-only, no edits, commits, branch switches, GUI runs, or further delegation; the only GitHub write is the review comment below;
- the tests: the implementing agent runs the repository's existing tests once on the reviewed commit and gives the reviewer the result, as the implementer's report. The reviewer reads the existing tests to judge what they cover but does not run them; it runs only small tests of its own for what it suspects;
- the output: findings by severity with `file:line`, a concrete failure scenario, and confirmed or suspected; then what was and was not verified, and a verdict;
- the publication: the reviewer itself posts the result of every round as its own PR comment (`gh pr comment --body-file`): the reviewed HEAD, the reviewer model and effort, that it is an agent review, the verdict, every finding, and what was not verified. It reads the comment back and reports its URL.

Do not switch branches or edit the reviewed checkout while the review runs.

Check every finding against the code yourself, then treat it as an actionable comment under [Review handling](#review-handling). Fix every confirmed finding in the same PR, whatever its severity, including defects that predate the change and gaps in tests or evidence. Do not defer one to a follow-up Issue unless the user agrees. Rejecting a finding as wrong needs a stated reason. Confirm that the reviewer's comment is on the PR and complete; do not post the result in its place. State how each finding was resolved in the PR body or the commit message. After remediation, the same reviewer checks the new commits and what they affect, and this repeats until it has no finding left. Then one new reviewer with a fresh context reviews the whole PR at the last commit. If that review has findings, its reviewer checks the fixes, and another fresh review follows. The review is complete when a fresh review of the last commit has no finding.

The independent review does not replace the implementer self-review, required checks, or user approval. If no suitable sub-agent is available, say in a PR comment that the review was not run; do not substitute another self-review.

## GitHub Markdown and image evidence

For multiline PR comments and review bodies, use `--body-file` when the `gh` command supports it. The source file must contain real newline characters; `--body` is only for genuinely single-line text, and literal \n must not substitute for an intended Markdown line break.

Review screenshots or other image evidence that materially supports a finding MAY be attached to the owning Issue with `gh --attach`. This workflow uses Issue attachments for images only. Required image evidence must be verified after publication by checking the resulting Issue/comment and confirming the expected image asset or link; missing or partial uploads cannot be reported as PASS.

Do not attach contracts, logs, text, generic files, or videos; keep those artifacts in the local Issue/PR/evidence workflow.

## Review handling

1. Inspect all actionable review submissions, inline threads, and required CI checks.
2. Also verify document synchronization: approved public changes have specs, durable architecture changes have design, current-state changes have concise status, and Agent paths/commands are current.
3. For each actionable comment:
   - implement it;
   - explain why no change is appropriate; or
   - create a follow-up Issue for valid out-of-scope work.
4. Use focused checks while remediation is in progress.
5. If remediation changes Rust-affecting files or generation semantics, once remediation is stable rerun the complete mandatory Rust verification gate in `docs/agents/testing.md`.
6. After repository-changing remediation, commit the remediation, inspect the complete diff again, redo the generic and task-specific self-review on the new HEAD, update `Reviewed-HEAD`, and rerun `validate-self-review.* <issue-number>` before considering the PR ready for another review cycle.
7. A previous self-review is stale after any new commit.
8. Do not resolve a thread until addressed/answered.
9. Keep unrelated follow-up work out of the PR.

If review requires a material requirements/design change, update the Issue, return to `phase:design`, obtain required approval, and come back through implementation/verification.

## Contract-aware review

When the task began from a supplied Implementation Contract and the local mirror is available:

- validate its integrity with `scripts/agent/agent-context.* <issue-number>`;
- re-read the exact mirror before classifying a suspected contract violation;
- repository authority still wins when the contract conflicts with approved specs/design/Issue decisions.

Do not review from a remembered or compressed paraphrase when the exact mirror exists.

## Completion

Do not close the Issue merely because the PR is approved.

Work is complete only when:

- required reviews are approved;
- required checks pass;
- acceptance criteria are satisfied;
- required documentation is synchronized;
- PR is merged into the default branch.

`Closes #<issue-number>` should close the Issue on merge. Verify closure after merge and create follow-up Issues for deferred work before declaring completion.
