# Security policy

Scupper deletes code and runs your project's install and test commands in Docker. A way to make it do something it promises not to is a security vulnerability. Examples:

- `scan`, `report` or `fix` writes to the scanned repository, or `fix` pushes without `--branches`;
- an edit adds or changes text instead of only deleting;
- verification reaches outside its container, beyond the network access the install needs;
- a crafted repository makes Scupper run commands on the host.

## Reporting a vulnerability

**Please don't open a public issue.** Report it privately through GitHub: the repository's [Security tab](https://github.com/fakiolinho/scupper/security/advisories/new), "Report a vulnerability". Include what the problem is, a minimal reproduction, and the Scupper version and operating system.

## What happens next

- We aim to acknowledge reports within 3 working days.
- We'll confirm the problem, agree a disclosure timeline with you (normally within 90 days), and keep you informed.
- Fixes ship as a new version with a GitHub security advisory. We credit reporters unless they prefer not to be named.

## Supported versions

Scupper is pre-1.0. Only the latest version gets security fixes.

## Not vulnerabilities

- **Verification runs your project's code.** Installs and tests execute whatever the project defines, inside Docker. Run `scupper fix` on code you'd run the tests of.
- **False positives** (live code in tier A) are bugs, not vulnerabilities. Report them as issues.
