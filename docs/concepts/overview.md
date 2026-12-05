# How Scupper works

```mermaid
flowchart LR
  A[Engine:<br>unreachable code] --> B[Evidence]
  B --> C{Tier}
  C -- A --> D[Change sets]
  C -- B --> R[Report: question]
  C -- C --> K[Report: keep]
  D --> E[Deletion-only edit<br>in a private clone]
  E --> F[Engine re-check]
  F --> G[Docker verify<br>vs. baseline]
  G --> P[Patch / branch]
```

1. **[The engine](engine.md)** parses the repository with tree-sitter, builds its own index and module graph, finds the entry points (from `package.json`, routes, configs, tests and framework conventions) and reports what can't be reached from them: files, exports, declarations, class members and dependencies.
2. **[Evidence](evidence-and-tiers.md)** checks each candidate the ways a careful reviewer would: is the name mentioned elsewhere, is it framework-wired, does an installed package call it, how old is it?
3. **[Tiers](evidence-and-tiers.md#tiers)** turn the evidence into one decision: **A** remove, **B** ask one question first, **C** keep.
4. **[Removal](removal.md)** groups tier A into small change sets and deletes exact spans, with nothing added or rewritten.
5. **[Verification](verification.md)** runs the project's own checks in Docker, before and after.
6. **[The journal](journal-and-replay.md)** records every step, so any run can be replayed.

## What Scupper doesn't do (yet)

- It doesn't rewrite code to make a removal work. The optional CI fixer (`--fixer`) can only restore items or delete lines that use removed code.
- It doesn't use a model. Everything so far is deterministic. Agents (CI fixers, independent reviewers) come later, under Jackline budgets.
- It doesn't remove dependencies. Unused packages are reported, never removed automatically.
