# Glossary

Area
:   The first two directories of a file's path. Change sets are grouped by area.

Baseline
:   The verification checks run on the untouched code. A change set is judged against it.

Candidate
:   Something the engine found unreachable: a file, declaration, member or dependency. Not yet proof that it's dead.

Change set
:   A group of tier A candidates removed together: at most 15 files and 300 lines, by language and area.

Deletion-only
:   An edit whose result is a subsequence of the original text: nothing added or rewritten.

Entry point
:   Where reachability starts: scripts, routes, framework conventions, configs, tests.

Evidence
:   What Scupper checks about a candidate besides reachability: text references, framework wiring, packages, git history.

Journal
:   The record of every run's steps, written before and after each step, used for replay.

Reachability
:   Whether code can be reached from an entry point through references whose owners are themselves reachable.

Replay
:   Running a recorded scan again with every step's recorded result, so nothing executes.

Tier
:   A (remove), B (ask one question first) or C (keep).
